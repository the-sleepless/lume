use smithay::{
    desktop::Window,
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point, Rectangle},
};

use crate::{
    core::{
        windows::fills_screen,
        xwayland::{surface_of, unmanaged},
    },
    state::Lume,
};

impl Lume {
    pub fn is_fullscreen(&self, surface: &WlSurface) -> bool {
        self.windows.fullscreen.iter().any(|(s, _)| s == surface)
    }

    /// Whether the front window of this monitor, or an X11 overlay, takes all of it.
    /// Some games only cover it, without asking for full screen.
    pub fn covered(&self, screen: Rectangle<i32, Logical>) -> bool {
        let here: Vec<_> = self
            .space
            .elements()
            .rev()
            .filter(|window| self.output_of(window) == Some(screen))
            .collect();
        let fills = |window: &Window| {
            self.space.element_location(window).is_some_and(|location| {
                Rectangle::new(location, window.geometry().size).contains_rect(screen)
            })
        };
        let front = here.iter().find(|window| !unmanaged(window));
        front.is_some_and(|window| {
            surface_of(window).is_some_and(|surface| self.is_fullscreen(&surface))
                || (self.bar_height(window) == 0 && !fills_screen(window) && fills(window))
        }) || here.iter().any(|window| unmanaged(window) && fills(window))
    }

    pub fn enter_fullscreen(&mut self, window: &Window) {
        self.enter_fullscreen_on(window, None);
    }

    /// On `wanted`, or on the monitor the window is on.
    pub fn enter_fullscreen_on(
        &mut self,
        window: &Window,
        wanted: Option<Rectangle<i32, Logical>>,
    ) {
        let center = self
            .space
            .element_location(window)
            .map(|location| location + Point::from((window.geometry().size.w / 2, 1)));
        let output = wanted
            .or_else(|| {
                self.space
                    .outputs()
                    .filter_map(|output| self.space.output_geometry(output))
                    .find(|area| center.is_some_and(|center| area.contains(center)))
            })
            .or_else(|| self.screen());
        if let (Some(surface), Some(output)) = (surface_of(window), output) {
            if !self.is_fullscreen(&surface)
                && let Some(location) = self.space.element_location(window)
            {
                let previous = Rectangle::new(location, window.geometry().size);
                self.windows.fullscreen.push((surface, previous));
            }
            if let Some(toplevel) = window.toplevel() {
                toplevel.with_pending_state(|state| {
                    state.states.set(xdg_toplevel::State::Fullscreen);
                    state.size = Some(output.size);
                });
            } else if let Some(x11) = window.x11_surface() {
                let result = x11
                    .set_fullscreen(true)
                    .map_err(|error| error.to_string())
                    .and_then(|()| x11.configure(output).map_err(|error| error.to_string()));
                if let Err(error) = result {
                    eprintln!("xwayland: {error}");
                }
            }
            self.space.map_element(window.clone(), output.loc, true);
            self.shell.menu.open = false;
            self.shell.context = None;
            self.close_flyout();
            self.focus(Some(window.clone()));
        }
        if let Some(toplevel) = window.toplevel()
            && toplevel.is_initial_configure_sent()
        {
            toplevel.send_configure();
        }
    }

    pub fn leave_fullscreen(&mut self, window: &Window) {
        let Some(surface) = surface_of(window) else {
            return;
        };
        let Some(index) = self
            .windows
            .fullscreen
            .iter()
            .position(|(s, _)| s == &surface)
        else {
            return;
        };
        let previous = self.windows.fullscreen.remove(index).1;
        let size = (previous.size.w > 0).then_some(previous.size);
        let mut location = previous.loc;
        let top = self
            .output_at(location)
            .map_or(0, |screen| self.work_area_on(screen).loc.y);
        location.y = location.y.max(top + self.bar_height(window));
        if let Some(toplevel) = window.toplevel() {
            toplevel.with_pending_state(|state| {
                state.states.unset(xdg_toplevel::State::Fullscreen);
                state.size = size;
            });
        } else if let Some(x11) = window.x11_surface() {
            let target = Rectangle::new(location, previous.size);
            let result = x11
                .set_fullscreen(false)
                .map_err(|error| error.to_string())
                .and_then(|()| x11.configure(target).map_err(|error| error.to_string()));
            if let Err(error) = result {
                eprintln!("xwayland: {error}");
            }
            location.y = location.y.max(top + self.bar_height(window));
        }
        self.space.map_element(window.clone(), location, true);
        if let Some(toplevel) = window.toplevel()
            && toplevel.is_initial_configure_sent()
        {
            toplevel.send_configure();
        }
    }
}
