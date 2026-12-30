use crate::i18n;
use crate::shell::pointer::clickable;
use smithay::input::pointer::CursorIcon;
use smithay::{
    desktop::Window,
    utils::{Logical, Point, Rectangle, Size},
};

use crate::shell::theme::Sprite;
use crate::{
    core::render,
    services::settings,
    shell::{
        decor::title_and_app,
        shadow::Depth,
        theme::{self, Canvas, accent, dim, soft, text},
    },
    state::Lume,
};

const CARD: i32 = 168;
const GAP: i32 = 14;
const TOP: i32 = 38;
/// Room under a window for its icon and title.
const NAME: i32 = 40;
const DRAG: f64 = 8.0;
const CLOSE: i32 = 28;
/// Corners of a window, and of a miniature on a desktop card.
const RADIUS: i32 = 10;
const MINI: i32 = 3;
/// How far the ring of the current desktop and its glow reach.
const HALO: i32 = 16;
/// The wallpaper behind is blurred at this fraction of the screen.
const SOFT: i32 = 8;

/// The button sits on the corner, 11 px out of the window.
fn close_button(area: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
    Rectangle::new(
        area.loc + Point::from((area.size.w + 11 - CLOSE, -11)),
        (CLOSE, CLOSE).into(),
    )
}

type Layer = (Sprite, Point<i32, Logical>, f32);

pub enum Piece {
    Layer(Layer),
    Shadow(Sprite, Rectangle<i32, Logical>, f32),
    /// Where, how much of its size and the radius of its corners, and how opaque.
    Window(Window, Point<i32, Logical>, (f64, i32), f32),
}

#[derive(Default)]
pub struct Overview {
    pub open: bool,
    progress: f32,
    drag: Option<(Window, Point<f64, Logical>)>,
    pointer: Point<f64, Logical>,
    at: Point<i32, Logical>,
}

impl Overview {
    pub fn visible(&self) -> bool {
        self.open || self.progress > 0.0
    }
}

pub struct Thumbnail {
    pub window: Window,
    pub location: Point<i32, Logical>,
    pub factor: f64,
    area: Rectangle<i32, Logical>,
}

impl Lume {
    pub fn toggle_overview(&mut self) {
        let open = !self.shell.overview.open && settings::OVERVIEW.get() == 1;
        let at = match (open, self.active_screen()) {
            (true, Some(screen)) => screen.loc,
            _ => self.shell.overview.at,
        };
        self.shell.overview = Overview {
            open,
            at,
            progress: self.shell.overview.progress,
            ..Overview::default()
        };
        if open {
            self.shell.menu.open = false;
            self.shell.context = None;
            self.close_flyout();
        }
    }

    pub fn advance_overview(&mut self, travel: f32) {
        let target = if self.shell.overview.open { 1.0 } else { 0.0 };
        let progress = &mut self.shell.overview.progress;
        *progress = render::approach(*progress, target, travel);
    }

    pub fn overview_screen(&self) -> Rectangle<i32, Logical> {
        self.output_at(self.shell.overview.at)
            .unwrap_or_else(|| Rectangle::from_size((1280, 800).into()))
    }

    fn overview_size(&self) -> Size<i32, Logical> {
        self.overview_screen().size
    }

    fn overview_local(&self, position: Point<f64, Logical>) -> Point<f64, Logical> {
        position - self.overview_screen().loc.to_f64()
    }

    /// The area of all monitors, which a desktop card stands for.
    fn desktop_area(&self) -> Rectangle<i32, Logical> {
        self.space
            .outputs()
            .filter_map(|output| self.space.output_geometry(output))
            .reduce(Rectangle::merge)
            .unwrap_or_else(|| self.overview_screen())
    }

    fn desktop_cards(&self) -> Vec<Rectangle<i32, Logical>> {
        let screen = self.overview_size();
        let count = self.desktop_count() as i32;
        let width = ((screen.w - 40) / count - GAP).clamp(60, CARD);
        let area = self.desktop_area();
        let height = width * area.size.h / area.size.w.max(1);
        let left = (screen.w - count * width - (count - 1) * GAP) / 2;
        (0..count)
            .map(|index| {
                Rectangle::new(
                    (left + index * (width + GAP), TOP).into(),
                    (width, height).into(),
                )
            })
            .collect()
    }

    pub fn thumbnails(&self) -> Vec<Thumbnail> {
        let screen = self.overview_size();
        let windows = self.windows_on(self.windows.current);
        let top = self
            .desktop_cards()
            .first()
            .map_or(TOP, |card| card.loc.y + card.size.h)
            + 80;
        let count = windows.len().max(1) as i32;
        let columns = (count as f64).sqrt().ceil() as i32;
        let rows = (count + columns - 1) / columns;
        let cell = ((screen.w - 64) / columns, (screen.h - top - 24) / rows);
        windows
            .into_iter()
            .enumerate()
            .map(|(index, (window, _))| {
                let size = window.geometry().size;
                let factor = ((cell.0 - 24) as f64 / size.w.max(1) as f64)
                    .min((cell.1 - NAME - 24) as f64 / size.h.max(1) as f64)
                    .clamp(0.05, 1.0);
                let shown: Size<i32, Logical> = (
                    (size.w as f64 * factor) as i32,
                    (size.h as f64 * factor) as i32,
                )
                    .into();
                let (column, row) = (index as i32 % columns, index as i32 / columns);
                // A last row that is not full stays in the middle.
                let spare = if row + 1 == rows {
                    (columns * rows - count) * cell.0 / 2
                } else {
                    0
                };
                let mut location: Point<i32, Logical> = (
                    32 + spare + column * cell.0 + (cell.0 - shown.w) / 2,
                    top + row * cell.1 + (cell.1 - NAME - shown.h) / 2,
                )
                    .into();
                let area = Rectangle::new(location, shown);
                if let Some((dragged, start)) = &self.shell.overview.drag
                    && *dragged == window
                {
                    location += (self.shell.overview.pointer - *start).to_i32_round();
                }
                Thumbnail {
                    window,
                    location,
                    factor,
                    area,
                }
            })
            .collect()
    }

    pub fn overview_motion(&mut self, position: Point<f64, Logical>) {
        self.shell.overview.pointer = self.overview_local(position);
    }

    pub fn overview_cursor(&self, position: Point<f64, Logical>) -> CursorIcon {
        let position = self.overview_local(position);
        let card = self
            .desktop_cards()
            .iter()
            .any(|card| card.to_f64().contains(position));
        clickable(
            card || self.thumbnails().iter().any(|thumbnail| {
                thumbnail.area.to_f64().contains(position)
                    || close_button(thumbnail.area).to_f64().contains(position)
            }),
        )
    }

    pub fn overview_press(&mut self, position: Point<f64, Logical>) {
        let position = self.overview_local(position);
        self.shell.overview.pointer = position;
        if let Some(index) = self
            .desktop_cards()
            .iter()
            .position(|card| card.to_f64().contains(position))
        {
            self.switch_desktop(index);
            return;
        }
        let hit = self
            .thumbnails()
            .into_iter()
            .find(|thumbnail| thumbnail.area.to_f64().contains(position));
        // The button leaves the window, so it is looked for on its own.
        if let Some(thumbnail) = self
            .thumbnails()
            .into_iter()
            .find(|thumbnail| close_button(thumbnail.area).to_f64().contains(position))
        {
            self.begin_close(thumbnail.window);
            return;
        }
        match hit {
            Some(thumbnail) => self.shell.overview.drag = Some((thumbnail.window, position)),
            None => self.toggle_overview(),
        }
    }

    pub fn overview_release(&mut self, position: Point<f64, Logical>) {
        let position = self.overview_local(position);
        let Some((window, start)) = self.shell.overview.drag.take() else {
            return;
        };
        let card = self
            .desktop_cards()
            .iter()
            .position(|card| card.to_f64().contains(position));
        if let Some(index) = card {
            self.send_to_desktop(&window, index);
        } else if (position.x - start.x).hypot(position.y - start.y) < DRAG {
            self.toggle_overview();
            self.focus(Some(window));
        }
    }

    /// The icon and the title under a window.
    fn name_art(&mut self, window: &Window, width: i32, hovered: bool) -> Sprite {
        let (title, app) = title_and_app(window);
        let icon = self.shell.menu.icon_for(&app);
        let title = if title.is_empty() { app } else { title };
        let key = format!(
            "overview-name-{title}-{icon}-{width}-{hovered}-{:?}",
            text()
        );
        self.shell
            .art
            .cached(key, (width, 22), |canvas, font, icons| {
                let Some(font) = font else {
                    return;
                };
                let font = if hovered { font.strong() } else { font.clone() };
                let wide = theme::raw_width(Some(&font), &title).min(width - 26);
                let left = (width - wide - 26).max(0) / 2;
                if let Some(pixmap) = icons.get(&icon, 18) {
                    canvas.pixmap(pixmap, (left, 2));
                }
                canvas.raw(&font, &title, (left + 26, 16), width, text());
            })
    }

    fn caption(&mut self, value: String, width: i32, current: bool) -> Sprite {
        let key = format!("overview-caption-{value}-{width}-{current}-{:?}", text());
        self.shell.art.cached(key, (width, 20), |canvas, font, _| {
            if let Some(font) = font {
                let font = if current { font.strong() } else { font.clone() };
                let wide = theme::width_at(Some(&font), 13.0, &value);
                let color = if current { text() } else { dim() };
                canvas.written(
                    &font,
                    13.0,
                    &value,
                    ((width - wide).max(0) / 2, 15),
                    width,
                    color,
                );
            }
        })
    }

    pub(crate) fn card_art(&mut self, (width, height): (i32, i32)) -> Sprite {
        let pixels = self
            .shell
            .wallpapers
            .card((width as u32, height as u32))
            .map(<[u8]>::to_vec);
        let key = format!(
            "overview-wall-{width}-{height}-{}-{}-{}-{}",
            settings::WALLPAPER.get(),
            settings::text(settings::PICTURE),
            settings::light(),
            pixels.is_some()
        );
        self.shell.art.cached(key, (width, height), |canvas, _, _| {
            let mut screen = Canvas::new(width, height);
            if let Some(pixels) = &pixels {
                screen.image(pixels, (width as u32, height as u32), (0, 0, width, height));
            }
            canvas.blit(&screen, (0, 0), RADIUS);
        })
    }

    /// The wallpaper out of focus: painted small and stretched by the GPU.
    fn blurred_art(&mut self, screen: Size<i32, Logical>) -> Option<Sprite> {
        let (width, height) = (screen.w / SOFT, screen.h / SOFT);
        let pixels = self
            .shell
            .wallpapers
            .card((width as u32, height as u32))?
            .to_vec();
        let key = format!(
            "overview-blur-{width}-{height}-{}-{}-{}",
            settings::WALLPAPER.get(),
            settings::text(settings::PICTURE),
            settings::light(),
        );
        let art = self.shell.art.cached(key, (width, height), |canvas, _, _| {
            canvas.image(
                &pixels,
                (width as u32, height as u32),
                (0, 0, width, height),
            );
            canvas.soften(3);
        });
        Some(art.sized((screen.w, screen.h)))
    }

    /// What goes behind a desktop card: the ring of the current one, or the
    /// outline of an empty one.
    fn frame_art(&mut self, (width, height): (i32, i32), current: bool, hover: bool) -> Sprite {
        let size = (width + HALO * 2, height + HALO * 2);
        let key = format!(
            "overview-frame-{size:?}-{current}-{hover}-{:?}-{:?}",
            accent(),
            text()
        );
        self.shell.art.cached(key, size, |canvas, _, _| {
            let around = |by: i32| (HALO - by, HALO - by, width + by * 2, height + by * 2);
            if current {
                canvas.glow(around(4), RADIUS + 4, HALO - 4, theme::halo());
                canvas.rounded(around(4), RADIUS + 4, accent());
                canvas.rounded(around(2), RADIUS + 2, theme::surface());
                return;
            }
            canvas.rounded(around(0), RADIUS, theme::pane());
            canvas.ring(around(0), RADIUS, 1, theme::edge());
            if hover {
                canvas.rounded(around(0), RADIUS, soft());
            }
        })
    }

    fn ring_art(&mut self, size: (i32, i32)) -> Sprite {
        let key = format!("overview-ring-{size:?}-{:?}", accent());
        self.shell.art.cached(key, size, |canvas, _, _| {
            canvas.ring((0, 0, size.0, size.1), RADIUS + 2, 2, theme::focus());
        })
    }

    fn close_art(&mut self, hover: bool) -> Sprite {
        let key = format!("overview-close-{hover}-{:?}", text());
        self.shell.art.cached(key, (CLOSE, CLOSE), |canvas, _, _| {
            let area = (0, 0, CLOSE, CLOSE);
            let (back, cross) = if hover {
                (theme::alarm(), theme::ink_on(theme::alarm()))
            } else {
                (theme::raised(), text())
            };
            canvas.rounded(area, CLOSE / 2, back);
            canvas.ring(area, CLOSE / 2, 1, theme::edge());
            canvas.glyph("close", (6, 6), 16, cross);
        })
    }

    pub fn overview_pieces(&mut self) -> Vec<Piece> {
        let area = self.overview_screen();
        let (screen, screen_origin) = (area.size, area.loc);
        let current = self.windows.current;
        let mut pieces = Vec::new();

        let progress = render::ease(self.shell.overview.progress);
        let places = self.windows_on(current);
        let mut thumbnails = self.thumbnails();
        if let Some((dragged, _)) = &self.shell.overview.drag {
            thumbnails.sort_by_key(|thumbnail| thumbnail.window != *dragged);
        }
        let pointer = self.shell.overview.pointer;
        let dragging = self.shell.overview.drag.is_some();
        for thumbnail in thumbnails {
            let area = thumbnail.area;
            let button = close_button(area);
            let on_button = button.to_f64().contains(pointer);
            let hovered = !dragging && (on_button || area.to_f64().contains(pointer));
            let from = places
                .iter()
                .find(|(window, _)| window == &thumbnail.window)
                .map_or(thumbnail.location, |(_, location)| {
                    *location - screen_origin
                });
            let location = from
                + (thumbnail.location - from)
                    .to_f64()
                    .upscale(progress as f64)
                    .to_i32_round();
            let factor = 1.0 + (thumbnail.factor - 1.0) * progress as f64;
            if hovered {
                let art = self.close_art(on_button);
                pieces.push(Piece::Layer((art, button.loc, progress)));
                let ring = self.ring_art((area.size.w + 4, area.size.h + 4));
                pieces.push(Piece::Layer((
                    ring,
                    location - Point::from((2, 2)),
                    progress,
                )));
            }
            pieces.push(Piece::Window(
                thumbnail.window.clone(),
                location,
                (factor, RADIUS),
                1.0,
            ));
            let width = area.size.w.max(160);
            let below = location + Point::from(((area.size.w - width) / 2, area.size.h + 12));
            let name = self.name_art(&thumbnail.window, width, hovered);
            pieces.push(Piece::Layer((name, below, progress)));
            let shadow = self.shell.art.shadow(Depth::Back, area.size);
            let shadow_area = Rectangle::new(location, area.size);
            pieces.push(Piece::Shadow(shadow, shadow_area, progress));
        }

        let mut cards = self.desktop_cards();
        if let Some(card) = cards.first() {
            let lift = ((1.0 - progress) * (card.loc.y + card.size.h + 40) as f32) as i32;
            for card in &mut cards {
                card.loc.y -= lift;
            }
        }
        if places.is_empty()
            && let Some(card) = cards.first()
        {
            let hint = self.caption(i18n::tr("No windows on this desktop").into(), 300, false);
            let at = (
                (screen.w - 300) / 2,
                (screen.h + card.loc.y + card.size.h) / 2,
            );
            pieces.push(Piece::Layer((hint, at.into(), progress)));
        }

        let desktop = self.desktop_area();
        let monitors: Vec<_> = self
            .space
            .outputs()
            .filter_map(|output| self.space.output_geometry(output))
            .collect();
        for (index, card) in cards.into_iter().enumerate() {
            let scale = card.size.w as f64 / desktop.size.w.max(1) as f64;
            let shrink = |point: Point<i32, Logical>| {
                Point::<i32, Logical>::from((
                    (point.x as f64 * scale) as i32,
                    (point.y as f64 * scale) as i32,
                ))
            };
            let active = index == current;
            let label = self.caption(
                i18n::fill("Desktop {}", &[&(index + 1).to_string()]),
                card.size.w,
                active,
            );
            let below = card.loc + Point::from((0, card.size.h + 10));
            pieces.push(Piece::Layer((label, below, 1.0)));
            let windows = self.windows_on(index);
            let empty = windows.is_empty();
            for (window, location) in windows.into_iter().rev() {
                if !desktop.contains(location) {
                    continue;
                }
                let at = card.loc + shrink(location - desktop.loc);
                pieces.push(Piece::Window(window, at, (scale, MINI), 1.0));
            }
            if active || !empty {
                for monitor in &monitors {
                    let size = shrink(monitor.size.to_point());
                    let wall = self.card_art((size.x, size.y));
                    let at = card.loc + shrink(monitor.loc - desktop.loc);
                    pieces.push(Piece::Layer((wall, at, 1.0)));
                }
            }
            let hovered = card.to_f64().contains(pointer);
            let frame = self.frame_art((card.size.w, card.size.h), active, hovered);
            pieces.push(Piece::Layer((
                frame,
                card.loc - Point::from((HALO, HALO)),
                1.0,
            )));
        }

        let key = format!(
            "overview-veil-{}-{}-{}",
            screen.w,
            screen.h,
            settings::light()
        );
        let veil = self
            .shell
            .art
            .cached(key, (screen.w, screen.h), |canvas, _, _| {
                let color = theme::pick([10, 11, 13, 117], [232, 233, 236, 102]);
                canvas.rounded((0, 0, screen.w, screen.h), 0, color);
            });
        pieces.push(Piece::Layer((veil, Point::from((0, 0)), progress)));
        if let Some(blurred) = self.blurred_art(screen) {
            pieces.push(Piece::Layer((blurred, Point::from((0, 0)), progress)));
        }
        pieces
    }
}
