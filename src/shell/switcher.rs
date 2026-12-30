//! Alt+Tab: the windows of the current desktop, most recently used first,
//! shown with their contents while the modifier is held.

use std::time::Instant;

use smithay::{
    desktop::Window,
    utils::{Logical, Point, Size},
};

use crate::{
    core::{
        render,
        wake::wake,
        xwayland::{is_overlay, unmanaged},
    },
    services::apps,
    shell::{
        decor::title_and_app,
        overview::Piece,
        theme::{self, Sprite, dim, text},
    },
    state::Lume,
};

/// Widest to narrowest room for a window's picture: the first size with which
/// all windows fit on the screen is used.
const PICTURES: [(i32, i32); 4] = [(256, 160), (208, 130), (160, 100), (120, 75)];
const GAP: i32 = 8;
const PADDING: i32 = 12;
/// Around the picture inside its tile.
const INSET: i32 = 8;
/// Row under the picture with the icon and the title.
const LABEL: i32 = 34;
const ICON: i32 = 20;
/// Seconds it takes to appear, at normal speed.
const OPENING: f32 = 0.16;

type Layer = (Sprite, Point<i32, Logical>, f32);

pub struct Switcher {
    pub windows: Vec<Window>,
    pub index: usize,
    /// Modifiers that keep it open.
    pub hold: u32,
    opened: Instant,
}

/// The candidates of `available`, those in `recent` first and in that order.
fn order<T: Clone + PartialEq>(recent: &[T], available: Vec<T>) -> Vec<T> {
    let mut ordered: Vec<T> = recent
        .iter()
        .filter(|w| available.contains(w))
        .cloned()
        .collect();
    for window in available {
        if !ordered.contains(&window) {
            ordered.push(window);
        }
    }
    ordered
}

fn step(index: usize, len: usize, back: bool) -> usize {
    let len = len.max(1);
    (index + if back { len - 1 } else { 1 }) % len
}

impl Lume {
    pub(crate) fn switchable(&self) -> Vec<Window> {
        let current = self.windows.current;
        let available = self
            .space
            .elements()
            .rev()
            .filter(|window| !unmanaged(window) && !is_overlay(window))
            .cloned()
            .chain(
                self.windows
                    .minimized
                    .iter()
                    .filter(|(.., desktop)| *desktop == current)
                    .map(|(window, ..)| window.clone()),
            )
            .collect();
        order(&self.windows.recent, available)
    }

    /// Opens the switcher on the window used before this one, or moves on.
    /// `hold` empty means there is no key to release: switch at once.
    pub fn cycle(&mut self, hold: u32) {
        if let Some(switcher) = &mut self.shell.switcher {
            switcher.index = step(switcher.index, switcher.windows.len(), false);
            return;
        }
        let windows = self.switchable();
        if windows.is_empty() {
            return;
        }
        let focused = self.focused_window();
        let index = if focused.as_ref() == windows.first() {
            1 % windows.len()
        } else {
            0
        };
        self.shell.switcher = Some(Switcher {
            windows,
            index,
            hold,
            opened: Instant::now(),
        });
        if hold == 0 {
            self.finish_switch();
        }
    }

    pub fn step_switcher(&mut self, back: bool) {
        if let Some(switcher) = &mut self.shell.switcher {
            switcher.index = step(switcher.index, switcher.windows.len(), back);
        }
    }

    pub fn finish_switch(&mut self) {
        let Some(mut switcher) = self.shell.switcher.take() else {
            return;
        };
        if switcher.index < switcher.windows.len() {
            let window = switcher.windows.swap_remove(switcher.index);
            self.raise_window(window);
        }
    }

    /// The panel and, to be drawn over it, the contents of the windows.
    pub fn switcher_layer(&mut self) -> Option<(Layer, Vec<Piece>)> {
        let switcher = self.shell.switcher.as_ref()?;
        let pointer = self.seat.get_pointer()?.current_location().to_i32_round();
        let screen = self.output_at(pointer)?;
        let count = switcher.windows.len();
        let selected = switcher.index;
        let (picture, columns) = fit(count, (screen.size.w, screen.size.h));
        let tile = tile_of(picture);
        let step = (tile.0 + GAP, tile.1 + GAP);
        let rows = count.div_ceil(columns);
        let size = Size::<i32, Logical>::from((
            count.min(columns) as i32 * step.0 - GAP + PADDING * 2,
            rows as i32 * step.1 - GAP + PADDING * 2,
        ));
        let progress = render::ease(switcher.opened.elapsed().as_secs_f32() / OPENING);
        if progress < 1.0 {
            wake();
        }
        // It rises a little as it appears, like the menu.
        let rise = ((1.0 - progress) * 14.0).round() as i32;
        let location = screen.loc
            + Point::from((
                (screen.size.w - size.w) / 2,
                (screen.size.h - size.h) / 2 + rise,
            ));
        let place = |at: usize| {
            (
                PADDING + (at % columns) as i32 * step.0,
                PADDING + (at / columns) as i32 * step.1,
            )
        };
        let windows: Vec<Piece> = switcher
            .windows
            .iter()
            .enumerate()
            .map(|(at, window)| {
                let real = window.geometry().size;
                let factor = (picture.0 as f64 / real.w.max(1) as f64)
                    .min(picture.1 as f64 / real.h.max(1) as f64)
                    .min(1.0);
                let shown = (
                    (real.w as f64 * factor) as i32,
                    (real.h as f64 * factor) as i32,
                );
                let (x, y) = place(at);
                let corner = location
                    + Point::from((
                        x + INSET + (picture.0 - shown.0) / 2,
                        y + INSET + (picture.1 - shown.1) / 2,
                    ));
                Piece::Window(window.clone(), corner, (factor, 6), progress)
            })
            .collect();
        let entries: Vec<(String, String, String)> = switcher
            .windows
            .iter()
            .map(|window| {
                let (title, app) = title_and_app(window);
                let icon = self.shell.menu.icon_for(&app);
                let initial = self.shell.menu.initial_for(&app);
                let title = if title.is_empty() {
                    apps::name(&app)
                } else {
                    title
                };
                (title, icon, initial)
            })
            .collect();
        let key = format!("switcher-{selected}-{columns}-{picture:?}-{entries:?}");
        let sprite = self
            .shell
            .art
            .cached(key, (size.w, size.h), |canvas, font, icons| {
                for (at, (title, icon, initial)) in entries.iter().enumerate() {
                    let (x, y) = place(at);
                    let here = at == selected;
                    if here {
                        canvas.rounded((x, y, tile.0, tile.1), 11, theme::soft());
                        let mark = (x + tile.0 / 2 - 11, y + tile.1 - 5, 22, 3);
                        canvas.lit(mark, 1);
                    }
                    let Some(font) = font else {
                        continue;
                    };
                    let (left, top) = (x + INSET, y + INSET * 2 + picture.1);
                    if let Some(pixmap) = icons.get(icon, ICON as u32) {
                        canvas.pixmap(pixmap, (left, top));
                    } else {
                        canvas.rounded((left, top, ICON, ICON), 6, theme::key());
                        let strong = font.strong();
                        let wide = theme::width_at(Some(&strong), 12.0, initial);
                        let start = (left + (ICON - wide) / 2, top + 15);
                        canvas.written(&strong, 12.0, initial, start, left + ICON, text());
                    }
                    let (font, color) = if here {
                        (font.strong(), text())
                    } else {
                        (font.clone(), dim())
                    };
                    let start = (left + ICON + 8, top + 15);
                    canvas.raw(&font, title, start, x + tile.0 - INSET, color);
                }
            });
        Some(((sprite, location, progress), windows))
    }
}

fn tile_of(picture: (i32, i32)) -> (i32, i32) {
    (picture.0 + INSET * 2, picture.1 + INSET * 3 + LABEL - INSET)
}

/// The size of the pictures and how many tiles go in a row.
fn fit(count: usize, screen: (i32, i32)) -> ((i32, i32), usize) {
    let columns = |picture| {
        let step = tile_of(picture).0 + GAP;
        ((screen.0 - PADDING * 4) / step).clamp(1, 6) as usize
    };
    let picture = PICTURES
        .into_iter()
        .find(|&picture| {
            let rows = count.div_ceil(columns(picture)) as i32;
            rows * (tile_of(picture).1 + GAP) <= screen.1 - PADDING * 4
        })
        .unwrap_or(PICTURES[PICTURES.len() - 1]);
    (picture, columns(picture))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_windows_come_first_and_none_is_left_out() {
        assert_eq!(order(&[3, 9, 1], vec![1, 2, 3]), [3, 1, 2]);
    }

    #[test]
    fn pictures_shrink_until_every_window_fits() {
        assert_eq!(fit(3, (1920, 1080)).0, PICTURES[0]);
        let (picture, columns) = fit(30, (1280, 720));
        assert!(picture.0 < PICTURES[0].0);
        assert!(30usize.div_ceil(columns) as i32 * (tile_of(picture).1 + GAP) < 720);
    }

    #[test]
    fn stepping_wraps_both_ways() {
        assert_eq!(step(2, 3, false), 0);
        assert_eq!(step(0, 3, true), 2);
        assert_eq!(step(0, 0, false), 0);
    }
}
