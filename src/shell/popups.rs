use crate::services::disturb;
use crate::shell::pointer::clickable;
use smithay::input::pointer::CursorIcon;
use smithay::utils::{Logical, Point, Rectangle};

use crate::{
    core::render,
    services::{
        notify::{DISMISSED, EXPIRED, Icon, Notification, Popup, play},
        settings,
    },
    shell::flyout::Kind,
    shell::flyout::ago,
    shell::theme::{self, CAPTION, Sprite},
    state::Lume,
};

const WIDTH: i32 = 344;
const PAD: i32 = 14;
/// The sender's name and icon, above the notice.
const TOP: i32 = 39;
const PICTURE: i32 = 40;
const LINE: i32 = 20;
const LINES: usize = 4;
const BUTTON: i32 = 32;
const CLOSE: i32 = 40;
const GAP: i32 = 10;
pub const POPUPS: usize = 3;

/// Alarms leave room for the bar at their side.
fn side(item: &Notification) -> i32 {
    if item.alarming() { PAD + 6 } else { PAD }
}

fn text_left(item: &Notification) -> i32 {
    match item.icon {
        Some(Icon::Picture(_)) => side(item) + PICTURE + 12,
        _ => side(item),
    }
}

fn height(item: &Notification, lines: usize) -> i32 {
    let text = (lines as i32 + 1) * LINE;
    let content = match item.icon {
        Some(Icon::Picture(_)) => text.max(PICTURE),
        _ => text,
    };
    let below = if item.actions.is_empty() {
        0
    } else {
        BUTTON + 12
    };
    TOP + content + below + PAD
}

/// Whether a place in the popup is the button that dismisses it.
fn closes(at: Point<i32, Logical>) -> bool {
    (WIDTH - CLOSE..WIDTH).contains(&at.x) && (0..CLOSE).contains(&at.y)
}

/// Buttons along the bottom, in popup coordinates.
fn buttons(item: &Notification, height: i32) -> Vec<Rectangle<i32, Logical>> {
    let count = item.actions.len() as i32;
    if count == 0 {
        return Vec::new();
    }
    let left = side(item);
    let width = (WIDTH - left - PAD - (count - 1) * 8) / count;
    (0..count)
        .map(|i| {
            Rectangle::new(
                (left + i * (width + 8), height - BUTTON - PAD).into(),
                (width, BUTTON).into(),
            )
        })
        .collect()
}

/// Puts a card on the stack, or over the one it replaces. A full stack drops
/// its oldest ordinary card, so critical ones stay.
fn admit<T>(shown: &mut Vec<T>, new: T, key: impl Fn(&T) -> (u32, bool)) {
    let id = key(&new).0;
    match shown.iter().position(|old| key(old).0 == id) {
        Some(index) => shown[index] = new,
        None => shown.insert(0, new),
    }
    while shown.len() > POPUPS {
        let ordinary = shown.iter().rposition(|card| !key(card).1);
        shown.remove(ordinary.unwrap_or(shown.len() - 1));
    }
}

impl Lume {
    pub fn advance_notifications(&mut self) {
        if disturb::advance() {
            self.persist();
            if let Some(prefs) = self.prefs() {
                prefs.revision += 1;
            }
        }
        let arrived = self.services.notifications.revision();
        if arrived != self.services.notifications.seen {
            let new = arrived - self.services.notifications.seen;
            self.services.notifications.unread += new as u32;
            self.services.notifications.seen = arrived;
            self.show_popups(new as usize);
        }
        self.services.notifications.drop_closed();
        // Unread is what is still listed and was not yet seen in the history.
        let reading = self
            .shell
            .flyout
            .as_ref()
            .is_some_and(|flyout| flyout.kind == Kind::Notifications);
        let listed = if reading {
            0
        } else {
            self.services.notifications.count()
        };
        let unread = &mut self.services.notifications.unread;
        *unread = (*unread).min(listed as u32);
        let notifications = &mut self.services.notifications;
        let (expired, kept) = std::mem::take(&mut notifications.popups)
            .into_iter()
            .partition::<Vec<_>, _>(|popup| {
                popup
                    .item
                    .seconds
                    .is_some_and(|seconds| popup.item.at.elapsed().as_secs() >= seconds)
            });
        notifications.popups = kept;
        for popup in expired {
            notifications.close(popup.item.id, EXPIRED);
        }
    }

    /// Critical notifications also break through "do not disturb".
    fn show_popups(&mut self, new: usize) {
        let list = self.services.notifications.list();
        let mut sounded = false;
        for item in list.into_iter().take(new).rev() {
            if settings::DISTURB.get() != 0 && !item.critical {
                continue;
            }
            let width = WIDTH - text_left(&item) - PAD;
            let mut lines = match self.shell.art.font.as_ref() {
                Some(font) if !item.body.trim().is_empty() => {
                    font.wrap(item.body.trim_end(), theme::BODY, width)
                }
                _ => Vec::new(),
            };
            // The last line shown keeps the rest so that drawing ends it with "…".
            if lines.len() > LINES {
                let rest = lines.split_off(LINES - 1).join(" ");
                lines.push(rest);
            }
            if self.services.notifications.popups.is_empty() {
                self.shell.popup_at = self
                    .active_screen()
                    .map_or_else(Point::default, |screen| screen.loc);
            }
            admit(
                &mut self.services.notifications.popups,
                Popup { item, lines },
                |popup| (popup.item.id, popup.item.critical),
            );
            sounded = true;
        }
        if sounded {
            play("message");
        }
    }

    pub fn popup_areas(&self) -> Vec<Rectangle<i32, Logical>> {
        let Some(screen) = self.output_at(self.shell.popup_at) else {
            return Vec::new();
        };
        let (top, ..) = self.reserved_on(screen);
        let mut y = top + 12;
        self.services
            .notifications
            .popups
            .iter()
            .map(|popup| {
                let height = height(&popup.item, popup.lines.len());
                let at = screen.loc + Point::from((screen.size.w - WIDTH - 12, y));
                y += height + GAP;
                Rectangle::new(at, (WIDTH, height).into())
            })
            .collect()
    }

    pub fn popup_cursor(&self, position: Point<f64, Logical>) -> Option<CursorIcon> {
        let areas = self.popup_areas();
        let index = areas
            .iter()
            .position(|area| area.to_f64().contains(position))?;
        let area = areas[index];
        let item = &self.services.notifications.popups.get(index)?.item;
        let local = position.to_i32_floor::<i32>() - area.loc;
        let button = buttons(item, area.size.h)
            .iter()
            .any(|button| button.contains(local));
        Some(clickable(button || closes(local) || item.default_action))
    }

    /// A button runs its action, the body runs the default one; the card then
    /// goes away. Returns whether the press was on one.
    pub fn click_popup(&mut self, position: Point<f64, Logical>) -> bool {
        let areas = self.popup_areas();
        let Some(index) = areas
            .iter()
            .position(|area| area.to_f64().contains(position))
        else {
            return false;
        };
        let area = areas[index];
        let item = self.services.notifications.popups.remove(index).item;
        let local = position.to_i32_floor::<i32>() - area.loc;
        let close = closes(local);
        let pressed = buttons(&item, area.size.h)
            .iter()
            .position(|button| button.contains(local));
        let key = match pressed {
            Some(index) => item.actions.get(index).map(|(key, _)| key.as_str()),
            None => (!close && item.default_action).then_some("default"),
        };
        let notifications = &mut self.services.notifications;
        if let Some(key) = key {
            notifications.invoke(item.id, key);
        }
        if key.is_none() || !item.resident {
            notifications.close(item.id, DISMISSED);
        }
        true
    }

    pub fn popup_layers(&mut self) -> Vec<(Sprite, Point<i32, Logical>, f32)> {
        let areas = self.popup_areas();
        let popups = self.services.notifications.popups.clone();
        popups
            .iter()
            .zip(areas)
            .map(|(popup, area)| self.popup_layer(popup, area))
            .collect()
    }

    fn popup_layer(
        &mut self,
        popup: &Popup,
        area: Rectangle<i32, Logical>,
    ) -> (Sprite, Point<i32, Logical>, f32) {
        let item = &popup.item;
        let lines = &popup.lines;
        let (width, height) = (area.size.w, area.size.h);
        let pointer = self
            .seat
            .get_pointer()
            .map(|pointer| pointer.current_location().to_i32_floor::<i32>() - area.loc)
            .unwrap_or_default();
        let buttons = buttons(item, height);
        let over = buttons.iter().position(|button| button.contains(pointer));
        let leaving = closes(pointer);
        let when = ago(item.at);
        let key = format!("popup-{}-{:?}-{when}-{over:?}-{leaving}", item.id, item.at);
        let buffer = self
            .shell
            .art
            .cached(key, (width, height), |canvas, font, icons| {
                let Some(font) = font else {
                    return;
                };
                let alarming = item.alarming();
                if alarming {
                    canvas.rounded((6, PAD, 3, height - PAD * 2), 1, theme::alarm());
                }
                let mut left = side(item);
                let shown = match &item.icon {
                    Some(Icon::Own(name)) => {
                        let color = if alarming {
                            theme::alarm()
                        } else {
                            theme::dim()
                        };
                        canvas.glyph(name, (left, 13), 18, color);
                        true
                    }
                    Some(Icon::Named(name)) => match icons.get(name, 18) {
                        Some(pixmap) => {
                            canvas.pixmap(pixmap, (left, 13));
                            true
                        }
                        None => false,
                    },
                    _ => false,
                };
                left += if shown { 26 } else { 0 };
                let space = theme::width_at(Some(font), CAPTION, &when);
                let end = width - CLOSE - space - 16;
                canvas.written(font, CAPTION, &item.app, (left, 26), end, theme::dim());
                let name = theme::width_at(Some(font), CAPTION, &item.app);
                let at = if name > 0 {
                    (left + name).min(end) + 10
                } else {
                    left
                };
                canvas.written(font, CAPTION, &when, (at, 26), width, theme::dim());
                let color = if leaving {
                    canvas.rounded((width - 36, 8, 28, 28), 8, theme::soft());
                    theme::text()
                } else {
                    theme::dim()
                };
                canvas.glyph("close", (width - 31, 13), 18, color);

                if let Some(Icon::Picture(picture)) = &item.icon {
                    let long = picture.width.max(picture.height) as i32;
                    let fit = |value: u32| (value as i32 * PICTURE / long).max(1);
                    canvas.image(
                        &picture.pixels,
                        (picture.width, picture.height),
                        (side(item), TOP, fit(picture.width), fit(picture.height)),
                    );
                }
                let left = text_left(item);
                let right = width - PAD;
                let title = (left, TOP + 15);
                canvas.raw(&font.strong(), &item.summary, title, right, theme::text());
                for (index, line) in lines.iter().enumerate() {
                    let baseline = TOP + 15 + (index as i32 + 1) * LINE;
                    canvas.raw(font, line, (left, baseline), right, theme::text());
                }
                for (index, (button, (_, label))) in buttons.iter().zip(&item.actions).enumerate() {
                    let (at, size) = (button.loc, button.size);
                    canvas.button((at.x, at.y, size.w, size.h), 9, over == Some(index));
                    let spare = (size.w - theme::raw_width(Some(font), label)).max(16);
                    let start = (at.x + spare / 2, at.y + 21);
                    canvas.raw(font, label, start, at.x + size.w - 8, theme::text());
                }
            });
        let slide = (1.0 - render::ease(item.at.elapsed().as_secs_f32() / 0.2)) * 24.0;
        (buffer, area.loc + Point::from((slide as i32, 0)), 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stack_keeps_critical_cards_and_replaces_in_place() {
        let mut shown = Vec::new();
        for card in [(1, true), (2, false), (3, false), (4, false)] {
            admit(&mut shown, card, |card| *card);
        }
        assert_eq!(shown, [(4, false), (3, false), (1, true)]);
        admit(&mut shown, (3, true), |card| *card);
        assert_eq!(shown, [(4, false), (3, true), (1, true)]);
        admit(&mut shown, (5, true), |card| *card);
        assert_eq!(shown, [(5, true), (3, true), (1, true)]);
        admit(&mut shown, (6, false), |card| *card);
        assert_eq!(shown, [(5, true), (3, true), (1, true)]);
    }
}
