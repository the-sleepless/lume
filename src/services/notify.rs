use crate::core::wake::wake;
use crate::services::apps;
use crate::services::process::Detach;
use std::{
    collections::HashMap,
    path::Path,
    process::{Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Instant,
};

use zbus::{Connection, OwnedVariant, Variant, connection, interface};

use crate::services::settings;

const LIMIT: usize = 30;
const PATH: &str = "/org/freedesktop/Notifications";
const NAME: &str = "org.freedesktop.Notifications";

/// Buttons shown, not counting the action of clicking the notification itself.
pub const BUTTONS: usize = 3;
const APP: usize = 80;
const SUMMARY: usize = 200;
const BODY: usize = 2000;
const KEY: usize = 200;
const LABEL: usize = 40;
/// Pictures are cut to this side before they reach the compositor thread.
const SIDE: u32 = 96;
const SOURCE_SIDE: u32 = 1024;
const SOURCE_BYTES: u64 = 4 << 20;

/// Reasons of `NotificationClosed`.
pub const EXPIRED: u32 = 1;
pub const DISMISSED: u32 = 2;
const CLOSED: u32 = 3;

#[derive(Clone)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Premultiplied RGBA.
    pub pixels: Arc<[u8]>,
}

#[derive(Clone)]
pub enum Icon {
    /// One of Lume's own.
    Own(&'static str),
    Named(String),
    Picture(Picture),
}

#[derive(Clone)]
pub struct Notification {
    pub id: u32,
    pub app: String,
    pub summary: String,
    pub body: String,
    pub icon: Option<Icon>,
    /// Key and label.
    pub actions: Vec<(String, String)>,
    pub default_action: bool,
    pub critical: bool,
    /// Stays after an action is used.
    pub resident: bool,
    pub at: Instant,
    /// `None` stays until dismissed.
    pub seconds: Option<u64>,
    /// The sender has not been told it is closed yet.
    open: bool,
}

enum Signal {
    Closed(u32, u32),
    Invoked(u32, String),
}

#[derive(Default)]
struct Shared {
    list: Vec<Notification>,
    next: u32,
    arrived: u64,
    unavailable: Option<String>,
}

pub struct Notifications {
    shared: Arc<Mutex<Shared>>,
    signals: mpsc::Sender<Signal>,
    pub(crate) seen: u64,
    pub unread: u32,
    pub popups: Vec<Popup>,
}

#[derive(Clone)]
pub struct Popup {
    pub item: Notification,
    pub lines: Vec<String>,
}

#[derive(Clone)]
struct Server {
    shared: Arc<Mutex<Shared>>,
    signals: mpsc::Sender<Signal>,
}

fn cut(text: String, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((at, _)) => text[..at].to_string(),
        None => text,
    }
}

fn actions(flat: Vec<String>) -> (Vec<(String, String)>, bool) {
    let mut default = false;
    let mut buttons = Vec::new();
    let mut flat = flat.into_iter();
    while let (Some(key), Some(label)) = (flat.next(), flat.next()) {
        if key == "default" {
            default = true;
        } else if buttons.len() < BUTTONS && key.len() <= KEY {
            buttons.push((key, cut(label, LABEL)));
        }
    }
    (buttons, default)
}

/// Seconds on screen. The specification uses -1 for the server's choice and 0
/// for a notification that never expires.
fn lifetime(expire_timeout: i32, critical: bool) -> Option<u64> {
    match expire_timeout {
        0 => None,
        ..0 if critical => None,
        ..0 => Some(5),
        milliseconds => Some((milliseconds as u64 / 1000).clamp(2, 60)),
    }
}

/// The `image-data` hint: width, height, stride, alpha, bits, channels, bytes.
type Raw = (i32, i32, i32, bool, i32, i32, Vec<u8>);

fn raw_picture((width, height, stride, alpha, bits, channels, data): Raw) -> Option<Picture> {
    let side = |value: i32| {
        u32::try_from(value)
            .ok()
            .filter(|v| (1..=SOURCE_SIDE).contains(v))
    };
    let (width, height) = (side(width)?, side(height)?);
    let stride = usize::try_from(stride).ok()?;
    let channels = usize::try_from(channels).ok()?;
    if bits != 8 || channels != if alpha { 4 } else { 3 } {
        return None;
    }
    let row = width as usize * channels;
    let needed = stride.checked_mul(height as usize - 1)?.checked_add(row)?;
    if stride < row || data.len() < needed {
        return None;
    }
    let shrink = width.max(height).div_ceil(SIDE).max(1);
    let (small, short) = ((width / shrink).max(1), (height / shrink).max(1));
    let mut pixels = Vec::with_capacity((small * short * 4) as usize);
    for y in 0..short {
        for x in 0..small {
            let at = (y * shrink) as usize * stride + (x * shrink) as usize * channels;
            let a = if alpha { data[at + 3] } else { 255 };
            for value in &data[at..at + 3] {
                pixels.push((*value as u16 * a as u16 / 255) as u8);
            }
            pixels.push(a);
        }
    }
    Some(Picture {
        width: small,
        height: short,
        pixels: pixels.into(),
    })
}

fn file_picture(path: &Path) -> Option<Picture> {
    let about = std::fs::metadata(path).ok()?;
    if !about.is_file() || about.len() > SOURCE_BYTES {
        return None;
    }
    let mut reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(SOURCE_SIDE * 4);
    limits.max_image_height = Some(SOURCE_SIDE * 4);
    reader.limits(limits);
    let small = reader.decode().ok()?.thumbnail(SIDE, SIDE).to_rgba8();
    let (width, height) = small.dimensions();
    let mut pixels = small.into_raw();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let a = pixel[3] as u16;
        for value in &mut pixel[..3] {
            *value = (*value as u16 * a / 255) as u8;
        }
    }
    Some(Picture {
        width,
        height,
        pixels: pixels.into(),
    })
}

fn named_icon(value: &str) -> Option<Icon> {
    let value = value.strip_prefix("file://").unwrap_or(value);
    if value.is_empty() || value.len() > 4096 {
        return None;
    }
    let vector = value.ends_with(".svg") || value.ends_with(".svgz");
    if value.starts_with('/') && !vector {
        return file_picture(Path::new(value)).map(Icon::Picture);
    }
    Some(status_icon(value).map_or_else(|| Icon::Named(value.to_string()), Icon::Own))
}

/// Lume's icon for the names of the freedesktop specification that tell a state
/// of the system instead of a program.
fn status_icon(name: &str) -> Option<&'static str> {
    const STATES: [(&str, &str); 9] = [
        ("dialog-information", "info"),
        ("dialog-warning", "warning"),
        ("dialog-error", "warning"),
        ("battery", "battery"),
        ("network", "network"),
        ("audio-volume-muted", "mute"),
        ("audio-volume", "volume"),
        ("audio-input-microphone", "mic"),
        ("bluetooth", "bluetooth"),
    ];
    STATES
        .iter()
        .find(|(start, _)| name.starts_with(start))
        .map(|(_, icon)| *icon)
}

impl Notification {
    /// Shown in the color of alarms.
    pub fn alarming(&self) -> bool {
        self.critical || matches!(self.icon, Some(Icon::Own("battery" | "warning")))
    }
}

fn icon(app_icon: &str, hints: &mut HashMap<String, OwnedVariant>) -> Option<Icon> {
    let data = ["image-data", "image_data", "icon_data"]
        .into_iter()
        .find_map(|key| hints.remove(key));
    if let Some(data) = data
        && let Variant::Structure(fields) = Variant::from(data)
        && let Some(picture) = Raw::try_from(fields).ok().and_then(raw_picture)
    {
        return Some(Icon::Picture(picture));
    }
    ["image-path", "image_path"]
        .into_iter()
        .find_map(|key| hints.remove(key))
        .and_then(|value| String::try_from(value).ok())
        .and_then(|path| named_icon(&path))
        .or_else(|| named_icon(app_icon))
}

impl Server {
    fn post(&self, mut item: Notification, replaces_id: u32) -> u32 {
        let Ok(mut shared) = self.shared.lock() else {
            return 0;
        };
        item.id = if replaces_id != 0 {
            replaces_id
        } else {
            shared.next += 1;
            shared.next
        };
        let id = item.id;
        shared.list.retain(|n| n.id != id);
        shared.list.insert(0, item);
        while shared.list.len() > LIMIT {
            if let Some(old) = shared.list.pop().filter(|n| n.open) {
                let _ = self.signals.send(Signal::Closed(old.id, EXPIRED));
            }
        }
        shared.arrived += 1;
        wake();
        id
    }
}

#[interface(name = "org.freedesktop.Notifications")]
impl Server {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        action_list: Vec<String>,
        mut hints: HashMap<String, OwnedVariant>,
        expire_timeout: i32,
    ) -> u32 {
        let critical = hints.get("urgency").and_then(|v| u8::try_from(v).ok()) == Some(2);
        let resident = hints.get("resident").and_then(|v| bool::try_from(v).ok()) == Some(true);
        let (actions, default_action) = actions(action_list);
        self.post(
            Notification {
                id: 0,
                app: cut(apps::name(&app_name), APP),
                summary: cut(summary, SUMMARY),
                body: cut(body, BODY),
                icon: icon(&app_icon, &mut hints),
                actions,
                default_action,
                critical,
                resident,
                at: Instant::now(),
                seconds: lifetime(expire_timeout, critical),
                open: true,
            },
            replaces_id,
        )
    }

    fn close_notification(&self, id: u32) {
        if let Ok(mut shared) = self.shared.lock()
            && let Some(at) = shared.list.iter().position(|n| n.id == id)
        {
            wake();
            if shared.list.remove(at).open {
                let _ = self.signals.send(Signal::Closed(id, CLOSED));
            }
        }
    }

    fn get_capabilities(&self) -> Vec<String> {
        ["actions", "body", "icon-static", "persistence"]
            .map(String::from)
            .to_vec()
    }

    fn get_server_information(&self) -> (String, String, String, String) {
        (
            "Lume".into(),
            "Lume".into(),
            env!("CARGO_PKG_VERSION").into(),
            "1.2".into(),
        )
    }
}

fn emit(connection: &Connection, signal: Signal) -> zbus::Result<()> {
    let to = None::<zbus::names::BusName>;
    match signal {
        Signal::Closed(id, reason) => zbus::block_on(connection.emit_signal(
            to,
            PATH,
            NAME,
            "NotificationClosed",
            &(id, reason),
        )),
        Signal::Invoked(id, key) => {
            zbus::block_on(connection.emit_signal(to, PATH, NAME, "ActionInvoked", &(id, key)))
        }
    }
}

fn serve(server: Server, signals: mpsc::Receiver<Signal>) -> zbus::Result<()> {
    let connection = zbus::block_on(
        connection::Builder::session()
            .serve_at(PATH, server)
            .name(NAME)
            .build(),
    )?;
    for signal in signals {
        if let Err(error) = emit(&connection, signal) {
            eprintln!("notifications: {error}");
        }
    }
    Ok(())
}

#[derive(Clone)]
pub struct Poster(Server);

impl Poster {
    pub fn post(&self, icon: &'static str, summary: &str, body: &str) {
        self.0.post(
            Notification {
                id: 0,
                app: "Lume".to_string(),
                summary: summary.to_string(),
                body: body.to_string(),
                icon: Some(Icon::Own(icon)),
                actions: Vec::new(),
                default_action: false,
                critical: false,
                resident: false,
                at: Instant::now(),
                seconds: lifetime(-1, false),
                open: true,
            },
            0,
        );
    }
}

pub fn play(sound: &str) {
    if settings::SOUNDS.get() == 0 {
        return;
    }
    let path = format!("/usr/share/sounds/freedesktop/stereo/{sound}.oga");
    let _ = Command::new("pw-play")
        .arg(path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .detach();
}

impl Notifications {
    pub fn start() -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (signals, receive) = mpsc::channel();
        let server = Server {
            shared: shared.clone(),
            signals: signals.clone(),
        };
        let state = shared.clone();
        thread::spawn(move || {
            if let Err(error) = serve(server, receive)
                && let Ok(mut shared) = state.lock()
            {
                shared.unavailable = Some(error.to_string());
            }
        });
        Self {
            shared,
            signals,
            seen: 0,
            unread: 0,
            popups: Vec::new(),
        }
    }

    pub fn poster(&self) -> Poster {
        Poster(Server {
            shared: self.shared.clone(),
            signals: self.signals.clone(),
        })
    }

    pub fn list(&self) -> Vec<Notification> {
        self.shared
            .lock()
            .map(|shared| shared.list.clone())
            .unwrap_or_default()
    }

    pub fn count(&self) -> usize {
        self.shared.lock().map_or(0, |shared| shared.list.len())
    }

    pub fn revision(&self) -> u64 {
        self.shared.lock().map_or(0, |shared| shared.arrived)
    }

    pub fn unavailable(&self) -> Option<String> {
        self.shared.lock().ok()?.unavailable.clone()
    }

    /// Tells the sender a notification is gone from the screen. It stays in the
    /// history, without buttons, since nobody listens for them any more.
    pub fn close(&self, id: u32, reason: u32) {
        let Ok(mut shared) = self.shared.lock() else {
            return;
        };
        if let Some(item) = shared.list.iter_mut().find(|n| n.id == id && n.open) {
            item.open = false;
            item.actions.clear();
            item.default_action = false;
            let _ = self.signals.send(Signal::Closed(id, reason));
        }
    }

    pub fn invoke(&self, id: u32, key: &str) {
        let _ = self.signals.send(Signal::Invoked(id, key.to_string()));
    }

    /// Takes what its sender closed off the screen.
    pub fn drop_closed(&mut self) {
        if self.popups.is_empty() {
            return;
        }
        if let Ok(shared) = self.shared.lock() {
            self.popups
                .retain(|popup| shared.list.iter().any(|item| item.id == popup.item.id));
        }
    }

    /// Removes one notification from the history and from the screen.
    pub fn dismiss(&mut self, id: u32) {
        if let Ok(mut shared) = self.shared.lock()
            && let Some(at) = shared.list.iter().position(|n| n.id == id)
        {
            if shared.list.remove(at).open {
                let _ = self.signals.send(Signal::Closed(id, DISMISSED));
            }
            wake();
        }
        self.popups.retain(|popup| popup.item.id != id);
    }

    pub fn clear(&mut self) {
        if let Ok(mut shared) = self.shared.lock() {
            for item in shared.list.drain(..).filter(|n| n.open) {
                let _ = self.signals.send(Signal::Closed(item.id, DISMISSED));
            }
        }
        self.unread = 0;
        self.popups.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn senders_cannot_make_the_popup_unbounded() {
        let flat = [
            "default", "Open", "a", "A", "b", "B", "c", "C", "d", "D", "odd",
        ];
        let (buttons, default) = actions(flat.map(String::from).to_vec());
        assert!(default);
        assert_eq!(buttons.len(), BUTTONS);
        assert_eq!(cut("é".repeat(9), 4), "é".repeat(4));
        assert_eq!(lifetime(0, false), None);
        assert_eq!(lifetime(-1, true), None);
        assert_eq!(lifetime(-1, false), Some(5));
        assert_eq!(lifetime(i32::MAX, false), Some(60));
    }

    #[test]
    fn closing_by_the_sender_clears_the_screen() {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (signals, _receive) = mpsc::channel();
        let server = Server {
            shared: shared.clone(),
            signals: signals.clone(),
        };
        let mut notifications = Notifications {
            shared,
            signals,
            seen: 0,
            unread: 0,
            popups: Vec::new(),
        };
        notifications.poster().post("warning", "first", "");
        notifications.poster().post("warning", "second", "");
        notifications.popups = notifications
            .list()
            .into_iter()
            .map(|item| Popup {
                item,
                lines: Vec::new(),
            })
            .collect();
        server.close_notification(1);
        notifications.drop_closed();
        let left: Vec<u32> = notifications.popups.iter().map(|p| p.item.id).collect();
        assert_eq!(left, [2]);
    }

    #[test]
    fn image_hints_are_checked_and_shrunk() {
        let data = vec![255; 200 * 100 * 4];
        let picture = raw_picture((200, 100, 800, true, 8, 4, data.clone())).unwrap();
        assert_eq!((picture.width, picture.height), (66, 33));
        assert_eq!(picture.pixels.len(), 66 * 33 * 4);
        assert!(raw_picture((200, 101, 800, true, 8, 4, data.clone())).is_none());
        assert!(raw_picture((200, 100, 10, true, 8, 4, data.clone())).is_none());
        assert!(raw_picture((5000, 1, 20000, true, 8, 4, data)).is_none());
    }
}
