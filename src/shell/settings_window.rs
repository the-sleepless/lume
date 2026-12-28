use crate::core::wake::wake;
use crate::shell::pointer::clickable;
use smithay::input::pointer::CursorIcon;
use smithay::{
    desktop::Window,
    reexports::{
        calloop::channel::{self, Channel, Event as Message},
        wayland_server::{Resource, backend::ClientId},
    },
    utils::{Logical, Point, Rectangle},
};

use crate::{
    core::{
        appwindow::{self, Event, Handle, Picture},
        xwayland::surface_of,
    },
    services::settings,
    shell::prefs::{Act, Knob, Prefs},
    shell::prefs_view,
    shell::theme::Canvas,
    state::Lume,
};

type Area = (i32, i32, i32, i32);

pub struct SettingsWindow {
    pub prefs: Prefs,
    client: ClientId,
    handle: Option<Handle>,
    size: (i32, i32),
    /// Of a size that no picture was sent for yet.
    serial: Option<u32>,
    hover: Option<Act>,
    hits: Vec<(Area, Act)>,
    tracks: Vec<(Knob, i32, i32)>,
    drawn: Option<String>,
    /// Kept only while a toast moves over it.
    page: Option<Canvas>,
    toast: Option<(f32, i32)>,
}

impl SettingsWindow {
    pub fn track(&self, knob: Knob) -> Option<(i32, i32)> {
        self.tracks
            .iter()
            .find(|(other, ..)| *other == knob)
            .map(|(_, x, width)| (*x, *width))
    }

    fn act_at(&self, x: i32, y: i32) -> Option<Act> {
        self.hits
            .iter()
            .rev()
            .find(|((left, top, width, height), _)| {
                x >= *left && x < left + width && y >= *top && y < top + height
            })
            .map(|(_, act)| act.clone())
    }
}

impl Lume {
    pub fn owns_settings(&self, window: &Window) -> bool {
        let Some(settings) = &self.shell.settings else {
            return false;
        };
        surface_of(window)
            .and_then(|surface| surface.client())
            .is_some_and(|client| client.id() == settings.client)
    }

    pub fn settings_window(&self) -> Option<Window> {
        self.space
            .elements()
            .chain(self.windows.open.iter())
            .find(|window| self.owns_settings(window))
            .cloned()
    }

    pub fn settings_focused(&self) -> bool {
        self.focused_window()
            .is_some_and(|window| self.owns_settings(&window))
    }

    pub fn settings_area(&self) -> Option<Rectangle<i32, Logical>> {
        let window = self.settings_window()?;
        let location = self.space.element_location(&window)?;
        Some(Rectangle::new(location, window.geometry().size))
    }

    pub fn open_settings(&mut self) {
        self.close_flyout();
        self.shell.menu.open = false;
        self.shell.context = None;
        if self.shell.settings.is_some() {
            if let Some(window) = self.settings_window()
                && !self.settings_focused()
            {
                self.activate(window);
            }
            return;
        }
        let (sender, events): (_, Channel<Event>) = channel::channel();
        let inserted = self.handle.insert_source(events, |message, _, state| {
            if let Message::Msg(event) = message {
                state.settings_event(event);
                wake();
            }
        });
        if let Err(error) = inserted {
            eprintln!("settings window: {error}");
            return;
        }
        match appwindow::open(&mut self.display_handle, sender) {
            Ok(client) => {
                self.shell.settings = Some(SettingsWindow {
                    prefs: Prefs::new(0),
                    client,
                    handle: None,
                    size: (0, 0),
                    serial: None,
                    hover: None,
                    hits: Vec::new(),
                    page: None,
                    toast: None,
                    tracks: Vec::new(),
                    drawn: None,
                });
            }
            Err(error) => eprintln!("settings window: {error}"),
        }
    }

    fn settings_event(&mut self, event: Event) {
        let Some(window) = &mut self.shell.settings else {
            return;
        };
        match event {
            Event::Ready(handle) => window.handle = Some(handle),
            // Focus and the like: the picture already fits.
            Event::Resize(width, height, serial)
                if window.size == (width, height) && window.drawn.is_some() =>
            {
                if let Some(handle) = &window.handle {
                    handle.accept(serial);
                }
            }
            Event::Resize(width, height, serial) => {
                window.size = (width, height);
                window.serial = Some(serial);
                window.drawn = None;
            }
            Event::Closed => self.shell.settings = None,
        }
    }

    pub fn open_page(&mut self, page: usize) {
        self.open_settings();
        if let Some(prefs) = self.prefs() {
            prefs.open(page);
        }
    }

    pub fn click_settings(&mut self, position: Point<f64, Logical>, secondary: bool) {
        let Some(area) = self.settings_area() else {
            return;
        };
        let local = position.to_i32_floor::<i32>() - area.loc;
        let Some(window) = &self.shell.settings else {
            return;
        };
        let Some(act) = window.act_at(local.x, local.y) else {
            if let Some(prefs) = self.prefs() {
                prefs.confirm = None;
                prefs.focus = None;
                prefs.revision += 1;
            }
            return;
        };
        let field = window
            .hits
            .iter()
            .rev()
            .find(|(_, other)| other == &act)
            .map(|((x, _, width, _), _)| (area.loc.x + x, *width));
        if let (Act::Focus(id), Some((x, width))) = (&act, field) {
            let id = *id;
            if !secondary {
                self.click_prefs(act, position);
            } else if let Some(prefs) = self.prefs() {
                prefs.focus = Some(id);
            }
            self.click_field(id, position.x as i32 - x, width);
            if secondary {
                self.offer_paste(position.to_i32_round());
            }
        } else if !secondary {
            self.click_prefs(act, position);
        }
    }

    pub fn settings_cursor(&self, position: Point<f64, Logical>) -> CursorIcon {
        let act = self.settings_area().and_then(|area| {
            let local = position.to_i32_floor::<i32>() - area.loc;
            self.shell.settings.as_ref()?.act_at(local.x, local.y)
        });
        match act {
            Some(Act::Focus(_)) => CursorIcon::Text,
            act => clickable(act.is_some()),
        }
    }

    pub fn hover_settings(&mut self, position: Point<f64, Logical>) {
        let Some(area) = self.settings_area() else {
            return;
        };
        self.drag_prefs(position);
        let local = position.to_i32_floor::<i32>() - area.loc;
        if let Some(window) = &mut self.shell.settings {
            let hover = window.act_at(local.x, local.y);
            if hover != window.hover {
                window.hover = hover;
                window.drawn = None;
            }
        }
    }

    pub fn advance_settings(&mut self) {
        if self.shell.settings.is_none() {
            return;
        }
        let status = self.services.monitor.read();
        let screen = self
            .space
            .outputs()
            .next()
            .and_then(|output| {
                let mode = output.current_mode()?;
                let shown = crate::i18n::fill(
                    "{} × {} at {} Hz",
                    &[
                        &mode.size.w.to_string(),
                        &mode.size.h.to_string(),
                        &((mode.refresh + 500) / 1000).to_string(),
                    ],
                );
                Some(format!("{}|{shown}", output.name()))
            })
            .unwrap_or_default();
        let Some(window) = &mut self.shell.settings else {
            return;
        };
        let Some(handle) = window.handle.clone() else {
            return;
        };
        if window.size.0 <= 0 {
            return;
        }
        let animated = settings::motion().is_some();
        let toast =
            window.prefs.toast.as_ref().and_then(|(_, _, at)| {
                prefs_view::toast_phase(at.elapsed().as_secs_f32(), animated)
            });
        window.prefs.fade_trash(window.hover.as_ref());
        let key = format!(
            "{}-{:?}-{}-{}-{:?}-{:?}-{:?}-{}-{}",
            window.prefs.revision,
            status.volume,
            status.time,
            settings::light(),
            window.prefs.trash,
            window.size,
            crate::shell::theme::accent(),
            crate::shell::theme::density(),
            self.shell.art.slides.stamp,
        );
        let stale = window.drawn.as_ref() != Some(&key);
        if !stale && window.toast == toast {
            return;
        }
        if stale || window.page.is_none() {
            let painted = prefs_view::paint(
                &mut self.shell.art,
                &mut window.prefs,
                window.hover.clone(),
                &status,
                &screen,
                window.size,
            );
            window.hits = painted.hits;
            window.tracks = painted.tracks;
            window.page = Some(painted.canvas);
            window.drawn = Some(key);
        }
        window.toast = toast;
        let page = if toast.is_some() {
            window.page.clone()
        } else {
            window.page.take()
        };
        let Some(mut frame) = page else {
            return;
        };
        if let (Some(phase), Some((message, ok, _))) = (toast, &window.prefs.toast) {
            let font = self.shell.art.font.as_ref();
            prefs_view::paint_toast(&mut frame, font, window.size, (message, *ok), phase);
        }
        let picture = Picture {
            dense: frame.pixel_size(),
            size: window.size,
            pixels: frame.into_pixels(),
        };
        handle.present(picture, window.serial.take());
    }
}
