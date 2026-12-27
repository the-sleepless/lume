use smithay::desktop::Window;
use smithay::utils::{Logical, Point, Rectangle, Size};
use smithay::wayland::{compositor::with_states, shell::xdg::SurfaceCachedState};

use crate::{core::xwayland::unmanaged, shell::panels, state::Lume};

pub const GAP: i32 = 8;

impl Lume {
    pub fn screen(&self) -> Option<Rectangle<i32, Logical>> {
        let output = self.space.outputs().next()?;
        self.space.output_geometry(output)
    }

    pub fn fit_new(&mut self, window: &Window) {
        let size = window.geometry().size;
        let Some(index) = self.windows.unfitted.iter().position(|w| w == window) else {
            return;
        };
        if size.is_empty() {
            return;
        }
        self.windows.unfitted.remove(index);
        let (Some(toplevel), Some(mut area), Some(waiting)) = (
            window.toplevel(),
            self.area_for(window),
            self.space.element_location(window),
        ) else {
            return;
        };
        let surface = toplevel.wl_surface();
        if self.is_maximized(surface) || self.is_fullscreen(surface) {
            return;
        }
        let bar = self.bar_height(window);
        area.loc.y += bar;
        area.size.h -= bar;
        let minimum = with_states(surface, |states| {
            states
                .cached_state
                .get::<SurfaceCachedState>()
                .current()
                .min_size
        });
        let parent = toplevel
            .parent()
            .and_then(|parent| self.window_for(&parent));
        let location = self.place_new(window, size, area, parent.as_ref());
        let fitted = fit(Rectangle::new(location, size), minimum, area);
        if fitted.loc != waiting {
            self.space.map_element(window.clone(), fitted.loc, false);
        }
        if fitted.size != size {
            toplevel.with_pending_state(|state| state.size = Some(fitted.size));
            toplevel.send_pending_configure();
        }
    }

    pub fn touched(&self, area: Rectangle<i32, Logical>) -> bool {
        let mut windows = self.space.elements().filter(|window| !unmanaged(window));
        windows.any(|window| {
            let Some(location) = self.space.element_location(window) else {
                return false;
            };
            let title = self.bar_height(window);
            let size = window.geometry().size;
            Rectangle::new(
                (location.x, location.y - title).into(),
                (size.w, size.h + title).into(),
            )
            .overlaps(area)
        })
    }

    pub fn tucked_away(
        &self,
        visibility: usize,
        revealed: bool,
        area: Rectangle<i32, Logical>,
    ) -> bool {
        match visibility {
            _ if revealed || self.editing().is_some() => false,
            1 => true,
            2 => self.touched(area),
            _ => false,
        }
    }

    pub fn output_at(&self, point: Point<i32, Logical>) -> Option<Rectangle<i32, Logical>> {
        self.space
            .outputs()
            .filter_map(|output| self.space.output_geometry(output))
            .find(|area| area.contains(point))
            .or_else(|| self.screen())
    }

    /// The monitor of the pointer, where things that are not tied to a window open.
    pub fn active_screen(&self) -> Option<Rectangle<i32, Logical>> {
        match self.seat.get_pointer() {
            Some(pointer) => self.output_at(pointer.current_location().to_i32_floor()),
            None => self.screen(),
        }
    }

    pub fn output_of(&self, window: &Window) -> Option<Rectangle<i32, Logical>> {
        let location = self.space.element_location(window)?;
        self.output_at(location + Point::from((window.geometry().size.w / 2, 1)))
    }

    pub fn reserved(&self) -> (i32, i32, i32, i32) {
        self.screen()
            .map_or((0, 0, 0, 0), |screen| self.reserved_on(screen))
    }

    pub fn reserved_on(&self, screen: Rectangle<i32, Logical>) -> (i32, i32, i32, i32) {
        let mut edges = [0; 4];
        let docked = self.panels_docked();
        for spec in &self.shell.panels.list {
            let here = self.output_area(&spec.monitor) == Some(screen);
            if here && spec.visibility == 0 {
                let mut spec = spec.clone();
                if docked {
                    spec.floating = 0;
                }
                edges[spec.edge] += panels::depth(&spec) + if spec.floating == 1 { GAP } else { 0 };
            }
        }
        (edges[0], edges[1], edges[2], edges[3])
    }

    pub fn area_for(&self, window: &Window) -> Option<Rectangle<i32, Logical>> {
        self.output_of(window)
            .map(|screen| self.work_area_on(screen))
    }

    /// Centred over `parent`, or in `area` without covering another window
    /// exactly.
    pub fn place_new(
        &self,
        window: &Window,
        size: Size<i32, Logical>,
        area: Rectangle<i32, Logical>,
        parent: Option<&Window>,
    ) -> Point<i32, Logical> {
        let over = parent.and_then(|parent| {
            let location = self.space.element_location(parent)?;
            Some(Rectangle::new(location, parent.geometry().size))
        });
        let taken: Vec<_> = self
            .space
            .elements()
            .filter(|other| *other != window)
            .filter_map(|other| self.space.element_location(other))
            .collect();
        match over {
            Some(parent) => centred(size, parent, &[]),
            None => centred(size, area, &taken),
        }
    }

    pub fn work_area(&self) -> Option<Rectangle<i32, Logical>> {
        self.screen().map(|screen| self.work_area_on(screen))
    }

    pub fn work_area_on(&self, mut area: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
        let (top, bottom, left, right) = self.reserved_on(area);
        area.loc.x += left;
        area.loc.y += top;
        area.size.w -= left + right;
        area.size.h -= top + bottom;
        area
    }
}

/// The middle of `area`, stepped aside from the places already `taken`.
fn centred(
    size: Size<i32, Logical>,
    area: Rectangle<i32, Logical>,
    taken: &[Point<i32, Logical>],
) -> Point<i32, Logical> {
    let mut at = area.loc + Point::from(((area.size.w - size.w) / 2, (area.size.h - size.h) / 2));
    for _ in 0..8 {
        if !taken.contains(&at) {
            break;
        }
        at += Point::from((32, 32));
    }
    at
}

pub fn fit(
    window: Rectangle<i32, Logical>,
    minimum: Size<i32, Logical>,
    area: Rectangle<i32, Logical>,
) -> Rectangle<i32, Logical> {
    let width = window.size.w.min(area.size.w).max(minimum.w);
    let height = window.size.h.min(area.size.h).max(minimum.h);
    let x = window
        .loc
        .x
        .min(area.loc.x + area.size.w - width)
        .max(area.loc.x);
    let y = window
        .loc
        .y
        .min(area.loc.y + area.size.h - height)
        .max(area.loc.y);
    Rectangle::new((x, y).into(), (width, height).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_windows_are_centred_and_do_not_stack_exactly() {
        let area = Rectangle::new((0, 30).into(), (1000, 700).into());
        let first = centred((400, 300).into(), area, &[]);
        assert_eq!(first, (300, 230).into());
        assert_eq!(
            centred((400, 300).into(), area, &[first]),
            (332, 262).into()
        );
    }

    #[test]
    fn new_windows_stay_inside_the_screen() {
        let area = Rectangle::new((0, 62).into(), (1280, 738).into());
        let rect = |x, y, w, h| Rectangle::<i32, Logical>::new((x, y).into(), (w, h).into());
        let none = Size::from((0, 0));
        assert_eq!(
            fit(rect(100, 116, 1280, 720), none, area),
            rect(0, 80, 1280, 720)
        );
        assert_eq!(
            fit(rect(10, 10, 2000, 2000), none, area),
            rect(0, 62, 1280, 738)
        );
        assert_eq!(
            fit(rect(60, 80, 400, 300), none, area),
            rect(60, 80, 400, 300)
        );
    }
}
