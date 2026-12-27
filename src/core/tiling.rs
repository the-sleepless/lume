use smithay::{
    desktop::Window,
    utils::{Logical, Rectangle},
};

use crate::{
    core::xwayland::{surface_of, unmanaged},
    services::{rules, settings},
    shell::decor::title_and_app,
    state::Lume,
};

const SPACE: i32 = 8;

fn cells(area: Rectangle<i32, Logical>, count: usize) -> Vec<Rectangle<i32, Logical>> {
    let count = count as i32;
    if count == 0 {
        return Vec::new();
    }
    let inner = Rectangle::<i32, Logical>::new(
        (area.loc.x + SPACE, area.loc.y + SPACE).into(),
        (area.size.w - SPACE * 2, area.size.h - SPACE * 2).into(),
    );
    if count == 1 {
        return vec![inner];
    }
    let half = (inner.size.w - SPACE) / 2;
    let stack = count - 1;
    let each = (inner.size.h - SPACE * (stack - 1)) / stack;
    let mut cells = vec![Rectangle::new(inner.loc, (half, inner.size.h).into())];
    cells.extend((0..stack).map(|index| {
        Rectangle::new(
            (
                inner.loc.x + half + SPACE,
                inner.loc.y + index * (each + SPACE),
            )
                .into(),
            (inner.size.w - half - SPACE, each).into(),
        )
    }));
    cells
}

fn dialog(window: &Window) -> bool {
    window
        .toplevel()
        .is_some_and(|toplevel| toplevel.parent().is_some())
        || window
            .x11_surface()
            .is_some_and(|surface| surface.is_transient_for().is_some())
}

impl Lume {
    fn tiled(&self) -> Vec<Window> {
        self.windows
            .open
            .iter()
            .filter(|window| {
                self.space.element_location(window).is_some()
                    && !unmanaged(window)
                    && !dialog(window)
                    && !rules::get(&title_and_app(window).1).floating
                    && !surface_of(window).is_some_and(|surface| self.is_fullscreen(&surface))
            })
            .cloned()
            .collect()
    }

    pub fn advance_windows(&mut self) {
        self.apply_rules();
        if settings::TILING.get() == 0 || settings::TILING_FEATURE.get() == 0 {
            self.windows.layout.clear();
            return;
        }
        let windows = self.tiled();
        let screens: Vec<_> = self
            .space
            .outputs()
            .filter_map(|output| self.space.output_geometry(output))
            .collect();
        let groups: Vec<(Rectangle<i32, Logical>, Vec<Window>)> = screens
            .into_iter()
            .map(|screen| {
                let here = windows
                    .iter()
                    .filter(|window| self.output_of(window) == Some(screen))
                    .cloned()
                    .collect();
                (self.work_area_on(screen), here)
            })
            .collect();
        let layout = groups
            .iter()
            .map(|(area, here)| {
                let ids: Vec<_> = here.iter().filter_map(surface_of).collect();
                format!("{area:?}-{ids:?}")
            })
            .collect::<String>();
        if layout == self.windows.layout {
            return;
        }
        self.windows.layout = layout;
        let focus = self.focused_window();
        for (area, here) in &groups {
            for (window, cell) in here.iter().zip(cells(*area, here.len())) {
                self.tile(window, cell);
            }
        }
        let floating: Vec<Window> = self
            .space
            .elements()
            .filter(|window| !windows.contains(window))
            .cloned()
            .collect();
        for window in floating {
            self.space.raise_element(&window, false);
        }
        if focus.is_some() {
            self.focus(focus);
        }
    }

    fn apply_rules(&mut self) {
        let waiting = std::mem::take(&mut self.windows.unruled);
        for window in waiting {
            let app = title_and_app(&window).1;
            if app.is_empty() {
                if self.windows.open.contains(&window) {
                    self.windows.unruled.push(window);
                }
                continue;
            }
            let rule = rules::get(&app);
            if rule.maximized {
                self.maximize(&window);
            }
            if let Some(desktop) = rule.desktop {
                self.send_to_desktop(&window, desktop);
            }
        }
    }
}
