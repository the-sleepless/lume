use crate::i18n;
use crate::services::apps;
use crate::shell::pointer::clickable;
use smithay::input::pointer::CursorIcon;
use std::time::Instant;

use crate::shell::theme::Sprite;
use smithay::utils::{Logical, Point, Rectangle, Size};

use crate::{
    services::{
        screencast::{Reply, Source},
        settings,
    },
    shell::decor::title_and_app,
    shell::theme::{self, BODY, CAPTION, dim, on_accent, text},
    shell::welcome,
    state::Lume,
};

const SECONDS: u64 = 10;
const SHARE_SECONDS: u64 = 30;
const SIZE: (i32, i32) = (440, 196);
const MONITOR: u32 = 1;
const WINDOW: u32 = 2;
const ROW: i32 = 34;
const ROWS_TOP: i32 = 132;
const WINDOWS: usize = 6;
const MONITORS: usize = 4;
const KEEP: (i32, i32, i32, i32) = (228, 138, 188, 38);
const REVERT: (i32, i32, i32, i32) = (24, 138, 188, 38);

pub struct Confirm {
    since: Instant,
    change: Change,
}

enum Change {
    Settings(Vec<(String, String)>),
    Leave,
    /// Shown in the first session, to read and close.
    Welcome,
    Share {
        app: String,
        choices: Vec<(String, Source)>,
        picked: Option<usize>,
        reply: Reply,
    },
}

impl Confirm {
    fn left(&self) -> u64 {
        let seconds = match self.change {
            Change::Share { .. } => SHARE_SECONDS,
            Change::Welcome => return u64::MAX,
            _ => SECONDS,
        };
        seconds.saturating_sub(self.since.elapsed().as_secs())
    }
}

pub fn risky(key: &str) -> bool {
    [
        "mode-",
        "rotation-",
        "profile-",
        "shortcut-",
        "app-shortcut-",
    ]
    .iter()
    .any(|prefix| key.starts_with(prefix))
        || [
            "primary-monitor",
            "scale",
            "left-handed",
            "speed",
            "acceleration",
            "layouts",
        ]
        .contains(&key)
}

impl Lume {
    pub fn start_confirm(&mut self, undo: Vec<(String, String)>) {
        self.shell.confirm_at = self
            .active_screen()
            .map_or_else(Point::default, |screen| screen.loc);
        let mut undo = undo;
        if let Some(Confirm {
            change: Change::Settings(mut earlier),
            ..
        }) = self.shell.confirm.take()
        {
            undo.retain(|(key, _)| earlier.iter().all(|(other, _)| other != key));
            undo.append(&mut earlier);
        }
        self.shell.confirm = Some(Confirm {
            since: Instant::now(),
            change: Change::Settings(undo),
        });
    }

    /// Presents the system once, the first time this user starts Lume.
    pub fn introduce(&mut self) {
        let seen = settings::directory().join("welcomed");
        if seen.exists() {
            return;
        }
        if let Err(error) =
            std::fs::create_dir_all(settings::directory()).and_then(|()| std::fs::write(&seen, ""))
        {
            eprintln!("the welcome will be shown again: {error}");
        }
        self.shell.confirm_at = self
            .active_screen()
            .map_or_else(Point::default, |screen| screen.loc);
        self.shell.confirm = Some(Confirm {
            since: Instant::now(),
            change: Change::Welcome,
        });
    }

    pub fn ask_to_leave(&mut self) {
        // The welcome asks nothing, so leaving goes before it.
        if self
            .shell
            .confirm
            .as_ref()
            .is_some_and(|confirm| !matches!(confirm.change, Change::Welcome))
        {
            return;
        }
        self.close_flyout();
        self.shell.menu.open = false;
        self.shell.context = None;
        self.shell.overview = Default::default();
        self.shell.screenshot = Default::default();
        self.shell.confirm_at = self
            .active_screen()
            .map_or_else(Point::default, |screen| screen.loc);
        self.shell.confirm = Some(Confirm {
            since: Instant::now(),
            change: Change::Leave,
        });
    }

    pub fn ask_to_share(&mut self, app: String, types: u32, reply: Reply) {
        let Some(screen) = self.active_screen() else {
            return;
        };
        if self.shell.confirm.is_some() {
            return;
        }
        let zoom = self.scale();
        let mut choices = Vec::new();
        if types & MONITOR != 0 {
            let outputs: Vec<_> = self.space.outputs().cloned().collect();
            let several = outputs.len() > 1;
            for output in outputs.iter().take(MONITORS) {
                let (Some(area), Some(mode)) =
                    (self.space.output_geometry(output), output.current_mode())
                else {
                    continue;
                };
                let size = output.current_transform().transform_size(mode.size);
                let source = Source {
                    window: None,
                    at: area.loc.into(),
                    logical: area.size.into(),
                    pixels: (size.w as u32, size.h as u32),
                    region: None,
                };
                let name = match several {
                    false => i18n::tr("Entire screen").to_string(),
                    true if area == screen => i18n::fill("Screen {} (this one)", &[&output.name()]),
                    true => i18n::fill("Screen {}", &[&output.name()]),
                };
                choices.push((name, source));
            }
        }
        if types & MONITOR != 0 {
            let source = Source {
                window: None,
                at: screen.loc.into(),
                logical: screen.size.into(),
                pixels: (0, 0),
                region: Some([0; 4]),
            };
            choices.push((i18n::tr("Part of this screen…").to_string(), source));
        }
        if types & WINDOW != 0 {
            for window in self.switchable().into_iter().take(WINDOWS) {
                let size = window.geometry().size;
                let pixels = size.to_f64().to_physical(zoom).to_i32_round::<i32>();
                if pixels.w <= 0 || pixels.h <= 0 {
                    continue;
                }
                let (title, class) = title_and_app(&window);
                let name = if title.is_empty() {
                    apps::name(&class)
                } else {
                    title
                };
                let source = Source {
                    window: Some(window),
                    at: screen.loc.into(),
                    logical: size.into(),
                    pixels: (pixels.w as u32, pixels.h as u32),
                    region: None,
                };
                choices.push((
                    name.chars().filter(|c| !c.is_control()).take(60).collect(),
                    source,
                ));
            }
        }
        if choices.is_empty() {
            return;
        }
        let picked = None;
        self.close_flyout();
        self.shell.menu.open = false;
        self.shell.context = None;
        self.shell.overview = Default::default();
        self.shell.screenshot = Default::default();
        self.shell.confirm_at = screen.loc;
        let app = apps::name(&app)
            .chars()
            .filter(|c| !c.is_control())
            .take(40)
            .collect();
        self.shell.confirm = Some(Confirm {
            since: Instant::now(),
            change: Change::Share {
                app,
                choices,
                picked,
                reply,
            },
        });
    }

    /// Closes the question, or the choice of a region, of an application that
    /// left before the answer.
    pub fn withdraw_share(&mut self, session: &str) {
        if let Some(Confirm {
            change: Change::Share { reply, .. },
            ..
        }) = &self.shell.confirm
            && reply.session() == session
        {
            self.shell.confirm = None;
        }
        if self
            .shell
            .screenshot
            .share()
            .is_some_and(|reply| reply.session() == session)
        {
            self.shell.screenshot = Default::default();
        }
    }

    pub fn accept_by_key(&mut self) {
        if !matches!(
            self.shell.confirm,
            Some(Confirm {
                change: Change::Share { .. },
                ..
            })
        ) {
            self.keep_changes();
        }
    }

    pub fn keep_changes(&mut self) {
        match self.shell.confirm.take().map(|confirm| confirm.change) {
            Some(Change::Settings(_)) => self.persist(),
            Some(Change::Leave) => self.loop_signal.stop(),
            Some(Change::Share {
                mut choices,
                picked,
                reply,
                ..
            }) => {
                if let Some(index) = picked.filter(|index| *index < choices.len()) {
                    let source = choices.swap_remove(index).1;
                    if source.region.is_some() {
                        self.request_region(reply);
                    } else {
                        reply.allow(source);
                    }
                }
            }
            Some(Change::Welcome) | None => {}
        }
    }

    pub fn revert_changes(&mut self) {
        let Some(Change::Settings(undo)) = self.shell.confirm.take().map(|confirm| confirm.change)
        else {
            return;
        };
        for (key, value) in &undo {
            settings::write(key, value);
        }
        let keys: Vec<String> = undo.into_iter().map(|(key, _)| key).collect();
        self.apply_keys(&keys);
        self.persist();
    }

    pub fn advance_confirm(&mut self) {
        if self
            .shell
            .confirm
            .as_ref()
            .is_some_and(|confirm| confirm.left() == 0)
        {
            self.revert_changes();
        }
    }

    fn confirm_size(&self) -> (i32, i32) {
        match &self.shell.confirm {
            Some(Confirm {
                change: Change::Share { choices, .. },
                ..
            }) => (SIZE.0, ROWS_TOP + choices.len() as i32 * ROW + 66),
            Some(Confirm {
                change: Change::Welcome,
                ..
            }) => welcome::SIZE,
            _ => SIZE,
        }
    }

    pub fn confirm_area(&self) -> Option<Rectangle<i32, Logical>> {
        self.shell.confirm.as_ref()?;
        let screen = self.output_at(self.shell.confirm_at)?;
        let size = Size::from(self.confirm_size());
        let location =
            screen.loc + Point::from(((screen.size.w - size.w) / 2, (screen.size.h - size.h) / 2));
        Some(Rectangle::new(location, size))
    }

    pub fn confirm_cursor(&self, position: Point<f64, Logical>) -> CursorIcon {
        let (Some(area), Some(confirm)) = (self.confirm_area(), &self.shell.confirm) else {
            return CursorIcon::Default;
        };
        let local = position.to_i32_floor::<i32>() - area.loc;
        let inside = |(x, y, w, h): (i32, i32, i32, i32)| {
            local.x >= x && local.x < x + w && local.y >= y && local.y < y + h
        };
        let down = area.size.h - SIZE.1;
        let button = |(x, y, w, h): (i32, i32, i32, i32)| inside((x, y + down, w, h));
        let row = match &confirm.change {
            Change::Share { choices, .. } => (0..choices.len())
                .any(|row| inside((24, ROWS_TOP + row as i32 * ROW, SIZE.0 - 48, ROW - 4))),
            _ => false,
        };
        if matches!(confirm.change, Change::Welcome) {
            return clickable(inside(welcome::CLOSE) || inside(welcome::BUTTON));
        }
        let unpicked = matches!(confirm.change, Change::Share { picked: None, .. });
        clickable(row || button(REVERT) || button(KEEP) && !unpicked)
    }

    pub fn click_confirm(&mut self, position: Point<f64, Logical>) {
        let Some(area) = self.confirm_area() else {
            return;
        };
        let local = position.to_i32_floor::<i32>() - area.loc;
        let inside = |(x, y, w, h): (i32, i32, i32, i32)| {
            local.x >= x && local.x < x + w && local.y >= y && local.y < y + h
        };
        let down = area.size.h - SIZE.1;
        let button = |(x, y, w, h): (i32, i32, i32, i32)| (x, y + down, w, h);
        if let Some(Confirm {
            change: Change::Share {
                choices, picked, ..
            },
            ..
        }) = &mut self.shell.confirm
            && let Some(row) = (0..choices.len())
                .find(|row| inside((24, ROWS_TOP + *row as i32 * ROW, SIZE.0 - 48, ROW - 4)))
        {
            *picked = Some(row);
            return;
        }
        if matches!(
            self.shell.confirm,
            Some(Confirm {
                change: Change::Welcome,
                ..
            })
        ) {
            if inside(welcome::CLOSE) || inside(welcome::BUTTON) {
                self.shell.confirm = None;
            }
            return;
        }
        if inside(button(KEEP)) {
            let unpicked = matches!(
                self.shell.confirm,
                Some(Confirm {
                    change: Change::Share { picked: None, .. },
                    ..
                })
            );
            if !unpicked {
                self.keep_changes();
            }
        } else if inside(button(REVERT)) {
            self.revert_changes();
        }
    }

    fn welcome_layer(&mut self) -> Option<(Sprite, Point<i32, Logical>, f32)> {
        let area = self.confirm_area()?;
        let key = format!("welcome-{}-{}", i18n::code(), settings::light());
        let buffer = self
            .shell
            .art
            .cached(key, welcome::SIZE, |canvas, font, _| {
                if let Some(font) = font {
                    welcome::paint(canvas, font);
                }
            });
        Some((buffer, area.loc, 1.0))
    }

    pub fn confirm_layer(&mut self) -> Option<(Sprite, Point<i32, Logical>, f32)> {
        let confirm = self.shell.confirm.as_ref()?;
        if matches!(confirm.change, Change::Welcome) {
            return self.welcome_layer();
        }
        let left = confirm.left();
        let leaving = matches!(confirm.change, Change::Leave);
        let sharing = match &confirm.change {
            Change::Share {
                app,
                choices,
                picked,
                ..
            } => {
                let app = if app.is_empty() {
                    "An application"
                } else {
                    app
                };
                let names: Vec<String> = choices.iter().map(|(name, _)| name.clone()).collect();
                Some((app.to_string(), names, *picked))
            }
            _ => None,
        };
        let area = self.confirm_area()?;
        let key = format!("confirm-{left}-{leaving}-{sharing:?}");
        let size = (area.size.w, area.size.h);
        let down = size.1 - SIZE.1;
        let buffer = self.shell.art.cached(key, size, |canvas, font, _| {
            let Some(font) = font else {
                return;
            };
            let second = i18n::tr(if left == 1 { "second" } else { "seconds" });
            let left = left.to_string();
            let (title, message, hint, no, yes) = if let Some((app, ..)) = &sharing {
                (
                    "Share what you see?",
                    i18n::fill("{} wants to see your screen.", &[i18n::tr(app)]),
                    "Pick one and click Share. Esc refuses.",
                    "Refuse",
                    "Share",
                )
            } else if leaving {
                (
                    "Leave the session?",
                    i18n::fill(
                        "Open applications will close. Cancels in {} {}.",
                        &[&left, second],
                    ),
                    "Enter leaves, Esc cancels.",
                    "Cancel",
                    "Leave",
                )
            } else {
                (
                    "Keep these changes?",
                    i18n::fill("The previous settings return in {} {}.", &[&left, second]),
                    "Enter keeps, Esc reverts.",
                    "Revert now",
                    "Keep changes",
                )
            };
            let strong = font.strong();
            let right = SIZE.0 - 24;
            canvas.sized(&strong, 20.0, title, (24, 42), right, text());
            // Translations are often longer than one line.
            let mut baseline = 70;
            for line in font.wrap(&message, BODY, right - 24).iter().take(2) {
                canvas.text(font, line, (24, baseline), right, text());
                baseline += 20;
            }
            canvas.sized(font, CAPTION, hint, (24, baseline + 2), right, dim());
            let mut ready = true;
            if let Some((_, names, picked)) = &sharing {
                ready = picked.is_some();
                for (row, name) in names.iter().enumerate() {
                    let area = (24, ROWS_TOP + row as i32 * ROW, SIZE.0 - 48, ROW - 4);
                    let chosen = *picked == Some(row);
                    canvas.button(area, 8, chosen);
                    if chosen {
                        canvas.ring(area, 8, 2, theme::focus());
                        canvas.glyph("check", (SIZE.0 - 52, area.1 + 7), 16, text());
                    }
                    let font = if chosen { &strong } else { font };
                    canvas.raw(font, name, (36, area.1 + 20), SIZE.0 - 60, text());
                }
            }
            let keep = (KEEP.0, KEEP.1 + down, KEEP.2, KEEP.3);
            let revert = (REVERT.0, REVERT.1 + down, REVERT.2, REVERT.3);
            canvas.button(revert, 9, false);
            let mut color = on_accent();
            if ready {
                canvas.primary(keep, 9, false);
            } else {
                canvas.button(keep, 9, false);
                color = dim();
            }
            for ((x, y, w, _), font, label, color) in
                [(revert, font, no, text()), (keep, &strong, yes, color)]
            {
                let start = x + (w - theme::text_width(Some(font), label)) / 2;
                canvas.text(font, label, (start, y + 24), x + w, color);
            }
        });
        Some((buffer, area.loc, 1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changes_that_can_lock_someone_out_ask() {
        assert!(risky("mode-HDMI-A-1"));
        assert!(risky("scale"));
        assert!(!risky("theme"));
    }
}
