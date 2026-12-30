use crate::shell::pointer::clickable;
use smithay::input::pointer::CursorIcon;
use std::time::Instant;

use crate::shell::theme::Sprite;
use smithay::{
    desktop::Window,
    utils::{Logical, Point, Rectangle, Size},
};

use crate::{
    services::apps,
    shell::{
        decor::title_and_app,
        overview::Piece,
        theme::{self, dim, soft, text},
    },
    state::Lume,
};

const CARD: (i32, i32) = (224, 170);
const TITLE: i32 = 34;
const INSET: i32 = 8;
const CLOSE: i32 = 24;
const SHOW: f32 = 0.35;
const HIDE: f32 = 0.3;

#[derive(Clone)]
pub struct Preview {
    panel: u32,
    item: String,
    since: Instant,
    shown: bool,
    left: Option<Instant>,
}

impl Preview {
    /// The panel it stands on, once it shows.
    pub fn over(&self) -> Option<u32> {
        self.shown.then_some(self.panel)
    }
}

struct Card {
    window: Window,
    area: Rectangle<i32, Logical>,
}

fn close_of(card: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
    Rectangle::new(
        card.loc + Point::from((card.size.w - CLOSE - 5, 5)),
        (CLOSE, CLOSE).into(),
    )
}

impl Lume {
    fn preview_cards(&self) -> Option<(Rectangle<i32, Logical>, Vec<Card>)> {
        let preview = self
            .shell
            .panels
            .preview
            .as_ref()
            .filter(|preview| preview.shown)?;
        let (spec, frame) = self.panel_frame(preview.panel)?;
        let cell = self
            .cells(&spec, frame)
            .into_iter()
            .find(|cell| cell.key() == preview.item && !cell.windows.is_empty())?;
        let screen = self.output_area(&spec.monitor)?;
        let fitting = ((screen.size.w - 24) / CARD.0).max(1) as usize;
        let count = cell.windows.len().min(fitting) as i32;
        let size = Size::from((count * CARD.0 + INSET * 2, CARD.1 + INSET * 2));
        let center = cell.area.loc + Point::from((cell.area.size.w / 2, cell.area.size.h / 2));
        let location = self.beside(Some(spec.id), Some(center), size);
        let cards = cell
            .windows
            .into_iter()
            .take(fitting)
            .enumerate()
            .map(|(index, window)| Card {
                window,
                area: Rectangle::new(
                    location + Point::from((INSET + index as i32 * CARD.0, INSET)),
                    CARD.into(),
                ),
            })
            .collect();
        Some((Rectangle::new(location, size), cards))
    }

    pub fn preview_area(&self) -> Option<Rectangle<i32, Logical>> {
        self.preview_cards().map(|(area, _)| area)
    }

    pub fn show_preview(&mut self, panel: u32, item: String) {
        self.shell.panels.preview = Some(Preview {
            panel,
            item,
            since: Instant::now(),
            shown: true,
            left: None,
        });
    }

    pub fn advance_preview(&mut self) {
        let busy = self.shell.menu.open
            || self.shell.context.is_some()
            || self.shell.flyout.is_some()
            || self.shell.edit.is_some()
            || self.shell.lock.is_some()
            || self.shell.overview.open
            || self.shell.panels.drag.is_some();
        if busy {
            self.shell.panels.preview = None;
            return;
        }
        let Some(position) = self
            .seat
            .get_pointer()
            .map(|pointer| pointer.current_location())
        else {
            return;
        };
        let under = self
            .spot_at(position)
            .filter(|(_, cell)| !cell.windows.is_empty())
            .map(|(spot, cell)| (spot.panel, cell.key()));
        let inside = self
            .preview_area()
            .is_some_and(|area| area.to_f64().contains(position));
        let Some(preview) = &mut self.shell.panels.preview else {
            self.shell.panels.preview = under.map(|(panel, item)| Preview {
                panel,
                item,
                since: Instant::now(),
                shown: false,
                left: None,
            });
            return;
        };
        match under {
            Some((panel, item)) if (panel, &item) != (preview.panel, &preview.item) => {
                preview.panel = panel;
                preview.item = item;
                preview.since = Instant::now();
                preview.left = None;
            }
            Some(_) => {
                preview.left = None;
                preview.shown |= preview.since.elapsed().as_secs_f32() >= SHOW;
            }
            None if inside => preview.left = None,
            None => {
                let left = *preview.left.get_or_insert_with(Instant::now);
                if !preview.shown || left.elapsed().as_secs_f32() >= HIDE {
                    self.shell.panels.preview = None;
                }
            }
        }
    }

    pub fn preview_cursor(&self, position: Point<f64, Logical>) -> Option<CursorIcon> {
        let (area, cards) = self.preview_cards()?;
        area.to_f64().contains(position).then(|| {
            clickable(
                cards
                    .iter()
                    .any(|card| card.area.to_f64().contains(position)),
            )
        })
    }

    pub fn click_preview(&mut self, position: Point<f64, Logical>) -> bool {
        let Some((area, cards)) = self.preview_cards() else {
            return false;
        };
        if !area.to_f64().contains(position) {
            return false;
        }
        if let Some(card) = cards
            .into_iter()
            .find(|card| card.area.to_f64().contains(position))
        {
            if close_of(card.area).to_f64().contains(position) {
                self.begin_close(card.window);
            } else {
                self.shell.panels.preview = None;
                self.raise_window(card.window);
            }
        }
        true
    }

    pub fn preview_pieces(&mut self) -> Vec<Piece> {
        let Some((_, cards)) = self.preview_cards() else {
            return Vec::new();
        };
        let Some(position) = self
            .seat
            .get_pointer()
            .map(|pointer| pointer.current_location())
        else {
            return Vec::new();
        };
        let mut pieces = Vec::new();
        for card in cards {
            let hovered = card.area.to_f64().contains(position);
            let over_close = close_of(card.area).to_f64().contains(position);
            if hovered {
                let art = self.close_mark(over_close);
                pieces.push(Piece::Layer((art, close_of(card.area).loc, 1.0)));
            }
            let size = card.window.geometry().size;
            let room = (CARD.0 - INSET * 2, CARD.1 - TITLE - INSET * 2);
            let factor = (room.0 as f64 / size.w.max(1) as f64)
                .min(room.1 as f64 / size.h.max(1) as f64)
                .min(1.0);
            let shown = (
                (size.w as f64 * factor) as i32,
                (size.h as f64 * factor) as i32,
            );
            let at = card.area.loc
                + Point::from(((CARD.0 - shown.0) / 2, TITLE + (room.1 - shown.1) / 2));
            pieces.push(Piece::Window(card.window.clone(), at, (factor, 6), 1.0));
            let label = self.card_label(&card.window, hovered);
            pieces.push(Piece::Layer((label, card.area.loc, 1.0)));
        }
        pieces
    }

    fn close_mark(&mut self, hover: bool) -> Sprite {
        let key = format!("preview-close-{hover}");
        self.shell.art.cached(key, (CLOSE, CLOSE), |canvas, _, _| {
            let color = if hover {
                canvas.rounded((0, 0, CLOSE, CLOSE), 7, theme::alarm());
                theme::ink_on(theme::alarm())
            } else {
                dim()
            };
            canvas.glyph("close", (4, 4), 16, color);
        })
    }

    fn card_label(&mut self, window: &Window, hovered: bool) -> Sprite {
        let (title, app) = title_and_app(window);
        let title = if title.is_empty() {
            apps::name(&app)
        } else {
            title
        };
        let here = self.focused_window().as_ref() == Some(window);
        let key = format!("preview-{title}-{hovered}-{here}");
        self.shell.art.cached(key, CARD, |canvas, font, _| {
            if hovered {
                canvas.rounded((0, 0, CARD.0, CARD.1), 9, soft());
            }
            if here {
                canvas.lit((CARD.0 / 2 - 11, CARD.1 - 7, 22, 3), 1);
            }
            if let Some(font) = font {
                let font = if here { font.strong() } else { font.clone() };
                canvas.raw(&font, &title, (12, 22), CARD.0 - CLOSE - 12, text());
            }
        })
    }
}
