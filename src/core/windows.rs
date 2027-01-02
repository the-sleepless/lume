use crate::services::process::Detach;
use crate::shell::prefs::installed;
use std::path::Path;
use std::{
    process::Command,
    sync::atomic::{AtomicU32, Ordering},
    time::Instant,
};

use smithay::{
    desktop::Window,
    desktop::find_popup_root_surface,
    input::keyboard::Keysym,
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER},
};

use crate::core::grab::WindowGrab;
use crate::core::xwayland::{Focus, surface_of, unmanaged};
use crate::{
    core::{
        farewell::Farewell,
        grab::Resize,
        render::{Effect, Transition},
    },
    services::settings,
    shell::decor::title_and_app,
    state::Lume,
};
use smithay::xwayland::X11Surface;

const KDE_PLATFORM: &str = "/usr/lib/qt6/plugins/platformthemes/KDEPlasmaPlatformTheme6.so";

/// A part of the name of the window that asks for the administrator's password.
const AGENT: &str = "polkit";

/// The name programs know this desktop by.
pub const DESKTOP: &str = "Lume";

/// Programs choose where to keep passwords and cookies by desktop name, and for
/// an unknown one use no wallet, so what was saved in Plasma cannot be read.
const CURRENT_DESKTOP: &str = "Lume:KDE";

/// The folders applications are read from, the copies with the user's
/// arguments first.
fn data_dirs() -> std::ffi::OsString {
    let dirs = std::iter::once(crate::services::launching::folder())
        .chain(crate::services::apps::system_data_dirs());
    std::env::join_paths(dirs).unwrap_or_default()
}

impl Lume {
    pub fn client_command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .env("WAYLAND_DISPLAY", &self.socket_name)
            .env("QT_QPA_PLATFORM", "wayland;xcb")
            .env("GDK_BACKEND", "wayland,x11")
            .env("SDL_VIDEODRIVER", "wayland,x11")
            .env("CLUTTER_BACKEND", "wayland")
            .env("MOZ_ENABLE_WAYLAND", "1")
            .env("ELECTRON_OZONE_PLATFORM_HINT", "wayland")
            .env("_JAVA_AWT_WM_NONREPARENTING", "1")
            .env("XDG_SESSION_TYPE", "wayland")
            .env("GTK_USE_PORTAL", "1")
            .env("XDG_CURRENT_DESKTOP", CURRENT_DESKTOP)
            .env("KDE_SESSION_VERSION", "6")
            .env("XDG_DATA_DIRS", data_dirs());
        if Path::new(KDE_PLATFORM).is_file() {
            command.env("QT_QPA_PLATFORMTHEME", "kde");
        }
        match self.x11_display {
            Some(number) => command.env("DISPLAY", format!(":{number}")),
            None => command.env_remove("DISPLAY"),
        };
        for (key, variables) in [
            (settings::CURSOR_THEME, &["XCURSOR_THEME"][..]),
            (settings::GTK_THEME, &["GTK_THEME"][..]),
            (settings::LANGUAGE, &["LANG", "LC_MESSAGES"][..]),
            (
                settings::REGION,
                &[
                    "LC_NUMERIC",
                    "LC_MONETARY",
                    "LC_MEASUREMENT",
                    "LC_TIME",
                    "LC_PAPER",
                ][..],
            ),
            (settings::TIMEZONE, &["TZ"][..]),
        ] {
            let value = settings::text(key);
            if !value.is_empty() {
                for variable in variables {
                    command.env(variable, &value);
                }
                if key == settings::LANGUAGE {
                    command.env_remove("LC_ALL").env_remove("LANGUAGE");
                }
            }
        }
        command.env("XCURSOR_SIZE", settings::CURSOR_SIZE.get().to_string());
        let text_scale = settings::TEXT_SCALE.get();
        if text_scale != 100 {
            command
                .env("QT_FONT_DPI", (96 * text_scale / 100).to_string())
                .env("GDK_DPI_SCALE", format!("{:.2}", text_scale as f32 / 100.0));
        }
        command
    }

    /// `client_command` for an application the user opens: in its own scope of
    /// the user's `app.slice`, which is how task managers tell applications from
    /// the session's background processes. Its arguments are added after.
    pub fn app_command(&self, id: &str, program: &str) -> Command {
        static OPENED: AtomicU32 = AtomicU32::new(0);
        let managed = std::env::var_os("XDG_RUNTIME_DIR")
            .is_some_and(|runtime| Path::new(&runtime).join("systemd/private").exists());
        if !managed {
            return self.client_command(program);
        }
        let number = OPENED.fetch_add(1, Ordering::Relaxed);
        let mut command = self.client_command("systemd-run");
        command
            .args(["--user", "--scope", "--quiet", "--collect"])
            .arg("--slice=app.slice")
            .arg(format!(
                "--unit={}",
                scope_name(id, std::process::id(), number)
            ))
            .args(["--", program]);
        command
    }

    pub fn terminal(&self) -> String {
        self.terminal.clone().unwrap_or_else(|| {
            let chosen = settings::TERMINAL.options[settings::TERMINAL.get()].to_lowercase();
            if installed(&chosen) {
                return chosen;
            }
            // The chosen one was removed: any other beats a dead shortcut.
            settings::TERMINAL
                .options
                .iter()
                .map(|name| name.to_lowercase())
                .find(|name| installed(name))
                .unwrap_or(chosen)
        })
    }

    pub fn spawn_terminal(&mut self) -> std::io::Result<()> {
        let terminal = self.terminal();
        let id = match terminal.as_str() {
            "konsole" => "org.kde.konsole",
            "alacritty" => "Alacritty",
            other => other,
        };
        // The shortcut opens the application too, so it gets its libraries.
        self.refresh_injection_refusals();
        let line = crate::services::autoinject::preloaded(id, terminal.clone());
        if line == terminal {
            self.app_command(id, &terminal).detach()?;
        } else {
            let mut command = self.app_command(id, "sh");
            command.args(["-c", &format!("exec {line}")]);
            command.detach()?;
        }
        self.expect_app(id);
        Ok(())
    }

    pub fn focused_window(&self) -> Option<Window> {
        self.window_for(&self.focused_surface()?)
    }

    /// The window with the keyboard, also while a menu of it has it.
    pub fn front_window(&self) -> Option<Window> {
        let surface = self.focused_surface()?;
        let menu = self
            .popups
            .find_popup(&surface)
            .and_then(|menu| find_popup_root_surface(&menu).ok());
        self.window_for(&menu.unwrap_or(surface))
    }

    pub fn open_monitor(&mut self) {
        match self
            .app_command("org.kde.plasma-systemmonitor", "plasma-systemmonitor")
            .detach()
        {
            Ok(_) => self.expect_app("org.kde.plasma-systemmonitor"),
            Err(error) => eprintln!("failed to open the system monitor: {error}"),
        }
    }

    pub fn open_files(&mut self) {
        if let Some(index) = self.shell.menu.find("org.kde.dolphin") {
            self.launch(index);
        } else {
            match self
                .client_command("xdg-open")
                .arg(std::env::var("HOME").unwrap_or_else(|_| "/".into()))
                .detach()
            {
                Ok(_) => self.expect_window(),
                Err(error) => eprintln!("failed to open files: {error}"),
            }
        }
    }

    pub fn window_for(&self, surface: &WlSurface) -> Option<Window> {
        self.space
            .elements()
            .find(|window| surface_of(window).as_ref() == Some(surface))
            .cloned()
    }

    pub fn focused_surface(&self) -> Option<WlSurface> {
        self.seat.get_keyboard()?.current_focus()?.surface()
    }

    /// A request for the administrator's password stays above the window that
    /// was clicked, usually the one that asked: hidden behind it, it waits
    /// unseen and the next request fails.
    fn keep_password_requests_in_sight(&mut self, focused: &Window) {
        let requests: Vec<Window> = self
            .space
            .elements()
            .filter(|window| *window != focused && title_and_app(window).1.contains(AGENT))
            .cloned()
            .collect();
        for window in requests {
            self.space.raise_element(&window, false);
        }
    }

    pub fn focus(&mut self, window: Option<Window>) {
        // X11 menus and tooltips: their application keeps the keyboard.
        if window.as_ref().is_some_and(unmanaged) {
            return;
        }
        if let Some(window) = &window {
            self.leave_note();
            self.space.raise_element(window, true);
            self.windows.recent.retain(|other| other != window);
            self.windows.recent.insert(0, window.clone());
            if let Some(surface) = window.x11_surface()
                && let Some(xwm) = &mut self.xwm
                && let Err(error) = xwm.raise_window(surface)
            {
                eprintln!("xwayland: {error}");
            }
            self.keep_password_requests_in_sight(window);
        } else {
            for window in self.space.elements() {
                window.set_activated(false);
            }
        }
        for window in self.space.elements() {
            if let Some(toplevel) = window.toplevel()
                && toplevel.is_initial_configure_sent()
            {
                toplevel.send_pending_configure();
            }
        }
        let target = window.and_then(|window| match window.x11_surface() {
            Some(surface) => Some(Focus::X11(surface.clone())),
            None => surface_of(&window).map(Focus::Wayland),
        });
        if let Some(keyboard) = self.seat.get_keyboard() {
            if keyboard.current_focus() != target {
                self.end_x11_grab();
            }
            keyboard.set_focus(self, target, SERIAL_COUNTER.next_serial());
        }
    }

    pub fn focus_top(&mut self) {
        let top = self
            .space
            .elements()
            .rev()
            .find(|window| !unmanaged(window))
            .cloned();
        self.focus(top);
    }

    pub fn tile(&mut self, window: &Window, cell: Rectangle<i32, Logical>) {
        if let Some(surface) = surface_of(window) {
            self.windows
                .maximized
                .retain(|(other, _)| other != &surface);
        }
        let bar = self.bar_height(window);
        let target = Rectangle::new(
            (cell.loc.x, cell.loc.y + bar).into(),
            (cell.size.w, cell.size.h - bar).into(),
        );
        self.resize_window(window, target, false);
        Self::flush_configure(window);
        self.space.map_element(window.clone(), target.loc, false);
    }

    fn resize_window(&mut self, window: &Window, area: Rectangle<i32, Logical>, maximized: bool) {
        if let Some(toplevel) = window.toplevel() {
            toplevel.with_pending_state(|state| {
                if maximized {
                    state.states.set(xdg_toplevel::State::Maximized);
                } else {
                    state.states.unset(xdg_toplevel::State::Maximized);
                }
                state.size = (area.size.w > 0).then_some(area.size);
            });
        } else if let Some(surface) = window.x11_surface() {
            let result = surface
                .set_maximized(maximized)
                .map_err(|error| error.to_string())
                .and_then(|()| surface.configure(area).map_err(|error| error.to_string()));
            if let Err(error) = result {
                eprintln!("xwayland: {error}");
            }
        }
    }

    fn flush_configure(window: &Window) {
        if let Some(toplevel) = window.toplevel()
            && toplevel.is_initial_configure_sent()
        {
            toplevel.send_configure();
        }
    }

    pub fn snap(&mut self, window: &Window, right: bool) {
        if let Some(screen) = self.output_of(window) {
            self.snap_into(window, right, screen);
        }
    }

    fn snap_into(&mut self, window: &Window, right: bool, screen: Rectangle<i32, Logical>) {
        // As in `maximize_into`: the panels dock for this window too.
        self.shell.panels.fitting = true;
        let area = self.work_area_on(screen);
        self.shell.panels.fitting = false;
        let (Some(surface), Some(location)) =
            (surface_of(window), self.space.element_location(window))
        else {
            return;
        };
        if !self.is_maximized(&surface) {
            let previous = Rectangle::new(location, window.geometry().size);
            self.windows.maximized.push((surface, previous));
        }
        let bar = self.bar_height(window);
        let half = area.size.w / 2;
        let x = area.loc.x + if right { half } else { 0 };
        let target = Rectangle::new(
            (x, area.loc.y + bar).into(),
            (half, area.size.h - bar).into(),
        );
        self.glide(window);
        self.resize_window(window, target, false);
        Self::flush_configure(window);
        self.space.map_element(window.clone(), target.loc, true);
    }

    pub fn drop_window(&mut self, window: &Window, position: Point<f64, Logical>) {
        let Some(screen) = self.output_at(position.to_i32_floor()) else {
            return;
        };
        let area = self.work_area_on(screen);
        if position.y <= area.loc.y as f64 {
            if surface_of(window).is_some_and(|surface| self.is_maximized(&surface)) {
                self.unmaximize(window);
            } else {
                self.maximize_into(window, screen);
            }
        } else if position.x <= (screen.loc.x + 3) as f64 {
            self.snap_into(window, false, screen);
        } else if position.x >= (screen.loc.x + screen.size.w - 4) as f64 {
            self.snap_into(window, true, screen);
        }
    }

    pub fn snap_focused(&mut self, key: Keysym) {
        let Some(window) = self.focused_window() else {
            return;
        };
        match key {
            Keysym::Left => self.snap(&window, false),
            Keysym::Right => self.snap(&window, true),
            // From half of the screen it goes to all of it.
            _ if self.is_snapped(&window) => self.maximize(&window),
            _ => self.toggle_maximize(&window),
        }
    }

    /// Kept with the maximized windows, but holding only half of the screen.
    fn is_snapped(&self, window: &Window) -> bool {
        surface_of(window).is_some_and(|surface| self.is_maximized(&surface))
            && !fills_screen(window)
    }

    pub fn toggle_maximize(&mut self, window: &Window) {
        if surface_of(window).is_some_and(|surface| self.is_maximized(&surface)) {
            self.unmaximize(window);
        } else {
            self.maximize(window);
        }
    }

    pub fn is_maximized(&self, surface: &WlSurface) -> bool {
        self.windows.maximized.iter().any(|(s, _)| s == surface)
    }

    pub fn maximize(&mut self, window: &Window) {
        if let Some(screen) = self.output_of(window) {
            self.maximize_into(window, screen);
        }
    }

    fn maximize_into(&mut self, window: &Window, screen: Rectangle<i32, Logical>) {
        // The panels dock for this window, so the room is read as if they had.
        self.shell.panels.fitting = true;
        let area = self.work_area_on(screen);
        if let Some(surface) = surface_of(window) {
            if !self.is_maximized(&surface)
                && let Some(location) = self.space.element_location(window)
            {
                let size = window.geometry().size;
                let previous = if size.w > 0 && size.h > 0 && size.w < area.size.w {
                    Rectangle::new(location, size)
                } else {
                    Rectangle::new(area.loc + Point::from((60, 80)), (760, 460).into())
                };
                self.windows.maximized.push((surface, previous));
            }
            let bar = self.bar_height(window);
            let target = Rectangle::new(
                area.loc + Point::from((0, bar)),
                (area.size.w, area.size.h - bar).into(),
            );
            self.glide(window);
            self.resize_window(window, target, true);
            self.space.map_element(window.clone(), target.loc, true);
        }
        self.shell.panels.fitting = false;
        Self::flush_configure(window);
    }

    pub fn unmaximize(&mut self, window: &Window) -> Option<Rectangle<i32, Logical>> {
        let surface = surface_of(window)?;
        let previous = self
            .windows
            .maximized
            .iter()
            .position(|(s, _)| s == &surface)
            .map(|index| self.windows.maximized.remove(index).1);
        let target = previous.unwrap_or_else(|| Rectangle::new((60, 80).into(), (0, 0).into()));
        self.glide(window);
        if window.x11_surface().is_none() || previous.is_some() {
            self.resize_window(window, target, false);
        }
        if let Some(rect) = previous {
            self.space.map_element(window.clone(), rect.loc, true);
        }
        Self::flush_configure(window);
        previous
    }

    pub fn refit_maximized(&mut self) {
        if self.work_area().is_none() {
            return;
        }
        let windows: Vec<Window> = self
            .windows
            .maximized
            .iter()
            .filter_map(|(surface, _)| self.window_for(surface))
            .collect();
        for window in windows {
            self.refit(&window);
        }
    }

    /// Fits a maximized window again, after the room or its title bar changed.
    pub fn refit(&mut self, window: &Window) {
        let full = fills_screen(window);
        let known = surface_of(window).is_some_and(|surface| self.is_maximized(&surface));
        if full && known {
            self.maximize(window);
        }
    }

    pub fn minimize(&mut self, surface: &WlSurface) {
        if let Some(window) = self.window_for(surface)
            && let Some(location) = self.space.element_location(&window)
        {
            self.put_away(window, location);
            self.focus_top();
        }
    }

    fn put_away(&mut self, window: Window, location: Point<i32, Logical>) {
        window.set_activated(false);
        if let Some(toplevel) = window.toplevel() {
            toplevel.send_pending_configure();
        }
        self.space.unmap_elem(&window);
        self.animate(window.clone(), Effect::Minimize(location));
        self.windows
            .minimized
            .push((window, location, self.windows.current));
    }

    /// Minimizes every window of the current desktop, or brings back the ones that it minimized.
    pub fn show_desktop(&mut self) {
        // A window being dragged would come back by itself.
        let dragging = self
            .seat
            .get_pointer()
            .and_then(|pointer| pointer.with_grab(|_, grab| grab.is::<WindowGrab>()));
        if dragging == Some(true) {
            return;
        }
        self.shell.menu.open = false;
        self.shell.context = None;
        self.close_flyout();
        let shown = self.windows_on(self.windows.current);
        if shown.is_empty() {
            let current = self.windows.current;
            let here = |window: &Window| {
                let mut minimized = self.windows.minimized.iter();
                minimized.any(|(other, _, desktop)| other == window && *desktop == current)
            };
            let back: Vec<_> = self
                .windows
                .set_aside
                .iter()
                .filter(|w| here(w))
                .cloned()
                .collect();
            for window in back {
                self.activate(window);
            }
        } else {
            for (window, location) in shown {
                self.windows.set_aside.retain(|other| other != &window);
                self.windows.set_aside.push(window.clone());
                self.put_away(window, location);
            }
            self.focus(None);
        }
    }

    pub fn raise_window(&mut self, window: Window) {
        if self
            .windows
            .minimized
            .iter()
            .any(|(other, ..)| other == &window)
        {
            self.activate(window);
        } else {
            self.switch_desktop(self.desktop_of(&window));
            self.focus(Some(window));
        }
    }

    pub fn activate(&mut self, window: Window) {
        let surface = surface_of(&window);
        self.switch_desktop(self.desktop_of(&window));
        if let Some(index) = self
            .windows
            .minimized
            .iter()
            .position(|(w, ..)| w == &window)
        {
            let (window, location, _) = self.windows.minimized.remove(index);
            self.windows.set_aside.retain(|other| other != &window);
            self.space.map_element(window.clone(), location, true);
            self.animate(window.clone(), Effect::Restore);
            self.focus(Some(window));
        } else if surface.is_some() && self.focused_surface() == surface {
            if let Some(surface) = surface {
                self.minimize(&surface);
            }
        } else {
            self.focus(Some(window));
        }
    }

    pub fn forget(&mut self, surface: &WlSurface) {
        let window = self
            .space
            .elements()
            .chain(self.windows.minimized.iter().map(|(window, ..)| window))
            .chain(self.windows.open.iter())
            .find(|window| surface_of(window).as_ref() == Some(surface))
            .cloned();
        if let Some(window) = &window
            && self.space.elements().any(|other| other == window)
        {
            self.bid_farewell(window);
        }
        self.windows.maximized.retain(|(s, _)| s != surface);
        self.windows.decorated.retain(|s| s != surface);
        self.windows.fullscreen.retain(|(s, _)| s != surface);
        self.shell.button_lifts.retain(|(s, _, _)| s != surface);
        if let Some(window) = window {
            self.remove_window(&window);
        }
    }

    pub fn forget_window(&mut self, window: &Window) {
        match surface_of(window) {
            Some(surface) => self.forget(&surface),
            None => self.remove_window(window),
        }
    }

    fn remove_window(&mut self, window: &Window) {
        // Before its bar and state are forgotten.
        if self.space.elements().any(|other| other == window) {
            self.bid_farewell(window);
        }
        self.forget_context(window);
        self.windows.transitions.retain(|t| &t.window != window);
        self.windows.open.retain(|other| other != window);
        self.windows.recent.retain(|other| other != window);
        if let Some(switcher) = &mut self.shell.switcher {
            switcher.windows.retain(|other| other != window);
            switcher.index = switcher.index.min(switcher.windows.len().saturating_sub(1));
        }
        self.windows.unfitted.retain(|other| other != window);
        self.windows.minimized.retain(|(other, ..)| other != window);
        self.windows.parked.retain(|(other, ..)| other != window);
        self.windows.set_aside.retain(|other| other != window);
        let mapped = self.space.elements().any(|other| other == window);
        if mapped {
            self.window_left(window);
            self.space.unmap_elem(window);
            if !unmanaged(window) {
                self.focus_top();
            }
        }
    }

    pub fn sync_x11(&self) {
        for window in self.space.elements() {
            let Some(surface) = window.x11_surface() else {
                continue;
            };
            if surface.is_override_redirect() {
                continue;
            }
            let Some(location) = self.space.element_location(window) else {
                continue;
            };
            let geometry = surface.geometry();
            if geometry.loc != location
                && let Err(error) = surface.configure(Rectangle::new(location, geometry.size))
            {
                eprintln!("xwayland: {error}");
            }
        }
    }

    pub fn rescue_windows(&mut self) {
        let outputs: Vec<Rectangle<i32, Logical>> = self
            .space
            .outputs()
            .filter_map(|output| self.space.output_geometry(output))
            .collect();
        let Some(area) = self.work_area() else {
            return;
        };
        let lost: Vec<Window> = self
            .space
            .elements()
            .filter(|window| {
                self.space
                    .element_location(window)
                    .is_some_and(|location| !outputs.iter().any(|output| output.contains(location)))
            })
            .cloned()
            .collect();
        for window in lost {
            let location = area.loc + Point::from((40, 40 + self.bar_height(&window)));
            // Half of a screen that is gone is no size for another one.
            if self.is_snapped(&window) {
                self.unmaximize(&window);
            }
            self.space.map_element(window, location, false);
        }
        self.refit_maximized();
        self.send_scale();
    }

    /// Where a window waits, on the pointer's monitor, until its size is
    /// known and it can be placed.
    pub fn next_location(&self) -> Point<i32, Logical> {
        let pointer = self
            .seat
            .get_pointer()
            .map(|pointer| pointer.current_location().to_i32_round());
        let area = pointer
            .and_then(|pointer| self.output_at(pointer))
            .map(|screen| self.work_area_on(screen));
        area.map_or_else(Point::default, |area| area.loc) + Point::from((60, 76))
    }
}

/// Whether it was told to be maximized.
pub fn fills_screen(window: &Window) -> bool {
    window.toplevel().is_some_and(|toplevel| {
        toplevel.with_pending_state(|state| state.states.contains(xdg_toplevel::State::Maximized))
    }) || window.x11_surface().is_some_and(X11Surface::is_maximized)
}

#[derive(Default)]
pub struct Windows {
    pub open: Vec<Window>,
    /// Focus order, newest first, for Alt+Tab.
    pub recent: Vec<Window>,
    pub minimized: Vec<(Window, Point<i32, Logical>, usize)>,
    /// The minimized windows that "Show the desktop" brings back, from bottom to top.
    pub set_aside: Vec<Window>,
    pub parked: Vec<(Window, Point<i32, Logical>, usize)>,
    pub current: usize,
    pub unruled: Vec<Window>,
    pub unfitted: Vec<Window>,
    pub layout: String,
    pub maximized: Vec<(WlSurface, Rectangle<i32, Logical>)>,
    pub fullscreen: Vec<(WlSurface, Rectangle<i32, Logical>)>,
    pub decorated: Vec<WlSurface>,
    pub transitions: Vec<Transition>,
    pub farewells: Vec<Farewell>,
    /// Where the processes of the windows are told to, and when they last were.
    pub priority: Option<std::sync::mpsc::Sender<crate::services::priority::Sight>>,
    pub weighed: Option<std::time::Instant>,
    /// The renderer whose textures the closing pictures are made of.
    pub context: Option<
        smithay::backend::renderer::ContextId<smithay::backend::renderer::gles::GlesTexture>,
    >,
    pub resize: Option<Resize>,
    pub last_click: Option<(WlSurface, Instant, Point<f64, Logical>)>,
}

/// `app-<id>-<random>.scope`, the name the desktop's applications go by. A dash
/// in the id is escaped, since dashes separate the parts.
fn scope_name(id: &str, session: u32, number: u32) -> String {
    let id: String = id
        .bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'.' => char::from(byte).to_string(),
            other => format!("\\x{other:02x}"),
        })
        .collect();
    format!("app-{id}-{session}{number:04}.scope")
}

#[cfg(test)]
mod scope_tests {
    use super::*;

    #[test]
    fn dashes_in_an_application_id_do_not_split_the_unit_name() {
        assert_eq!(
            scope_name("org.kde.plasma-systemmonitor", 7, 2),
            "app-org.kde.plasma\\x2dsystemmonitor-70002.scope"
        );
    }
}
