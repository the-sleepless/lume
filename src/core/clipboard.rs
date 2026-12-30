use std::{
    io::{Cursor, Read, Write},
    os::fd::OwnedFd,
    path::PathBuf,
    sync::{Arc, mpsc},
    thread,
};

use crate::core::wake::wake;
use smithay::{
    input::pointer::GrabStartData,
    reexports::wayland_server::protocol::wl_data_device_manager::DndAction,
    utils::{Logical, Point, SERIAL_COUNTER},
    wayland::selection::{
        SelectionHandler, SelectionSource, SelectionTarget,
        data_device::{
            SourceMetadata, clear_data_device_selection, current_data_device_selection_userdata,
            request_data_device_client_selection, set_data_device_selection, start_dnd,
        },
    },
};

use crate::{
    services::{settings, uri},
    state::Lume,
};

const PNG: &str = "image/png";
const URIS: &str = "text/uri-list";
/// What file managers ask for when pasting.
const GNOME_FILES: &str = "x-special/gnome-copied-files";
const MOST_FILES: usize = 1000;
/// How far an entry is pulled before it is dragged rather than chosen.
const PULL: f64 = 8.0;
const LEFT_BUTTON: u32 = 0x110;
const LIMIT: usize = 20;
/// Larger contents stay in the clipboard but not in the history.
const LARGEST_TEXT: u64 = 1024 * 1024;
const LARGEST_IMAGE: u64 = 32 * 1024 * 1024;
/// Images are heavy, so the history keeps fewer of them.
const IMAGES: usize = 5;
const TYPES: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];

/// An image of the history, with a small copy to show in the list.
pub struct Picture {
    pub png: Arc<[u8]>,
    pub size: (u32, u32),
    /// Premultiplied RGBA.
    pub preview: Vec<u8>,
    pub preview_size: (u32, u32),
}

#[derive(Clone)]
pub enum Copied {
    Text(Arc<str>),
    Image(Arc<Picture>),
    Files(Arc<[PathBuf]>),
}

/// What Lume puts in a selection or a drag: each type with its content. It is
/// empty for what an X11 program holds, which is asked for when pasted.
pub type Offered = Arc<[(String, Arc<[u8]>)]>;

fn offered(types: &[&str], data: &Arc<[u8]>) -> Vec<(String, Arc<[u8]>)> {
    types
        .iter()
        .map(|mime| ((*mime).to_string(), data.clone()))
        .collect()
}

/// The content for a type, or the first one for a type that was not offered.
pub fn content(offered: &Offered, mime: &str) -> Option<Arc<[u8]>> {
    offered
        .iter()
        .find(|(other, _)| other == mime)
        .or(offered.first())
        .map(|(_, data)| data.clone())
}

impl Copied {
    pub fn text(&self) -> Option<&Arc<str>> {
        match self {
            Self::Text(text) => Some(text),
            Self::Image(_) | Self::Files(_) => None,
        }
    }

    /// Tells entries apart without comparing their contents.
    pub fn id(&self) -> u64 {
        match self {
            Self::Text(text) => text.as_ptr() as u64,
            Self::Image(picture) => Arc::as_ptr(picture) as u64,
            Self::Files(files) => files.as_ptr() as u64,
        }
    }

    pub fn offered(&self) -> Offered {
        match self {
            Self::Text(text) => offered(&TYPES, &text.as_bytes().into()).into(),
            Self::Image(picture) => offered(&[PNG], &picture.png).into(),
            Self::Files(files) => {
                let uris: Vec<String> = files.iter().map(|path| uri::of(path)).collect();
                let list: String = uris.iter().map(|uri| format!("{uri}\r\n")).collect();
                let gnome = format!("copy\n{}", uris.join("\n"));
                let names: Vec<_> = files.iter().map(|path| path.to_string_lossy()).collect();
                let mut all = offered(&[URIS], &list.as_bytes().into());
                all.extend(offered(&[GNOME_FILES], &gnome.as_bytes().into()));
                all.extend(offered(&TYPES, &names.join("\n").as_bytes().into()));
                all.into()
            }
        }
    }

    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Text(a), Self::Text(b)) => a == b,
            (Self::Image(a), Self::Image(b)) => a.png == b.png,
            (Self::Files(a), Self::Files(b)) => a == b,
            _ => false,
        }
    }
}

/// Decodes a PNG, which may come from any program.
fn picture(png: Arc<[u8]>) -> Option<Copied> {
    let mut reader =
        image::ImageReader::with_format(Cursor::new(&png[..]), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    let mut preview = image.thumbnail(192, 96).into_rgba8();
    for pixel in preview.pixels_mut() {
        let alpha = u16::from(pixel.0[3]);
        for channel in &mut pixel.0[..3] {
            *channel = (u16::from(*channel) * alpha / 255) as u8;
        }
    }
    Some(Copied::Image(Arc::new(Picture {
        size: (image.width(), image.height()),
        preview_size: preview.dimensions(),
        preview: preview.into_raw(),
        png,
    })))
}

/// The whole content, unless it is over `largest`.
fn read_all(reader: std::io::PipeReader, largest: u64) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    reader.take(largest + 1).read_to_end(&mut data).ok()?;
    (data.len() as u64 <= largest).then_some(data)
}

fn read_text(reader: std::io::PipeReader) -> Option<String> {
    String::from_utf8(read_all(reader, LARGEST_TEXT)?).ok()
}

/// A list of local files, or the text of a list with anything else in it.
fn listed(list: String) -> Copied {
    let entries = list
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .count();
    let files = uri::files(&list, MOST_FILES);
    if !files.is_empty() && files.len() == entries {
        Copied::Files(files.into())
    } else {
        Copied::Text(list.trim_end().into())
    }
}

/// The type to keep in the history: files, which also come with their names as
/// text, then text rather than an image of it.
fn wanted(types: &[String]) -> Option<String> {
    [URIS]
        .iter()
        .chain(&TYPES)
        .chain([&PNG])
        .find(|wanted| types.iter().any(|t| t == *wanted))
        .map(|t| (*t).to_string())
}

pub struct Clipboard {
    pub history: Vec<Copied>,
    /// What the clipboard holds now, when Lume knows it.
    held: Option<Copied>,
    /// Counts the selections, so that one read late is not taken for the newest.
    generation: u64,
    /// The entry under the pressed button: which, and where it was pressed.
    pressed: Option<(Copied, Point<f64, Logical>)>,
    /// What is being dragged out of the history.
    dragged: Option<(Copied, Offered)>,
    /// What is there now is only to be pasted once.
    lent: bool,
    pending: Option<String>,
    mime: Option<String>,
    pasted: (mpsc::Sender<String>, mpsc::Receiver<String>),
    sender: mpsc::Sender<(u64, Copied)>,
    receiver: mpsc::Receiver<(u64, Copied)>,
}

impl Clipboard {
    pub fn new() -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            history: Vec::new(),
            held: None,
            generation: 0,
            pressed: None,
            dragged: None,
            lent: false,
            pending: None,
            mime: None,
            pasted: mpsc::channel(),
            sender,
            receiver,
        }
    }

    fn collect(&self, reader: std::io::PipeReader, mime: &str) {
        let sender = self.sender.clone();
        let (image, list) = (mime == PNG, mime == URIS);
        let generation = self.generation;
        thread::spawn(move || {
            let copied = if image {
                read_all(reader, LARGEST_IMAGE).and_then(|data| picture(data.into()))
            } else if list {
                read_text(reader).map(listed)
            } else {
                read_text(reader).map(|text| Copied::Text(text.into()))
            };
            if let Some(copied) = copied {
                let _ = sender.send((generation, copied));
                wake();
            }
        });
    }

    /// Where in the history what the clipboard holds is.
    pub fn selected(&self) -> Option<usize> {
        let held = self.held.as_ref()?;
        self.history.iter().position(|copied| copied.same(held))
    }

    pub fn dragged(&self) -> Option<&Copied> {
        self.dragged.as_ref().map(|(copied, _)| copied)
    }

    pub fn end_drag(&mut self) {
        self.dragged = None;
    }

    fn changed(&mut self) {
        self.generation += 1;
        self.held = None;
        // A request still waiting would now read this selection, maybe a password.
        self.pending = None;
    }

    fn add(&mut self, copied: Copied) {
        if copied.text().is_some_and(|text| text.trim().is_empty()) {
            return;
        }
        self.history.retain(|other| !other.same(&copied));
        self.history.insert(0, copied);
        let mut images = 0;
        self.history.retain(|copied| {
            let image = matches!(copied, Copied::Image(_));
            images += usize::from(image);
            !image || images <= IMAGES
        });
        self.history.truncate(LIMIT);
    }
}

impl Lume {
    /// Puts Lume's own content in the clipboard, for Wayland and X11.
    fn offer(&mut self, offered: Offered) {
        let types: Vec<String> = offered.iter().map(|(mime, _)| mime.clone()).collect();
        set_data_device_selection(&self.display_handle, &self.seat, types.clone(), offered);
        self.clipboard.changed();
        self.clipboard.mime = None;
        self.xwayland_selection(SelectionTarget::Clipboard, Some(types));
    }

    /// Leaves nothing to paste, whoever holds the clipboard.
    fn drop_selection(&mut self) {
        clear_data_device_selection(&self.display_handle, &self.seat);
        self.clipboard.changed();
        self.clipboard.mime = None;
        // An X11 program that owns it loses it only to another owner, so Lume
        // takes it and offers nothing.
        self.xwayland_selection(SelectionTarget::Clipboard, Some(Vec::new()));
    }

    pub fn remove_copy(&mut self, index: usize) {
        if index >= self.clipboard.history.len() {
            return;
        }
        let held = self.clipboard.selected() == Some(index);
        self.clipboard.history.remove(index);
        if held {
            self.drop_selection();
        }
    }

    pub fn clear_history(&mut self) {
        self.clipboard.history.clear();
        self.drop_selection();
    }

    /// Something to paste once. It stays out of the history.
    pub fn lend_clipboard(&mut self, value: String) {
        self.offer(offered(&TYPES, &value.as_bytes().into()).into());
        self.clipboard.lent = true;
    }

    /// The last copy comes back, when the history keeps it.
    pub fn return_clipboard(&mut self) {
        if std::mem::take(&mut self.clipboard.lent) {
            self.copy(0);
        }
    }

    pub fn set_clipboard(&mut self, value: String) {
        let copied = Copied::Text(value.into());
        self.offer(copied.offered());
        if settings::HISTORY.get() != 0 {
            self.clipboard.held = Some(copied.clone());
            self.clipboard.add(copied);
        }
    }

    pub fn set_clipboard_image(&mut self, png: Arc<[u8]>) {
        self.offer(offered(&[PNG], &png).into());
        if settings::HISTORY.get() == 0 {
            return;
        }
        let sender = self.clipboard.sender.clone();
        let generation = self.clipboard.generation;
        thread::spawn(move || {
            if let Some(copied) = picture(png) {
                let _ = sender.send((generation, copied));
                wake();
            }
        });
    }

    pub fn request_paste(&mut self) {
        let own = current_data_device_selection_userdata::<Self>(&self.seat)
            .map(|data| Offered::clone(&data));
        if let Some(value) = own.as_ref().and_then(|own| content(own, TYPES[0])) {
            if let Ok(text) = std::str::from_utf8(&value) {
                self.paste_text(text);
            }
            return;
        }
        let Ok((reader, writer)) = std::io::pipe() else {
            return;
        };
        if own.is_some() {
            self.xwayland_send(
                SelectionTarget::Clipboard,
                TYPES[0].to_string(),
                writer.into(),
            );
        } else {
            let Some(mime) = self.clipboard.mime.clone() else {
                return;
            };
            if request_data_device_client_selection(&self.seat, mime, writer.into()).is_err() {
                return;
            }
        }
        let sender = self.clipboard.pasted.0.clone();
        thread::spawn(move || {
            if let Some(text) = read_text(reader) {
                let _ = sender.send(text);
                wake();
            }
        });
    }

    pub fn advance_clipboard(&mut self) {
        while let Ok(text) = self.clipboard.pasted.1.try_recv() {
            self.paste_text(&text);
        }
        while let Ok((generation, copied)) = self.clipboard.receiver.try_recv() {
            if generation == self.clipboard.generation {
                self.clipboard.held = Some(copied.clone());
            }
            self.clipboard.add(copied);
        }
        let Some(mime) = self.clipboard.pending.take() else {
            return;
        };
        let Ok((reader, writer)) = std::io::pipe() else {
            return;
        };
        let writer: OwnedFd = writer.into();
        if request_data_device_client_selection(&self.seat, mime.clone(), writer).is_err() {
            return;
        }
        self.clipboard.collect(reader, &mime);
    }

    pub fn record_x11(&mut self, types: &[String]) {
        self.clipboard.changed();
        if settings::HISTORY.get() == 0 {
            return;
        }
        let Some(mime) = wanted(types) else {
            return;
        };
        let Ok((reader, writer)) = std::io::pipe() else {
            return;
        };
        self.xwayland_send(SelectionTarget::Clipboard, mime.clone(), writer.into());
        self.clipboard.collect(reader, &mime);
    }

    pub fn copy(&mut self, index: usize) {
        let Some(copied) = self.clipboard.history.get(index).cloned() else {
            return;
        };
        self.offer(copied.offered());
        self.clipboard.held = Some(copied.clone());
        self.clipboard.add(copied);
    }

    /// The button went down on an entry: it is chosen when it goes up, unless
    /// the pointer drags it away first.
    pub fn press_copy(&mut self, index: usize, position: Point<f64, Logical>) {
        self.clipboard.pressed = self
            .clipboard
            .history
            .get(index)
            .map(|copied| (copied.clone(), position));
    }

    pub fn drag_copy(&mut self, position: Point<f64, Logical>) {
        let Some((_, from)) = &self.clipboard.pressed else {
            return;
        };
        let pulled = position - *from;
        if pulled.x.abs().max(pulled.y.abs()) <= PULL {
            return;
        }
        let Some((copied, from)) = self.clipboard.pressed.take() else {
            return;
        };
        let offered = copied.offered();
        let metadata = SourceMetadata {
            mime_types: offered.iter().map(|(mime, _)| mime.clone()).collect(),
            dnd_action: DndAction::Copy,
        };
        self.clipboard.dragged = Some((copied, offered));
        self.close_flyout();
        let start = GrabStartData {
            focus: None,
            button: LEFT_BUTTON,
            location: from,
        };
        let (display, seat) = (self.display_handle.clone(), self.seat.clone());
        // The motion that pulled it goes on to the window under the pointer.
        start_dnd(
            &display,
            &seat,
            self,
            SERIAL_COUNTER.next_serial(),
            Some(start),
            None,
            metadata,
        );
    }

    /// Chooses the pressed entry. Choosing what is already chosen closes the list.
    pub fn release_copy(&mut self) {
        let Some((pressed, _)) = self.clipboard.pressed.take() else {
            return;
        };
        let history = &self.clipboard.history;
        let Some(index) = history.iter().position(|copied| copied.same(&pressed)) else {
            return;
        };
        if self.clipboard.selected() == Some(index) {
            self.close_flyout();
        } else {
            self.copy(index);
        }
    }

    pub fn send_dragged(&mut self, mime: &str, fd: OwnedFd) {
        let Some((_, offered)) = &self.clipboard.dragged else {
            return;
        };
        if let Some(data) = content(offered, mime) {
            thread::spawn(move || {
                let _ = std::fs::File::from(fd).write_all(&data);
            });
        }
    }

    /// Replaces an entry of the history; an empty text removes it.
    pub fn rewrite_copy(&mut self, old: &str, value: String) {
        let Some(index) = self
            .clipboard
            .history
            .iter()
            .position(|copied| copied.text().is_some_and(|t| &**t == old))
        else {
            return;
        };
        if value.trim().is_empty() {
            self.remove_copy(index);
        } else {
            let held = self.clipboard.selected() == Some(index);
            self.clipboard.history[index] = Copied::Text(value.into());
            // What is chosen is also what pasting gives.
            if held {
                self.copy(index);
            }
        }
    }
}

impl SelectionHandler for Lume {
    type SelectionUserData = Offered;

    fn new_selection(
        &mut self,
        target: SelectionTarget,
        source: Option<SelectionSource>,
        _seat: smithay::input::Seat<Self>,
    ) {
        let types = source.map(|source| source.mime_types()).unwrap_or_default();
        self.xwayland_selection(target, Some(types.clone()));
        if target != SelectionTarget::Clipboard {
            return;
        }
        self.clipboard.mime = TYPES
            .iter()
            .find(|wanted| types.iter().any(|t| t == *wanted))
            .map(|t| (*t).to_string());
        self.clipboard.changed();
        if settings::HISTORY.get() == 0 || types.iter().any(|t| t == "x-kde-passwordManagerHint") {
            return;
        }
        self.clipboard.pending = wanted(&types);
    }

    fn send_selection(
        &mut self,
        target: SelectionTarget,
        mime: String,
        fd: OwnedFd,
        _seat: smithay::input::Seat<Self>,
        data: &Self::SelectionUserData,
    ) {
        let Some(data) = content(data, &mime) else {
            self.xwayland_send(target, mime, fd);
            return;
        };
        thread::spawn(move || {
            let _ = std::fs::File::from(fd).write_all(&data);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copied_image_is_kept_in_the_history() {
        let mut png = Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(400, 100, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let png: Arc<[u8]> = png.into_inner().into();
        let mut clipboard = Clipboard::new();
        for _ in 0..2 {
            clipboard.add(picture(png.clone()).unwrap());
        }
        let [Copied::Image(picture)] = &clipboard.history[..] else {
            panic!("one image expected");
        };
        assert_eq!(picture.size, (400, 100));
        assert_eq!(picture.preview_size, (192, 48));
        assert!(super::picture(Arc::from(&b"not an image"[..])).is_none());
    }

    #[test]
    fn files_are_told_apart_from_other_lists() {
        let Copied::Files(files) = listed("file:///tmp/a%20b\r\nfile:///tmp/c\r\n".into()) else {
            panic!("files expected");
        };
        assert_eq!(files[0], PathBuf::from("/tmp/a b"));
        assert_eq!(files.len(), 2);
        assert!(listed("https://example.org/\r\n".into()).text().is_some());
        let offered = Copied::Files(files).offered();
        let gnome = content(&offered, GNOME_FILES).unwrap();
        assert_eq!(&gnome[..], b"copy\nfile:///tmp/a%20b\nfile:///tmp/c");
    }

    #[test]
    fn text_is_preferred_to_an_image() {
        let types = [PNG.to_string(), TYPES[0].to_string()];
        assert_eq!(wanted(&types).as_deref(), Some(TYPES[0]));
        assert_eq!(wanted(&types[..1]).as_deref(), Some(PNG));
    }
}
