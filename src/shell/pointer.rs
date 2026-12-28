//! What the pointer looks like over the shell, and while an application opens.

use std::time::{Duration, Instant};

use smithay::{
    input::pointer::{CursorIcon, CursorImageStatus},
    utils::{Logical, Point},
};

use crate::{
    shell::decor::{Hit, edge_cursor},
    state::Lume,
};

/// How long a launch is shown when no window ever appears.
const PATIENCE: Duration = Duration::from_secs(8);

#[derive(Default)]
pub struct Pointer {
    /// What the shell wants under the pointer; `None` leaves it to the client.
    hover: Option<CursorIcon>,
    launching: Option<Instant>,
    /// The application being launched, when it is known.
    opening: Option<String>,
}

/// The hand over what can be clicked.
pub fn clickable(yes: bool) -> CursorIcon {
    if yes {
        CursorIcon::Pointer
    } else {
        CursorIcon::Default
    }
}

impl Lume {
    pub fn expect_window(&mut self) {
        self.shell.pointer.opening = None;
        self.shell.pointer.launching = Some(Instant::now());
    }

    /// `expect_window` of a known application, whose dock icon shows it.
    pub fn expect_app(&mut self, id: &str) {
        self.expect_window();
        let id = id.trim_end_matches(".desktop").to_string();
        self.shell.pointer.opening = Some(id);
    }

    /// The application being opened and for how long.
    pub fn opening(&self) -> Option<(&str, f32)> {
        let pointer = &self.shell.pointer;
        let waited = pointer.launching?.elapsed();
        (waited < PATIENCE).then_some((pointer.opening.as_deref()?, waited.as_secs_f32()))
    }

    pub fn window_arrived(&mut self) {
        self.shell.pointer.launching = None;
        self.shell.pointer.opening = None;
    }

    pub fn refresh_pointer(&mut self) {
        // A drag keeps the pointer it started with.
        if let Some(pointer) = self.seat.get_pointer()
            && !pointer.is_grabbed()
        {
            self.shell.pointer.hover = self.shell_pointer(pointer.current_location());
        }
    }

    pub fn pointer_image(&self) -> CursorImageStatus {
        let state = &self.shell.pointer;
        let image = state
            .hover
            .map_or_else(|| self.cursor.clone(), CursorImageStatus::Named);
        let loading = state.launching.is_some_and(|at| at.elapsed() < PATIENCE)
            && matches!(state.hover, None | Some(CursorIcon::Default))
            && !matches!(image, CursorImageStatus::Hidden);
        if loading {
            CursorImageStatus::Named(CursorIcon::Progress)
        } else {
            image
        }
    }

    /// Follows the order in which a press is handed out.
    fn shell_pointer(&self, position: Point<f64, Logical>) -> Option<CursorIcon> {
        if self.shell.lock.is_some() {
            return Some(self.lock_cursor(position));
        }
        if self.shell.screenshot.open() {
            return Some(self.screenshot_cursor(position));
        }
        if self.shell.overview.open {
            return Some(self.overview_cursor(position));
        }
        let top = self
            .paste_cursor(position)
            .or_else(|| {
                self.shell
                    .context
                    .is_none()
                    .then(|| self.preview_cursor(position))?
            })
            .or_else(|| self.indicator_cursor(position))
            .or_else(|| self.mark_cursor(position))
            .or_else(|| {
                self.shell
                    .confirm
                    .is_some()
                    .then(|| self.confirm_cursor(position))
            })
            .or_else(|| self.context_cursor(position))
            .or_else(|| self.edit_cursor(position))
            .or_else(|| self.popup_cursor(position))
            .or_else(|| self.flyout_cursor(position))
            .or_else(|| self.panel_cursor(position))
            .or_else(|| self.menu_cursor(position));
        if top.is_some() {
            return top;
        }
        match self.hit(position) {
            Some(Hit::Client(window, ..)) if self.owns_settings(&window) => {
                Some(self.settings_cursor(position))
            }
            Some(Hit::Client(..)) => None,
            Some(Hit::Button(..)) => Some(CursorIcon::Pointer),
            Some(Hit::Title(_)) => Some(CursorIcon::Default),
            Some(Hit::Edge(_, edges)) => Some(edge_cursor(edges)),
            None if self.desktop_icon_at(position).is_some() => Some(CursorIcon::Pointer),
            None => Some(self.widget_cursor(position)),
        }
    }
}
