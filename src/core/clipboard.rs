use std::{
    io::{Cursor, Read, Write},
    os::fd::OwnedFd,
    sync::{Arc, mpsc},
    thread,
};

use crate::core::wake::wake;
use smithay::wayland::selection::{
    SelectionHandler, SelectionSource, SelectionTarget,
    data_device::{
        current_data_device_selection_userdata, request_data_device_client_selection,
        set_data_device_selection,
    },
};

use crate::{services::settings, state::Lume};

const PNG: &str = "image/png";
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
}

impl Copied {
    pub fn text(&self) -> Option<&Arc<str>> {
        match self {
            Self::Text(text) => Some(text),
            Self::Image(_) => None,
        }
    }

    /// Tells entries apart without comparing their contents.
    pub fn id(&self) -> u64 {
        match self {
            Self::Text(text) => text.as_ptr() as u64,
            Self::Image(picture) => Arc::as_ptr(picture) as u64,
        }
    }

    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Text(a), Self::Text(b)) => a == b,
            (Self::Image(a), Self::Image(b)) => a.png == b.png,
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

/// The type to keep in the history: text rather than an image of it.
fn wanted(types: &[String]) -> Option<String> {
    TYPES
        .iter()
        .chain([&PNG])
        .find(|wanted| types.iter().any(|t| t == *wanted))
        .map(|t| (*t).to_string())
}

pub struct Clipboard {
    pub history: Vec<Copied>,
    /// What is there now is only to be pasted once.
    lent: bool,
    pending: Option<String>,
    mime: Option<String>,
    pasted: (mpsc::Sender<String>, mpsc::Receiver<String>),
    sender: mpsc::Sender<Copied>,
    receiver: mpsc::Receiver<Copied>,
}

impl Clipboard {
    pub fn new() -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            history: Vec::new(),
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
        let image = mime == PNG;
        thread::spawn(move || {
            let copied = if image {
                read_all(reader, LARGEST_IMAGE).and_then(|data| picture(data.into()))
            } else {
                read_text(reader).map(|text| Copied::Text(text.into()))
            };
            if let Some(copied) = copied {
                let _ = sender.send(copied);
                wake();
            }
        });
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.history.len() {
            self.history.remove(index);
        }
    }

    fn add(&mut self, copied: Copied) {
        if copied.text().is_some_and(|text| text.trim().is_empty()) {
            return;
        }
        self.history.retain(|other| !other.same(&copied));
        self.history.insert(0, copied);
        let mut images = 0;
        self.history.retain(|copied| {
            images += usize::from(copied.text().is_none());
            copied.text().is_some() || images <= IMAGES
        });
        self.history.truncate(LIMIT);
    }
}

impl Lume {
    /// Puts Lume's own content in the clipboard, for Wayland and X11.
    fn offer(&mut self, types: &[&str], data: Arc<[u8]>) {
        let types: Vec<String> = types.iter().map(|t| (*t).to_string()).collect();
        set_data_device_selection(&self.display_handle, &self.seat, types.clone(), data);
        self.clipboard.mime = None;
        self.clipboard.pending = None;
        self.xwayland_selection(SelectionTarget::Clipboard, Some(types));
    }

    /// Something to paste once. It stays out of the history.
    pub fn lend_clipboard(&mut self, value: String) {
        self.offer(&TYPES, value.as_bytes().into());
        self.clipboard.lent = true;
    }

    /// The last copy comes back, when the history keeps it.
    pub fn return_clipboard(&mut self) {
        if std::mem::take(&mut self.clipboard.lent) {
            self.copy(0);
        }
    }

    pub fn set_clipboard(&mut self, value: String) {
        self.offer(&TYPES, value.as_bytes().into());
        if settings::HISTORY.get() != 0 {
            self.clipboard.add(Copied::Text(value.into()));
        }
    }

    pub fn set_clipboard_image(&mut self, png: Arc<[u8]>) {
        self.offer(&[PNG], png.clone());
        if settings::HISTORY.get() == 0 {
            return;
        }
        let sender = self.clipboard.sender.clone();
        thread::spawn(move || {
            if let Some(copied) = picture(png) {
                let _ = sender.send(copied);
                wake();
            }
        });
    }

    pub fn request_paste(&mut self) {
        let own = current_data_device_selection_userdata::<Self>(&self.seat)
            .map(|data| Arc::clone(&data));
        if let Some(value) = own.as_ref().filter(|value| !value.is_empty()) {
            if let Ok(text) = std::str::from_utf8(value) {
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
        while let Ok(copied) = self.clipboard.receiver.try_recv() {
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
        match &copied {
            Copied::Text(text) => self.offer(&TYPES, text.as_bytes().into()),
            Copied::Image(picture) => self.offer(&[PNG], picture.png.clone()),
        }
        self.clipboard.add(copied);
    }
}

impl Lume {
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
            self.clipboard.remove(index);
        } else {
            self.clipboard.history[index] = Copied::Text(value.into());
            // The newest entry is also what pasting gives.
            if index == 0 {
                self.copy(0);
            }
        }
    }
}

impl SelectionHandler for Lume {
    type SelectionUserData = Arc<[u8]>;

    fn new_selection(
        &mut self,
        target: SelectionTarget,
        source: Option<SelectionSource>,
        _seat: smithay::input::Seat<Self>,
    ) {
        let types = source.map(|source| source.mime_types()).unwrap_or_default();
        self.xwayland_selection(target, Some(types.clone()));
        if target == SelectionTarget::Clipboard {
            self.clipboard.mime = TYPES
                .iter()
                .find(|wanted| types.iter().any(|t| t == *wanted))
                .map(|t| (*t).to_string());
        }
        if target != SelectionTarget::Clipboard {
            return;
        }
        // A request still waiting would now read this selection, maybe a password.
        self.clipboard.pending = None;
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
        if data.is_empty() {
            self.xwayland_send(target, mime, fd);
            return;
        }
        let data = data.clone();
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
    fn text_is_preferred_to_an_image() {
        let types = [PNG.to_string(), TYPES[0].to_string()];
        assert_eq!(wanted(&types).as_deref(), Some(TYPES[0]));
        assert_eq!(wanted(&types[..1]).as_deref(), Some(PNG));
    }
}
