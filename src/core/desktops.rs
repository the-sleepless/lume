use smithay::{
    desktop::Window,
    utils::{Logical, Point},
};

use crate::{
    core::{
        render::Effect,
        xwayland::{is_overlay, surface_of, unmanaged},
    },
    services::settings,
    state::Lume,
};

impl Lume {
    pub fn desktop_count(&self) -> usize {
        settings::DESKTOPS.get()
    }

    pub fn desktop_of(&self, window: &Window) -> usize {
        let windows = &self.windows;
        windows
            .parked
            .iter()
            .chain(&windows.minimized)
            .find(|(other, ..)| other == window)
            .map_or(windows.current, |(.., desktop)| *desktop)
    }

    pub fn windows_on(&self, desktop: usize) -> Vec<(Window, Point<i32, Logical>)> {
        if desktop == self.windows.current {
            self.space
                .elements()
                .filter(|window| !unmanaged(window) && !is_overlay(window))
                .filter_map(|window| Some((window.clone(), self.space.element_location(window)?)))
                .collect()
        } else {
            self.windows
                .parked
                .iter()
                .filter(|(.., on)| *on == desktop)
                .map(|(window, location, _)| (window.clone(), *location))
                .collect()
        }
    }

    fn park(&mut self, window: Window, location: Point<i32, Logical>, desktop: usize) {
        window.set_activated(false);
        if let Some(toplevel) = window.toplevel() {
            toplevel.send_pending_configure();
        }
        self.space.unmap_elem(&window);
        self.windows.transitions.retain(|t| t.window != window);
        self.windows.parked.push((window, location, desktop));
    }

    fn unpark(&mut self, desktop: usize) {
        let (back, parked): (Vec<_>, Vec<_>) = std::mem::take(&mut self.windows.parked)
            .into_iter()
            .partition(|(.., on)| *on == desktop);
        self.windows.parked = parked;
        for (window, location, _) in back {
            self.space.map_element(window.clone(), location, true);
            self.animate(window, Effect::Open);
        }
    }

    pub fn switch_desktop(&mut self, target: usize) {
        let current = self.windows.current;
        if target == current || target >= self.desktop_count() {
            return;
        }
        self.shell.context = None;
        let side = if target > current { 1 } else { -1 };
        for (window, location) in self.windows_on(current) {
            self.park(window.clone(), location, current);
            self.animate(window, Effect::Leave(location, side));
        }
        self.windows.current = target;
        self.unpark(target);
        for (window, _) in self.windows_on(target) {
            self.animate(window, Effect::Enter(side));
        }
        self.focus_top();
        self.refit_maximized();
    }

    pub fn step_desktop(&mut self, step: isize) {
        let count = self.desktop_count() as isize;
        let target = (self.windows.current as isize + step).rem_euclid(count);
        self.switch_desktop(target as usize);
    }

    pub fn send_to_desktop(&mut self, window: &Window, target: usize) {
        if target >= self.desktop_count() || target == self.desktop_of(window) {
            return;
        }
        let current = self.windows.current;
        if let Some(entry) = self
            .windows
            .minimized
            .iter_mut()
            .find(|(other, ..)| other == window)
        {
            entry.2 = target;
        } else if let Some(entry) = self
            .windows
            .parked
            .iter_mut()
            .find(|(other, ..)| other == window)
        {
            entry.2 = target;
            if target == current {
                self.unpark(current);
                self.focus(Some(window.clone()));
            }
        } else if let Some(location) = self.space.element_location(window) {
            self.park(window.clone(), location, target);
            self.focus_top();
        }
    }

    pub fn send_focused(&mut self, step: isize) {
        let Some(window) = self
            .focused_window()
            .filter(|window| surface_of(window).is_some())
        else {
            return;
        };
        let count = self.desktop_count() as isize;
        let target = (self.windows.current as isize + step).rem_euclid(count) as usize;
        self.send_to_desktop(&window, target);
        self.switch_desktop(target);
    }

    pub fn clamp_desktops(&mut self) {
        let last = self.desktop_count() - 1;
        let beyond = |(.., desktop): &(Window, Point<i32, Logical>, usize)| *desktop > last;
        if self.windows.current <= last
            && !self.windows.parked.iter().any(beyond)
            && !self.windows.minimized.iter().any(beyond)
        {
            return;
        }
        for entry in self
            .windows
            .parked
            .iter_mut()
            .chain(&mut self.windows.minimized)
        {
            entry.2 = entry.2.min(last);
        }
        if self.windows.current > last {
            self.windows.current = last;
        }
        self.unpark(self.windows.current);
    }
}
