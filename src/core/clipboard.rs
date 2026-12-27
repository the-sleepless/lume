use std::{
    io::{Read, Write},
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
const LARGEST: u64 = 64 * 1024;
const TYPES: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];

fn read_text(reader: std::io::PipeReader, sender: &mpsc::Sender<String>) {
    let mut data = Vec::new();
    if reader.take(LARGEST).read_to_end(&mut data).is_ok()
        && let Ok(text) = String::from_utf8(data)
    {
        let _ = sender.send(text);
    }
}

pub struct Clipboard {
    pub history: Vec<Arc<str>>,
    pending: Option<String>,
    mime: Option<String>,
    pasted: (mpsc::Sender<String>, mpsc::Receiver<String>),
    sender: mpsc::Sender<String>,
    receiver: mpsc::Receiver<String>,
}

impl Clipboard {
    pub fn new() -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            history: Vec::new(),
            pending: None,
            mime: None,
            pasted: mpsc::channel(),
            sender,
            receiver,
        }
    }

    fn collect(&self, reader: std::io::PipeReader) {
        let sender = self.sender.clone();
        thread::spawn(move || {
            read_text(reader, &sender);
            wake();
        });
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.history.len() {
            self.history.remove(index);
        }
    }

    fn add(&mut self, text: String) {
        if text.trim().is_empty() {
            return;
        }
        let text: Arc<str> = text.into();
        self.history.retain(|other| other != &text);
        self.history.insert(0, text);
        self.history.truncate(LIMIT);
    }
}

impl Lume {
    pub fn set_clipboard(&mut self, value: String) {
        set_data_device_selection(
            &self.display_handle,
            &self.seat,
            TYPES.iter().map(|t| (*t).to_string()).collect(),
            value.as_bytes().into(),
        );
        if settings::HISTORY.get() != 0 {
            self.clipboard.add(value);
        }
    }

    pub fn set_clipboard_image(&mut self, png: Arc<[u8]>) {
        let types = vec![PNG.to_string()];
        set_data_device_selection(&self.display_handle, &self.seat, types.clone(), png);
        self.clipboard.mime = None;
        self.xwayland_selection(SelectionTarget::Clipboard, Some(types));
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
            read_text(reader, &sender);
            wake();
        });
    }

    pub fn advance_clipboard(&mut self) {
        while let Ok(text) = self.clipboard.pasted.1.try_recv() {
            self.paste_text(&text);
        }
        while let Ok(text) = self.clipboard.receiver.try_recv() {
            self.clipboard.add(text);
        }
        let Some(mime) = self.clipboard.pending.take() else {
            return;
        };
        let Ok((reader, writer)) = std::io::pipe() else {
            return;
        };
        let writer: OwnedFd = writer.into();
        if request_data_device_client_selection(&self.seat, mime, writer).is_err() {
            return;
        }
        self.clipboard.collect(reader);
    }

    pub fn record_x11(&mut self, types: &[String]) {
        if settings::HISTORY.get() == 0 {
            return;
        }
        let Some(mime) = TYPES
            .iter()
            .find(|wanted| types.iter().any(|t| t == *wanted))
        else {
            return;
        };
        let Ok((reader, writer)) = std::io::pipe() else {
            return;
        };
        self.xwayland_send(SelectionTarget::Clipboard, mime.to_string(), writer.into());
        self.clipboard.collect(reader);
    }

    pub fn copy(&mut self, index: usize) {
        let Some(text) = self.clipboard.history.get(index).cloned() else {
            return;
        };
        set_data_device_selection(
            &self.display_handle,
            &self.seat,
            TYPES.iter().map(|t| (*t).to_string()).collect(),
            text.as_bytes().into(),
        );
        self.clipboard.add(text.to_string());
    }
}

impl Lume {
    /// Replaces an entry of the history; an empty text removes it.
    pub fn rewrite_copy(&mut self, old: &str, value: String) {
        let Some(index) = self.clipboard.history.iter().position(|t| &**t == old) else {
            return;
        };
        if value.trim().is_empty() {
            self.clipboard.remove(index);
        } else {
            self.clipboard.history[index] = value.into();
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
        if target != SelectionTarget::Clipboard
            || settings::HISTORY.get() == 0
            || types.iter().any(|t| t == "x-kde-passwordManagerHint")
        {
            return;
        }
        self.clipboard.pending = TYPES
            .iter()
            .find(|wanted| types.iter().any(|t| t == *wanted))
            .map(|t| (*t).to_string());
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
