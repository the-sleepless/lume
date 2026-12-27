use crate::shell::theme::Font;
use crate::shell::theme::Sprite;
use smithay::input::{keyboard::Keysym, pointer::CursorIcon};

use smithay::utils::{Logical, Point, Rectangle};

use crate::{
    shell::{
        flyout::Kind,
        theme::{self, Canvas, accent, dim, focus, line, text},
    },
    state::Lume,
};

const LIMIT: usize = 4096;
const PAD: i32 = 14;
const DOT: i32 = 11;
const ICON: i32 = 26;

#[derive(Clone, Default)]
pub struct Input {
    text: String,
    cursor: usize,
    anchor: Option<usize>,
}

#[derive(PartialEq, Debug)]
pub enum Edit {
    Changed,
    Moved,
    Copy(String),
    Cut(String),
    Paste,
    Ignored,
}

#[derive(Clone, Copy, Default)]
pub struct Style {
    pub secret: bool,
    pub search: bool,
    pub focused: bool,
}

/// Where the text starts, after the lens of a search field.
fn start(style: Style) -> i32 {
    PAD + if style.search { ICON } else { 0 }
}

impl Input {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            cursor: text.len(),
            anchor: None,
            text,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn take(&mut self) -> String {
        std::mem::take(self).text
    }

    pub fn state(&self, secret: bool) -> String {
        let shown = if secret {
            self.text.chars().count().to_string()
        } else {
            self.text.clone()
        };
        format!("{shown}|{}|{:?}", self.cursor, self.anchor)
    }

    fn selection(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor.filter(|&anchor| anchor != self.cursor)?;
        Some((anchor.min(self.cursor), anchor.max(self.cursor)))
    }

    fn remove_selection(&mut self) -> bool {
        let Some((from, to)) = self.selection() else {
            self.anchor = None;
            return false;
        };
        self.text.replace_range(from..to, "");
        self.cursor = from;
        self.anchor = None;
        true
    }

    pub fn insert(&mut self, value: &str) {
        self.remove_selection();
        let line = value.lines().next().unwrap_or_default();
        let room = LIMIT.saturating_sub(self.text.chars().count());
        let clean: String = line
            .chars()
            .filter(|c| !c.is_control())
            .take(room)
            .collect();
        self.text.insert_str(self.cursor, &clean);
        self.cursor += clean.len();
    }

    fn previous(&self) -> usize {
        self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next(&self) -> usize {
        self.text[self.cursor..]
            .chars()
            .next()
            .map_or(self.cursor, |c| self.cursor + c.len_utf8())
    }

    fn step(&mut self, to: usize, extend: bool) -> Edit {
        if extend {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = to;
        Edit::Moved
    }

    pub fn key(&mut self, key: Keysym, ctrl: bool, shift: bool, secret: bool) -> Edit {
        if ctrl {
            let selected = self
                .selection()
                .map(|(from, to)| self.text[from..to].to_string());
            return match key {
                Keysym::a | Keysym::A => {
                    self.anchor = Some(0);
                    self.cursor = self.text.len();
                    Edit::Moved
                }
                Keysym::v | Keysym::V => Edit::Paste,
                Keysym::c | Keysym::C => match selected {
                    Some(value) if !secret => Edit::Copy(value),
                    _ => Edit::Ignored,
                },
                Keysym::x | Keysym::X => match selected {
                    Some(value) if !secret => {
                        self.remove_selection();
                        Edit::Cut(value)
                    }
                    _ => Edit::Ignored,
                },
                Keysym::u | Keysym::U => {
                    self.clear();
                    Edit::Changed
                }
                _ => Edit::Ignored,
            };
        }
        match key {
            Keysym::Insert if shift => Edit::Paste,
            Keysym::Left => self.step(self.previous(), shift),
            Keysym::Right => self.step(self.next(), shift),
            Keysym::Home => self.step(0, shift),
            Keysym::End => self.step(self.text.len(), shift),
            Keysym::BackSpace => {
                if !self.remove_selection() {
                    let from = self.previous();
                    self.text.replace_range(from..self.cursor, "");
                    self.cursor = from;
                }
                Edit::Changed
            }
            Keysym::Delete => {
                if !self.remove_selection() {
                    let to = self.next();
                    self.text.replace_range(self.cursor..to, "");
                }
                Edit::Changed
            }
            key => match key.key_char().filter(|c| !c.is_control()) {
                Some(c) => {
                    self.insert(c.encode_utf8(&mut [0; 4]));
                    Edit::Changed
                }
                None => Edit::Ignored,
            },
        }
    }

    fn offset(&self, font: Option<&Font>, at: usize, secret: bool) -> i32 {
        if secret {
            self.text[..at].chars().count() as i32 * DOT
        } else {
            theme::raw_width(font, &self.text[..at])
        }
    }

    fn caret(&self, font: Option<&Font>, at: usize, secret: bool) -> i32 {
        match font {
            Some(font) if !secret => font.caret(&self.text, at, theme::BODY).round() as i32,
            _ => self.offset(font, at, secret),
        }
    }

    fn scroll(&self, font: Option<&Font>, width: i32, style: Style) -> i32 {
        let room = width - PAD - start(style);
        (self.caret(font, self.cursor, style.secret) - room).max(0)
    }

    pub fn click(&mut self, font: Option<&Font>, x: i32, width: i32, style: Style) {
        let wanted = x - start(style) + self.scroll(font, width, style);
        let places = self
            .text
            .char_indices()
            .map(|(i, _)| i)
            .chain(std::iter::once(self.text.len()));
        self.cursor = places
            .min_by_key(|&i| (self.caret(font, i, style.secret) - wanted).abs())
            .unwrap_or(0);
        self.anchor = None;
    }

    pub fn paint(
        &self,
        canvas: &mut Canvas,
        font: Option<&Font>,
        area: (i32, i32, i32, i32),
        placeholder: &str,
        style: Style,
    ) {
        let (x, y, width, height) = area;
        let radius = if height >= 36 { 10 } else { 8 };
        let edge = if style.focused { focus() } else { line() };
        canvas.rounded(area, radius, theme::well());
        canvas.ring(area, radius, 1, edge);
        let middle = y + height / 2;
        if style.search {
            canvas.glyph("search", (x + PAD - 2, middle - 9), 18, dim());
        }
        let from = x + start(style);
        let right = x + width - PAD;
        let baseline = middle + 5;
        let left = from - self.scroll(font, width, style);
        if self.text.is_empty() {
            if let Some(font) = font {
                canvas.text(font, placeholder, (from, baseline), right, dim());
            }
        } else {
            if let Some((first, last)) = self.selection() {
                let one = self.caret(font, first, style.secret);
                let other = self.caret(font, last, style.secret);
                let first = (left + one.min(other)).max(from);
                let last = (left + one.max(other)).min(right);
                let marked = (first, middle - 10, (last - first).max(0), 20);
                canvas.rounded(marked, 3, theme::marked());
            }
            if style.secret {
                for dot in 0..self.text.chars().count() as i32 {
                    let at = left + dot * DOT;
                    if at >= from - 2 && at + 8 <= right + 2 {
                        canvas.rounded((at, middle - 4, 8, 8), 4, text());
                    }
                }
            } else if let Some(font) = font {
                if left == from {
                    canvas.raw(font, &self.text, (from, baseline), right, text());
                } else {
                    // Cutting characters off the start would reorder
                    // right-to-left text, so the whole line is clipped.
                    canvas.scrolled(font, &self.text, (left, baseline), (from, right), text());
                }
            }
        }
        if style.focused {
            let at = (left + self.caret(font, self.cursor, style.secret)).clamp(from, right);
            canvas.rounded((at, middle - 9, 2, 18), 1, accent());
        }
    }
}

const PASTE: (i32, i32) = (104, 40);

impl Lume {
    pub fn modifiers(&self) -> (bool, bool) {
        self.seat
            .get_keyboard()
            .map(|keyboard| keyboard.modifier_state())
            .map_or((false, false), |held| (held.ctrl, held.shift))
    }

    pub fn after_edit(&mut self, edit: Edit) {
        match edit {
            Edit::Copy(value) | Edit::Cut(value) => self.set_clipboard(value),
            Edit::Paste => self.request_paste(),
            Edit::Changed | Edit::Moved | Edit::Ignored => {}
        }
    }

    pub fn paste_text(&mut self, value: &str) {
        if self.shell.lock.is_some() {
            self.paste_lock(value);
        } else if self.settings_focused() && !self.shell.menu.open && self.shell.flyout.is_none() {
            self.paste_prefs(value);
        } else if self.flyout_editing() {
            self.paste_flyout(value);
        } else if self
            .shell
            .flyout
            .as_ref()
            .is_some_and(|flyout| flyout.kind == Kind::Launcher)
        {
            self.paste_launcher(value);
        } else if self.shell.edit.is_some() {
            self.paste_edit(value);
        } else if self.shell.menu.open {
            self.shell.menu.paste(value);
        } else {
            self.paste_note(value);
        }
    }

    pub fn offer_paste(&mut self, at: Point<i32, Logical>) {
        let end = self.output_at(at).map_or((i32::MAX, i32::MAX), |s| {
            (s.loc.x + s.size.w, s.loc.y + s.size.h)
        });
        let at = (at.x.min(end.0 - PASTE.0 - 4), at.y.min(end.1 - PASTE.1 - 4));
        self.shell.paste = Some(at.into());
    }

    pub fn paste_cursor(&self, position: Point<f64, Logical>) -> Option<CursorIcon> {
        Rectangle::new(self.shell.paste?, PASTE.into())
            .contains(position.to_i32_floor::<i32>())
            .then_some(CursorIcon::Pointer)
    }

    pub fn click_paste(&mut self, position: Point<f64, Logical>) -> bool {
        let Some(at) = self.shell.paste.take() else {
            return false;
        };
        let inside = Rectangle::new(at, PASTE.into()).contains(position.to_i32_floor::<i32>());
        if inside {
            self.request_paste();
        }
        inside
    }

    pub fn paste_layer(&mut self) -> Option<(Sprite, Point<i32, Logical>, f32)> {
        let at = self.shell.paste?;
        let buffer = self
            .shell
            .art
            .cached("paste".into(), PASTE, |canvas, font, _| {
                canvas.card((0, 0, PASTE.0, PASTE.1), 10);
                if let Some(font) = font {
                    canvas.text(font, "Paste", (PAD, PASTE.1 / 2 + 5), PASTE.0, text());
                }
            });
        Some((buffer, at, 1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(input: &mut Input, key: Keysym) -> Edit {
        input.key(key, false, false, false)
    }

    #[test]
    fn edits_in_the_middle_of_multibyte_text() {
        let mut input = Input::new("ação");
        press(&mut input, Keysym::Left);
        press(&mut input, Keysym::BackSpace);
        assert_eq!(input.text(), "aço");
        press(&mut input, Keysym::x);
        assert_eq!(input.text(), "açxo");
    }

    #[test]
    fn pasting_keeps_one_clean_line() {
        let mut input = Input::new("ab");
        input.key(Keysym::a, true, false, false);
        input.insert("se\tnha\nrm -rf");
        assert_eq!(input.text(), "senha");
    }

    #[test]
    fn a_password_is_never_copied() {
        let mut input = Input::new("segredo");
        input.key(Keysym::a, true, false, true);
        assert_eq!(input.key(Keysym::c, true, false, true), Edit::Ignored);
        assert_eq!(input.key(Keysym::x, true, false, true), Edit::Ignored);
        assert_eq!(input.key(Keysym::v, true, false, true), Edit::Paste);
        assert!(!input.state(true).contains("segredo"));
    }
}
