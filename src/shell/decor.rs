use smithay::{
    desktop::{Window, WindowSurfaceType},
    input::pointer::CursorIcon,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, Rectangle},
    wayland::{compositor::with_states, shell::xdg::XdgToplevelSurfaceData},
};

use crate::core::xwayland::surface_of;
use crate::shell::theme::Sprite;
use crate::{
    core::grab::Edges,
    shell::theme::{self, dim, soft, text},
    state::Lume,
};

pub const BAR: i32 = 32;
/// Corners of a window that floats.
pub const RADIUS: i32 = 12;
const EDGE: i32 = 7;
const SIZE: i32 = 28;
const TITLE: f32 = 13.5;
/// Room for the icon at one end of the bar and for the buttons at the other.
const ENDS: (i32, i32) = (38, 98);

#[derive(Clone, Copy, PartialEq)]
pub enum Button {
    Minimize,
    Maximize,
    Close,
}

const BUTTONS: [(Button, i32); 3] = [
    (Button::Minimize, 88),
    (Button::Maximize, 60),
    (Button::Close, 32),
];

pub enum Hit {
    Client(Window, WlSurface, Point<f64, Logical>),
    Title(Window),
    Button(Window, Button),
    Edge(Window, Edges),
}

pub fn edge_cursor(edges: Edges) -> CursorIcon {
    match (edges.top, edges.bottom, edges.left, edges.right) {
        (true, _, true, _) => CursorIcon::NwResize,
        (true, _, _, true) => CursorIcon::NeResize,
        (_, true, true, _) => CursorIcon::SwResize,
        (_, true, _, true) => CursorIcon::SeResize,
        (true, ..) => CursorIcon::NResize,
        (_, true, ..) => CursorIcon::SResize,
        (_, _, true, _) => CursorIcon::WResize,
        _ => CursorIcon::EResize,
    }
}

fn button_area(bar: Rectangle<i32, Logical>, offset: i32) -> Rectangle<i32, Logical> {
    Rectangle::new(
        (bar.loc.x + bar.size.w - offset, bar.loc.y + 2).into(),
        (SIZE, SIZE).into(),
    )
}

pub fn title_and_app(window: &Window) -> (String, String) {
    if let Some(surface) = window.x11_surface() {
        return (surface.title(), surface.class());
    }
    let Some(toplevel) = window.toplevel() else {
        return Default::default();
    };
    with_states(toplevel.wl_surface(), |states| {
        states
            .data_map
            .get::<XdgToplevelSurfaceData>()
            .and_then(|data| data.lock().ok())
            .map(|data| {
                (
                    data.title.clone().unwrap_or_default(),
                    data.app_id.clone().unwrap_or_default(),
                )
            })
            .unwrap_or_default()
    })
}

impl Lume {
    pub fn bar_height(&self, window: &Window) -> i32 {
        let decorated = match window.x11_surface() {
            Some(surface) => !surface.is_override_redirect() && !surface.is_decorated(),
            None => surface_of(window).is_some_and(|s| self.windows.decorated.contains(&s)),
        };
        let fullscreen = surface_of(window).is_some_and(|s| self.is_fullscreen(&s))
            || window.x11_surface().is_some_and(|s| s.is_fullscreen());
        if decorated && !fullscreen { BAR } else { 0 }
    }

    pub fn hit(&self, position: Point<f64, Logical>) -> Option<Hit> {
        for window in self.space.elements().rev() {
            let Some(location) = self.space.element_location(window) else {
                continue;
            };
            let render = location - window.geometry().loc;
            if let Some((surface, point)) =
                window.surface_under(position - render.to_f64(), WindowSurfaceType::ALL)
            {
                return Some(Hit::Client(
                    window.clone(),
                    surface,
                    (point + render).to_f64(),
                ));
            }
            let height = self.bar_height(window);
            if height == 0 {
                continue;
            }
            let size = window.geometry().size;
            let bar = Rectangle::new(
                (location.x, location.y - height).into(),
                (size.w, height).into(),
            );
            if bar.to_f64().contains(position) {
                let button = BUTTONS
                    .iter()
                    .find(|(_, offset)| button_area(bar, *offset).to_f64().contains(position));
                return Some(match button {
                    Some(&(button, _)) => Hit::Button(window.clone(), button),
                    None => Hit::Title(window.clone()),
                });
            }
            let frame = Rectangle::new(bar.loc, (size.w, size.h + height).into());
            let outer = Rectangle::new(
                frame.loc - Point::from((EDGE, EDGE)),
                (frame.size.w + EDGE * 2, frame.size.h + EDGE * 2).into(),
            );
            if outer.to_f64().contains(position) && !frame.to_f64().contains(position) {
                let corner = EDGE as f64 * 2.0;
                let edges = Edges {
                    top: position.y < frame.loc.y as f64 + corner,
                    bottom: position.y > (frame.loc.y + frame.size.h) as f64 - corner,
                    left: position.x < frame.loc.x as f64 + corner,
                    right: position.x > (frame.loc.x + frame.size.w) as f64 - corner,
                };
                return Some(Hit::Edge(window.clone(), edges));
            }
        }
        None
    }

    pub fn decoration_layers(
        &mut self,
        window: &Window,
        location: Point<i32, Logical>,
    ) -> Vec<(Sprite, Point<i32, Logical>, f32)> {
        let height = self.bar_height(window);
        let Some(surface) = surface_of(window) else {
            return Vec::new();
        };
        let width = window.geometry().size.w;
        if height == 0 || width <= 0 {
            return Vec::new();
        }
        let bar = Rectangle::new(
            (location.x, location.y - height).into(),
            (width, height).into(),
        );
        let focus = self.focused_surface();
        let focused = focus.as_ref() == Some(&surface);
        let maximized = self.is_maximized(&surface);
        let (title, app_id) = title_and_app(window);
        let icon = self.shell.menu.icon_for(&app_id);

        let mut layers = Vec::new();
        for (button, offset) in BUTTONS {
            let area = button_area(bar, offset);
            let icon = match button {
                Button::Minimize => "minimize",
                Button::Maximize if maximized => "restore",
                Button::Maximize => "maximize",
                Button::Close => "close",
            };
            let closes = button == Button::Close;
            let lift = self
                .shell
                .button_lifts
                .iter()
                .find(|(s, b, _)| s == &surface && *b == button)
                .map_or(0.0, |(_, _, lift)| *lift);
            let over = lift > 0.5;
            let glyph = self.shell.art.cached(
                format!("glyph-{icon}-{over}"),
                (SIZE, SIZE),
                |canvas, _, _| {
                    let color = match (over, closes) {
                        (true, true) => theme::ink_on(theme::alarm()),
                        (true, false) => text(),
                        (false, _) => dim(),
                    };
                    canvas.glyph(icon, (5, 5), 18, color);
                },
            );
            layers.push((glyph, area.loc, 1.0));
            if lift > 0.01 {
                let tile = self.shell.art.cached(
                    format!("button-tile-{closes}"),
                    (SIZE, SIZE),
                    |canvas, _, _| {
                        let color = if closes { theme::alarm() } else { soft() };
                        canvas.rounded((0, 0, SIZE, SIZE), 8, color);
                    },
                );
                layers.push((tile, area.loc, lift));
            }
        }

        let buffer = self.shell.art.cached(
            format!("bar-{width}-{focused}-{maximized}-{icon}-{title}"),
            (width, height),
            |canvas, font, icons| {
                let radius = if maximized { 0 } else { RADIUS };
                canvas.rounded((0, 0, width, height + radius), radius, theme::surface());
                if let Some(pixmap) = icons.get(&icon, 18) {
                    canvas.pixmap(pixmap, (10, 7));
                }
                let Some(font) = font else {
                    return;
                };
                let (font, color) = if focused {
                    (font.strong(), text())
                } else {
                    (font.clone(), dim())
                };
                let space = theme::width_at(Some(&font), TITLE, &title);
                let end = width - ENDS.1;
                let x = ((width - space) / 2).min(end - space).max(ENDS.0);
                canvas.written(&font, TITLE, &title, (x, 21), end, color);
            },
        );
        layers.push((buffer, bar.loc, 1.0));
        layers
    }
}
