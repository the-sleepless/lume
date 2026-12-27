//! Alt+Tab: the windows of the current desktop, most recently used first,
//! shown while the modifier is held.

use smithay::{
    desktop::Window,
    utils::{Logical, Point, Size},
};

use crate::{
    core::xwayland::unmanaged,
    shell::{
        decor::title_and_app,
        theme::{self, Sprite, dim, text},
    },
    state::Lume,
};

const TILE: (i32, i32) = (136, 126);
const GAP: i32 = 6;
const PADDING: i32 = 12;
const ICON: i32 = 60;

pub struct Switcher {
    pub windows: Vec<Window>,
    pub index: usize,
    /// Modifiers that keep it open.
    pub hold: u32,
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
            .filter(|window| !unmanaged(window))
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

    pub fn switcher_layer(&mut self) -> Option<(Sprite, Point<i32, Logical>, f32)> {
        let switcher = self.shell.switcher.as_ref()?;
        let pointer = self.seat.get_pointer()?.current_location().to_i32_round();
        let screen = self.output_at(pointer)?;
        let step = (TILE.0 + GAP, TILE.1 + GAP);
        let columns = ((screen.size.w - PADDING * 4) / step.0).clamp(1, 8) as usize;
        let count = switcher.windows.len();
        let selected = switcher.index;
        let rows = count.div_ceil(columns);
        let size = Size::<i32, Logical>::from((
            count.min(columns) as i32 * step.0 - GAP + PADDING * 2,
            rows as i32 * step.1 - GAP + PADDING * 2,
        ));
        let entries: Vec<(String, String, String)> = switcher
            .windows
            .iter()
            .map(|window| {
                let (title, app) = title_and_app(window);
                let icon = self.shell.menu.icon_for(&app);
                (title, icon, self.shell.menu.initial_for(&app))
            })
            .collect();
        let key = format!("switcher-{selected}-{columns}-{entries:?}");
        let sprite = self
            .shell
            .art
            .cached(key, (size.w, size.h), |canvas, font, icons| {
                for (at, (title, icon, initial)) in entries.iter().enumerate() {
                    let x = PADDING + (at % columns) as i32 * step.0;
                    let y = PADDING + (at / columns) as i32 * step.1;
                    let here = at == selected;
                    if here {
                        canvas.rounded((x, y, TILE.0, TILE.1), 11, theme::soft());
                        let mark = (x + TILE.0 / 2 - 11, y + TILE.1 - 9, 22, 3);
                        canvas.lit(mark, 1);
                    }
                    let left = x + (TILE.0 - ICON) / 2;
                    let Some(font) = font else {
                        continue;
                    };
                    if let Some(pixmap) = icons.get(icon, ICON as u32) {
                        canvas.pixmap(pixmap, (left, y + 16));
                    } else {
                        let tile = (left, y + 16, ICON, ICON);
                        canvas.rounded(tile, 15, theme::key());
                        let strong = font.strong();
                        let wide = theme::width_at(Some(&strong), 30.0, initial);
                        let start = (left + (ICON - wide) / 2, y + 57);
                        canvas.written(&strong, 30.0, initial, start, left + ICON, text());
                    }
                    let (font, color) = if here {
                        (font.strong(), text())
                    } else {
                        (font.clone(), dim())
                    };
                    let wide = theme::raw_width(Some(&font), title);
                    let start = x + ((TILE.0 - wide) / 2).max(10);
                    canvas.raw(&font, title, (start, y + 102), x + TILE.0 - 10, color);
                }
            });
        let location =
            screen.loc + Point::from(((screen.size.w - size.w) / 2, (screen.size.h - size.h) / 2));
        Some((sprite, location, 1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_windows_come_first_and_none_is_left_out() {
        assert_eq!(order(&[3, 9, 1], vec![1, 2, 3]), [3, 1, 2]);
    }

    #[test]
    fn stepping_wraps_both_ways() {
        assert_eq!(step(2, 3, false), 0);
        assert_eq!(step(0, 3, true), 2);
        assert_eq!(step(0, 0, false), 0);
    }
}
