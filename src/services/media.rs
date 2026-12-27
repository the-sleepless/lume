use std::{
    collections::HashMap,
    io::Cursor,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

use image::{ImageReader, Limits, imageops::FilterType};
use zbus::{Connection, MatchRule, OwnedVariant, message::Type};

use crate::{core::wake::wake, services::signals};

const PREFIX: &str = "org.mpris.MediaPlayer2.spotify";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const COVERS: &str = "https://i.scdn.co/image/";
const COVER_LIMIT: &str = "2097152";
pub const COVER_SIDE: u32 = 104;

#[derive(Clone, Default)]
pub struct Cover {
    pub url: String,
    pub pixels: Vec<u8>,
    pub tone: [u8; 3],
}

#[derive(Clone, Default)]
pub struct Track {
    pub running: bool,
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub position: u64,
    pub length: u64,
    pub cover: Option<Arc<Cover>>,
}

#[derive(Clone, Copy)]
pub enum Control {
    Previous,
    PlayPause,
    Next,
}

pub struct Media {
    shared: Arc<Mutex<Track>>,
    wanted: Arc<AtomicBool>,
    changes: mpsc::Sender<()>,
}

impl Media {
    pub fn start() -> Self {
        let shared = Arc::new(Mutex::new(Track::default()));
        let wanted = Arc::new(AtomicBool::new(false));
        let (changes, received) = mpsc::channel();
        let (output, active, sender) = (shared.clone(), wanted.clone(), changes.clone());
        thread::spawn(move || watch(&output, &active, sender, &received));
        Self {
            shared,
            wanted,
            changes,
        }
    }

    pub fn read(&self, wanted: bool) -> Track {
        if !self.wanted.swap(wanted, Ordering::Relaxed) && wanted {
            let _ = self.changes.send(());
        }
        self.shared
            .lock()
            .map(|track| track.clone())
            .unwrap_or_default()
    }
}

/// Says so on `changes` when a player appears, leaves or changes its state.
fn follow(bus: &Connection, changes: mpsc::Sender<()>) -> zbus::Result<()> {
    let properties = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.DBus.Properties")
        .path(PATH)
        .build()?;
    let sender = changes.clone();
    signals::listen(bus, properties, move |_| sender.send(()).is_ok())?;
    let owners = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .arg0ns("org.mpris.MediaPlayer2")
        .build()?;
    signals::listen(bus, owners, move |_| changes.send(()).is_ok())
}

fn watch(
    shared: &Mutex<Track>,
    wanted: &AtomicBool,
    changes: mpsc::Sender<()>,
    received: &mpsc::Receiver<()>,
) {
    let mut connection = None;
    let mut cover: Option<Arc<Cover>> = None;
    let mut playing = false;
    loop {
        // While a track plays on screen its position is read every second,
        // since players do not announce it.
        let woken = if playing && wanted.load(Ordering::Relaxed) {
            match received.recv_timeout(Duration::from_secs(1)) {
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
                _ => true,
            }
        } else {
            received.recv().is_ok()
        };
        if !woken {
            return;
        }
        while received.try_recv().is_ok() {}
        if !wanted.load(Ordering::Relaxed) {
            continue;
        }
        // Nothing is connected until something first shows the player.
        if connection.is_none() {
            connection = zbus::block_on(Connection::session())
                .and_then(|bus| follow(&bus, changes.clone()).map(|()| bus))
                .map_err(|error| eprintln!("media players are not followed: {error}"))
                .ok();
        }
        let Some(bus) = &connection else {
            continue;
        };
        let (mut track, url) = zbus::block_on(query(bus)).unwrap_or_default();
        if cover.as_ref().is_none_or(|cover| cover.url != url) {
            cover = fetch(&url).map(Arc::new);
        }
        track.cover = cover.clone().filter(|cover| cover.url == url);
        playing = track.playing;
        if let Ok(mut shared) = shared.lock() {
            *shared = track;
        }
        wake();
    }
}

async fn player(bus: &Connection) -> Option<String> {
    let reply = bus
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "ListNames",
            &(),
        )
        .await
        .ok()?;
    let names: Vec<String> = reply.body().deserialize().ok()?;
    names.into_iter().find(|name| name.starts_with(PREFIX))
}

fn microseconds(value: Option<OwnedVariant>) -> u64 {
    let Some(value) = value else {
        return 0;
    };
    u64::try_from(&value)
        .ok()
        .or_else(|| i64::try_from(&value).ok()?.try_into().ok())
        .unwrap_or(0)
}

fn short(value: String) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect()
}

async fn query(bus: &Connection) -> Option<(Track, String)> {
    let name = player(bus).await?;
    let reply = bus
        .call_method(
            Some(name.as_str()),
            PATH,
            Some("org.freedesktop.DBus.Properties"),
            "GetAll",
            &(PLAYER,),
        )
        .await
        .ok()?;
    let mut values: HashMap<String, OwnedVariant> = reply.body().deserialize().ok()?;
    let status = String::try_from(values.remove("PlaybackStatus")?).ok()?;
    let mut data = values
        .remove("Metadata")
        .and_then(|value| HashMap::<String, OwnedVariant>::try_from(value).ok())
        .unwrap_or_default();
    let mut text = |key: &str| {
        data.remove(key)
            .and_then(|value| String::try_from(value).ok())
            .unwrap_or_default()
    };
    let title = short(text("xesam:title"));
    let url = text("mpris:artUrl");
    let artist = data
        .remove("xesam:artist")
        .and_then(|value| Vec::<String>::try_from(value).ok())
        .map(|names| short(names.join(", ")))
        .unwrap_or_default();
    let track = Track {
        running: true,
        playing: status == "Playing",
        title,
        artist,
        position: microseconds(values.remove("Position")) / 1_000_000,
        length: microseconds(data.remove("mpris:length")) / 1_000_000,
        cover: None,
    };
    Some((track, url))
}

fn fetch(url: &str) -> Option<Cover> {
    let id = url.strip_prefix(COVERS)?;
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let output = Command::new("curl")
        .args([
            "-fsS",
            "--proto",
            "=https",
            "--max-time",
            "8",
            "--max-filesize",
            COVER_LIMIT,
            "--",
        ])
        .arg(url)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let mut reader = ImageReader::new(Cursor::new(output.stdout))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    reader.limits(limits);
    let mut pixels = reader
        .decode()
        .ok()?
        .resize_to_fill(COVER_SIDE, COVER_SIDE, FilterType::CatmullRom)
        .to_rgba8();
    let mut sum = [0u64; 3];
    for pixel in pixels.pixels_mut() {
        pixel[3] = 255;
        for (total, channel) in sum.iter_mut().zip(pixel.0) {
            *total += u64::from(channel);
        }
    }
    let count = u64::from(COVER_SIDE * COVER_SIDE);
    Some(Cover {
        url: url.to_string(),
        pixels: pixels.into_raw(),
        tone: sum.map(|total| (total / count) as u8),
    })
}

pub fn control(action: Control) {
    thread::spawn(move || {
        let Ok(bus) = zbus::block_on(Connection::session()) else {
            return;
        };
        let Some(name) = zbus::block_on(player(&bus)) else {
            return;
        };
        let method = match action {
            Control::Previous => "Previous",
            Control::PlayPause => "PlayPause",
            Control::Next => "Next",
        };
        if let Err(error) =
            zbus::block_on(bus.call_method(Some(name.as_str()), PATH, Some(PLAYER), method, &()))
        {
            eprintln!("Spotify did not answer: {error}");
        }
    });
}
