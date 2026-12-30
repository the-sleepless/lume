use crate::core::development::Question;
use crate::i18n;
use crate::services::apps;
use crate::shell::pointer::clickable;
use smithay::input::pointer::CursorIcon;
use std::time::{Duration, Instant};

use crate::shell::{overview::Piece, theme::Sprite};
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
const ASSISTANT_SECONDS: u64 = 60;
/// A click already on its way when a question of an assistant appears is not an
/// answer to it.
const UNREAD: Duration = Duration::from_millis(700);
const EXACT_LINE: i32 = 20;
const SIZE: (i32, i32) = (440, 196);
const MONITOR: u32 = 1;
const WINDOW: u32 = 2;
const ROWS_TOP: i32 = 132;
/// Room for the picture of what would be shared, and what is around it in its tile.
const PICTURES: [(i32, i32); 3] = [(152, 95), (112, 70), (80, 50)];
const INSET: i32 = 8;
const LABEL: i32 = 32;
/// Left free around the dialog.
const MARGIN: i32 = 20;
const GAP: i32 = 8;
/// Under the tiles, for the buttons.
const FOOT: i32 = 66;
const ICON: i32 = 18;
const WINDOWS: usize = 20;
const MONITORS: usize = 4;
const KEEP: (i32, i32, i32, i32) = (228, 138, 188, 38);
const REVERT: (i32, i32, i32, i32) = (24, 138, 188, 38);

/// Over the other two, when a program can be remembered.
const ALWAYS: (i32, i32, i32, i32) = (24, 92, 392, 38);
/// The room that it takes.
const ALWAYS_ROOM: i32 = 46;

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
    /// What an assistant asks for.
    Assistant(Question),
}

/// The tiles of what can be shared, in a dialog `width` wide.
struct Tiles {
    count: usize,
    columns: usize,
    picture: (i32, i32),
    width: i32,
}

impl Tiles {
    /// With the largest pictures that fit the screen, and up to four columns unless more are needed.
    fn new(count: usize, screen: (i32, i32)) -> Self {
        let mut tiles = Self {
            count,
            columns: 1,
            picture: PICTURES[0],
            width: SIZE.0,
        };
        for picture in PICTURES {
            tiles.picture = picture;
            let (columns, rows) = tiles.room(screen);
            let wanted = match count {
                0..=4 => count.max(1),
                5 | 6 => 3,
                _ => 4,
            };
            tiles.columns = wanted.max(count.div_ceil(rows)).min(columns);
            if columns * rows >= count {
                break;
            }
        }
        tiles.width = (tiles.across() + 48).max(SIZE.0);
        tiles
    }

    /// The columns and rows that fit the screen.
    fn room(&self, (width, height): (i32, i32)) -> (usize, usize) {
        let (wide, high) = self.tile();
        let columns = (width - 2 * MARGIN - 48 + GAP) / (wide + GAP);
        let rows = (height - 2 * MARGIN - ROWS_TOP - FOOT) / (high + GAP);
        (columns.max(1) as usize, rows.max(1) as usize)
    }

    /// How many choices fit the screen.
    fn most(screen: (i32, i32)) -> usize {
        let (columns, rows) = Self::new(usize::MAX, screen).room(screen);
        columns * rows
    }

    fn tile(&self) -> (i32, i32) {
        let (width, height) = self.picture;
        (width + INSET * 2, height + INSET + LABEL)
    }

    fn across(&self) -> i32 {
        self.columns as i32 * (self.tile().0 + GAP) - GAP
    }

    fn height(&self) -> i32 {
        self.count.div_ceil(self.columns) as i32 * (self.tile().1 + GAP)
    }

    fn at(&self, index: usize) -> (i32, i32, i32, i32) {
        let left = (self.width - self.across()) / 2;
        let (width, height) = self.tile();
        (
            left + (index % self.columns) as i32 * (width + GAP),
            ROWS_TOP + (index / self.columns) as i32 * (height + GAP),
            width,
            height,
        )
    }

    /// The tile at a place of the dialog.
    fn hit(&self, local: Point<i32, Logical>) -> Option<usize> {
        (0..self.count).find(|&index| {
            let (x, y, w, h) = self.at(index);
            Rectangle::<i32, Logical>::new((x, y).into(), (w, h).into()).contains(local)
        })
    }
}

/// Where something of this size goes in the picture of a tile, and how much of its size it keeps.
fn framed(size: Size<i32, Logical>, picture: (i32, i32)) -> (Rectangle<i32, Logical>, f64) {
    let factor = (picture.0 as f64 / size.w.max(1) as f64)
        .min(picture.1 as f64 / size.h.max(1) as f64)
        .min(1.0);
    let shown = size.to_f64().upscale(factor).to_i32_round::<i32>();
    let corner = (
        INSET + (picture.0 - shown.w) / 2,
        INSET + (picture.1 - shown.h) / 2,
    );
    (Rectangle::new(corner.into(), shown), factor)
}

impl Confirm {
    /// The program that the question can remember.
    fn program(&self) -> Option<String> {
        match &self.change {
            Change::Assistant(question) => question.remember.clone(),
            _ => None,
        }
    }

    fn left(&self) -> u64 {
        let seconds = match self.change {
            Change::Share { .. } => SHARE_SECONDS,
            Change::Assistant(_) => ASSISTANT_SECONDS,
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
            let room = Tiles::most((screen.size.w, screen.size.h)).saturating_sub(choices.len());
            for window in self.switchable().into_iter().take(WINDOWS.min(room)) {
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
                change: Change::Share { .. } | Change::Assistant(_),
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
            Some(Change::Assistant(_)) => self.answer_assistant(true),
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
        let undo = match self.shell.confirm.take().map(|confirm| confirm.change) {
            Some(Change::Settings(undo)) => undo,
            Some(Change::Assistant(_)) => return self.answer_assistant(false),
            _ => return,
        };
        for (key, value) in &undo {
            settings::write(key, value);
        }
        let keys: Vec<String> = undo.into_iter().map(|(key, _)| key).collect();
        self.apply_keys(&keys);
        self.persist();
    }

    /// Returns whether it could be asked: one question at a time.
    pub fn ask_about_assistant(&mut self, question: Question) -> bool {
        if self.shell.confirm.is_some() {
            return false;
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
            change: Change::Assistant(question),
        });
        true
    }

    /// The assistant left before the answer.
    pub fn withdraw_question(&mut self) {
        if matches!(
            self.shell.confirm,
            Some(Confirm {
                change: Change::Assistant(_),
                ..
            })
        ) {
            self.shell.confirm = None;
        }
    }

    fn exact_lines(&self, question: &Question) -> Vec<String> {
        let font = self.shell.art.font.as_ref();
        font.filter(|_| !question.exact.is_empty())
            .map(|font| font.wrap(&question.exact, BODY, SIZE.0 - 76))
            .unwrap_or_default()
    }

    pub fn advance_confirm(&mut self) {
        if self.shell.confirm.is_none() {
            self.assistant_may_ask();
        }
        if self
            .shell
            .confirm
            .as_ref()
            .is_some_and(|confirm| confirm.left() == 0)
        {
            self.revert_changes();
        }
    }

    fn confirm_screen(&self) -> (i32, i32) {
        self.output_at(self.shell.confirm_at)
            .map_or((1024, 768), |screen| (screen.size.w, screen.size.h))
    }

    fn share_tiles(&self, count: usize) -> Tiles {
        Tiles::new(count, self.confirm_screen())
    }

    fn confirm_size(&self) -> (i32, i32) {
        match &self.shell.confirm {
            Some(Confirm {
                change: Change::Share { choices, .. },
                ..
            }) => {
                let tiles = self.share_tiles(choices.len());
                (tiles.width, ROWS_TOP + tiles.height() + FOOT)
            }
            Some(Confirm {
                change: Change::Welcome,
                ..
            }) => welcome::SIZE,
            Some(Confirm {
                change: Change::Assistant(question),
                ..
            }) => {
                let lines = self.exact_lines(question).len() as i32;
                let exact = if lines > 0 {
                    lines * EXACT_LINE + 24
                } else {
                    0
                };
                let always = if question.remember.is_some() {
                    ALWAYS_ROOM
                } else {
                    0
                };
                (SIZE.0, SIZE.1 + exact + always)
            }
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
        let across = area.size.w - SIZE.0;
        let button = |(x, y, w, h): (i32, i32, i32, i32)| inside((x + across, y + down, w, h));
        let row = match &confirm.change {
            Change::Share { choices, .. } => self.share_tiles(choices.len()).hit(local).is_some(),
            _ => false,
        };
        if matches!(confirm.change, Change::Welcome) {
            return clickable(inside(welcome::CLOSE) || inside(welcome::BUTTON));
        }
        let unpicked = matches!(confirm.change, Change::Share { picked: None, .. });
        let always = confirm.program().is_some();
        clickable(row || button(REVERT) || button(KEEP) && !unpicked || always && button(ALWAYS))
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
        let across = area.size.w - SIZE.0;
        let button = |(x, y, w, h): (i32, i32, i32, i32)| (x + across, y + down, w, h);
        let screen = self.confirm_screen();
        if let Some(Confirm {
            change: Change::Share {
                choices, picked, ..
            },
            ..
        }) = &mut self.shell.confirm
            && let Some(index) = Tiles::new(choices.len(), screen).hit(local)
        {
            *picked = Some(index);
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
        let unread = self.shell.confirm.as_ref().is_some_and(|confirm| {
            matches!(confirm.change, Change::Assistant(_)) && confirm.since.elapsed() < UNREAD
        });
        if unread {
            return;
        }
        let program = self.shell.confirm.as_ref().and_then(Confirm::program);
        if let Some(program) = program.filter(|_| inside(button(ALWAYS))) {
            self.services.development.remember(program, true);
            self.keep_changes();
        } else if inside(button(KEEP)) {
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
                let named = |(name, source): &(String, Source)| {
                    let app = source.window.as_ref().map(|window| title_and_app(window).1);
                    let icon = app.map(|app| self.shell.menu.icon_for(&app));
                    (name.clone(), icon.unwrap_or_default())
                };
                let entries: Vec<_> = choices.iter().map(named).collect();
                Some((app.to_string(), entries, *picked))
            }
            _ => None,
        };
        let asking = match &confirm.change {
            Change::Assistant(question) => Some((question.clone(), self.exact_lines(question))),
            _ => None,
        };
        let area = self.confirm_area()?;
        let key = format!("confirm-{left}-{leaving}-{sharing:?}-{asking:?}");
        let size = (area.size.w, area.size.h);
        let tiles = self.share_tiles(sharing.as_ref().map_or(0, |(_, entries, _)| entries.len()));
        let down = size.1 - SIZE.1;
        let across = size.0 - SIZE.0;
        let buffer = self.shell.art.cached(key, size, |canvas, font, icons| {
            let Some(font) = font else {
                return;
            };
            let second = i18n::tr(if left == 1 { "second" } else { "seconds" });
            let left = left.to_string();
            let (title, message, hint, no, yes) = if let Some((question, _)) = &asking {
                (
                    question.title,
                    question.message.clone(),
                    "Without an answer it is refused. Esc refuses.",
                    "Refuse",
                    question.yes,
                )
            } else if let Some((app, ..)) = &sharing {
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
            let right = size.0 - 24;
            canvas.sized(&strong, 20.0, title, (24, 42), right, text());
            // Translations are often longer than one line.
            let mut baseline = 70;
            for line in font.wrap(&message, BODY, right - 24).iter().take(2) {
                canvas.text(font, line, (24, baseline), right, text());
                baseline += 20;
            }
            canvas.sized(font, CAPTION, hint, (24, baseline + 2), right, dim());
            if let Some((_, lines)) = &asking
                && !lines.is_empty()
            {
                let height = lines.len() as i32 * EXACT_LINE + 16;
                canvas.rounded((24, ROWS_TOP, SIZE.0 - 48, height), 8, theme::key());
                for (row, line) in lines.iter().enumerate() {
                    let y = ROWS_TOP + 22 + row as i32 * EXACT_LINE;
                    canvas.raw(font, line, (36, y), SIZE.0 - 36, text());
                }
            }
            let mut ready = true;
            if let Some((_, entries, picked)) = &sharing {
                ready = picked.is_some();
                for (index, (name, icon)) in entries.iter().enumerate() {
                    let (x, y, w, h) = tiles.at(index);
                    let chosen = *picked == Some(index);
                    if chosen {
                        canvas.rounded((x, y, w, h), 11, theme::soft());
                        canvas.lit((x + w / 2 - 11, y + h - 5, 22, 3), 1);
                    }
                    let plate = (x + INSET, y + INSET, tiles.picture.0, tiles.picture.1);
                    canvas.rounded(plate, 6, theme::key());
                    let (mut start, top) = (x + INSET, y + INSET + tiles.picture.1);
                    if let Some(pixmap) = icons.get(icon, ICON as u32) {
                        canvas.pixmap(pixmap, (start, top + 6));
                        start += ICON + 7;
                    }
                    let (font, color) = if chosen {
                        (&strong, text())
                    } else {
                        (font, dim())
                    };
                    canvas.raw(font, name, (start, top + 20), x + w - INSET, color);
                }
            }
            let keep = (KEEP.0 + across, KEEP.1 + down, KEEP.2, KEEP.3);
            let revert = (REVERT.0 + across, REVERT.1 + down, REVERT.2, REVERT.3);
            if asking
                .as_ref()
                .is_some_and(|(question, _)| question.remember.is_some())
            {
                let (x, y, w, h) = (ALWAYS.0, ALWAYS.1 + down, ALWAYS.2, ALWAYS.3);
                canvas.button((x, y, w, h), 9, false);
                let label = "Always connect this program";
                let start = x + (w - theme::text_width(Some(font), label)) / 2;
                canvas.text(font, label, (start, y + 24), x + w, text());
            }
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

    /// What each choice would show, drawn over the dialog as it is now.
    pub fn share_pictures(&mut self) -> Vec<Piece> {
        let Some(Confirm {
            change: Change::Share { choices, .. },
            ..
        }) = &self.shell.confirm
        else {
            return Vec::new();
        };
        let sources: Vec<_> = choices
            .iter()
            .map(|(_, source)| {
                let monitor = Rectangle::new(source.at.into(), source.logical.into());
                (source.window.clone(), monitor, source.region.is_some())
            })
            .collect();
        let Some(area) = self.confirm_area() else {
            return Vec::new();
        };
        let tiles = self.share_tiles(sources.len());
        let mut pieces = Vec::new();
        for (index, (window, monitor, part)) in sources.into_iter().enumerate() {
            let (x, y, ..) = tiles.at(index);
            let corner = area.loc + Point::from((x, y));
            if let Some(window) = window {
                let (place, factor) = framed(window.geometry().size, tiles.picture);
                pieces.push(Piece::Window(window, corner + place.loc, (factor, 5), 1.0));
                continue;
            }
            let (place, factor) = framed(monitor.size, tiles.picture);
            let at = corner + place.loc;
            let size = (place.size.w, place.size.h);
            if part {
                let veil = self.part_art(size);
                pieces.push(Piece::Layer((veil, at, 1.0)));
            }
            for (window, location) in self.windows_on(self.windows.current).into_iter().rev() {
                // As in the overview, what starts on another monitor is left out.
                if !monitor.contains(location) {
                    continue;
                }
                let inside = (location - monitor.loc).to_f64().upscale(factor);
                pieces.push(Piece::Window(
                    window,
                    at + inside.to_i32_round(),
                    (factor, 2),
                    1.0,
                ));
            }
            let wall = self.card_art(size);
            pieces.push(Piece::Layer((wall, at, 1.0)));
        }
        pieces
    }

    /// All but a part of the screen in the shade.
    fn part_art(&mut self, (w, h): (i32, i32)) -> Sprite {
        let key = format!("share-part-{w}-{h}-{:?}", theme::accent());
        self.shell.art.cached(key, (w, h), |canvas, _, _| {
            let (x, y, wide, high) = (w / 4, h / 4, w / 2, h / 2);
            for shade in [
                (0, 0, w, y),
                (0, y, x, high),
                (x + wide, y, w - x - wide, high),
                (0, y + high, w, h - y - high),
            ] {
                canvas.rounded(shade, 0, [10, 11, 13, 150]);
            }
            canvas.ring((x, y, wide, high), 2, 2, theme::accent());
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_fit_the_screen_and_are_found() {
        // The smallest is a 1366x768 one at 150%.
        for (screen, least) in [((1366, 768), 25), ((911, 512), 14), ((1920, 1080), 25)] {
            assert!(Tiles::most(screen) >= least, "{screen:?}");
            for count in 1..=least {
                let tiles = Tiles::new(count, screen);
                let height = ROWS_TOP + tiles.height() + FOOT;
                assert!(
                    tiles.width <= screen.0 && height <= screen.1,
                    "{count} on {screen:?}"
                );
                for index in 0..count {
                    let (x, y, w, h) = tiles.at(index);
                    assert!(x >= 24 && x + w <= tiles.width - 24, "{count}");
                    let middle = Point::from((x + w / 2, y + h / 2));
                    assert_eq!(tiles.hit(middle), Some(index));
                }
                assert_eq!(tiles.hit((2, 2).into()), None);
            }
        }
        assert_eq!(Tiles::new(5, (1366, 768)).picture, PICTURES[0]);
    }

    #[test]
    fn a_picture_keeps_its_shape_inside_its_tile() {
        let picture = PICTURES[0];
        let (place, factor) = framed((1366, 768).into(), picture);
        assert_eq!(place.size.w, picture.0);
        assert!(place.size.h < picture.1 && factor < 0.12);
        // What is small is not made larger.
        assert_eq!(framed((40, 30).into(), picture).1, 1.0);
    }

    #[test]
    fn only_changes_that_can_lock_someone_out_ask() {
        assert!(risky("mode-HDMI-A-1"));
        assert!(risky("scale"));
        assert!(!risky("theme"));
    }
}
