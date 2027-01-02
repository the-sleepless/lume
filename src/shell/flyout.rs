use crate::core::clipboard::Copied;
use crate::i18n;
use crate::services::panels;
use crate::services::process::Detach;
use crate::shell::development;
use crate::shell::pointer::clickable;
use crate::shell::theme::Sprite;
use smithay::input::pointer::CursorIcon;
use std::{process::Command, sync::Arc, time::Instant};

use smithay::input::keyboard::Keysym;
use smithay::utils::{Logical, Point, Rectangle, Size};

use crate::{
    core::render,
    services::notify::{Icon, Notification},
    services::settings,
    services::status::Status,
    shell::icons::Symbol,
    shell::input::{Input, Style},
    shell::menu_options,
    shell::theme::{self, CAPTION, Canvas, dim, on_accent, soft, text},
    state::Lume,
};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Calendar,
    Power,
    Clipboard,
    Notifications,
    Launcher,
    /// Which of the system's icons the tray shows.
    Tray,
    /// What is connected to the server for assistants.
    Assistants,
    /// How the application menu looks and which sections it has.
    MenuOptions,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Close,
    /// Turns one of the system's tray icons on or off.
    TrayIcon(usize),
    /// A choice, a switch or a section of the application menu's window.
    MenuChoice(usize, usize),
    MenuNew,
    MenuSection(usize),
    Month(i32),
    /// Ends this connection of an assistant.
    Disconnect(u32),
    StopServer,
    StopInjection,
    Exit,
    System(&'static str),
    Lock,
    Copy(usize),
    EditCopy(usize),
    RemoveCopy(usize),
    Dismiss(u32),
    ClearClipboard,
    ClearNotifications,
    Edit(crate::shell::edit::Press),
    Launcher(crate::shell::launcher::Press),
}

pub type Area = (i32, i32, i32, i32);

pub const POWER: [(&str, &str, Action); 5] = [
    ("Lock", "lock", Action::Lock),
    ("Leave Lume", "leave", Action::Exit),
    ("Suspend", "moon", Action::System("suspend")),
    ("Restart", "restart", Action::System("reboot")),
    ("Shut down", "power", Action::System("poweroff")),
];

/// The one that ends everything is set apart and in the color of alarms.
pub fn last_resort(action: Action) -> bool {
    action == Action::System("poweroff")
}

const PADDING: i32 = 8;
const ROW: i32 = 34;
const SEPARATOR: i32 = 13;
/// Lists grow with their content up to this height.
const TALLEST: i32 = 460;
/// Pixels of scrolling that move a list by one entry: a step of a wheel.
const NOTCH: f64 = 40.0;

pub struct Flyout {
    pub kind: Kind,
    pub from: Option<u32>,
    hover: Option<Action>,
    confirm: Option<Action>,
    month: i32,
    opened: Instant,
    drawn: Option<String>,
    buffer: Option<Sprite>,
    hits: Vec<(Area, Action)>,
    /// How much of a list is used, once it was painted.
    tall: Option<i32>,
    /// The first entry of a list that is shown, and whether some follow the last.
    first: usize,
    more: bool,
    /// Scrolling not yet enough for one entry.
    wheel: f64,
    /// The clipboard entry being rewritten, as it was, and the new text.
    editing: Option<(Arc<str>, Input)>,
    revision: u64,
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

fn weekday(year: i32, month: u32, day: u32) -> u32 {
    let offsets = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let year = if month < 3 { year - 1 } else { year };
    let sum = year + year / 4 - year / 100 + year / 400 + offsets[month as usize - 1] + day as i32;
    sum.rem_euclid(7) as u32
}

fn month_length(year: i32, month: u32) -> u32 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 31,
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Plain,
    /// What it opens is open.
    Held,
    /// The one that does what the panel is for.
    Primary,
}

pub struct Painter<'a> {
    canvas: &'a mut Canvas,
    font: Option<&'a crate::shell::theme::Font>,
    icons: &'a mut crate::shell::icons::Icons,
    hits: Vec<(Area, Action)>,
    hover: Option<Action>,
    slides: &'a mut crate::shell::slides::Slides,
}

impl<'a> Painter<'a> {
    pub fn new(
        canvas: &'a mut Canvas,
        font: Option<&'a crate::shell::theme::Font>,
        icons: &'a mut crate::shell::icons::Icons,
        hover: Option<Action>,
        slides: &'a mut crate::shell::slides::Slides,
    ) -> Self {
        Self {
            slides,
            canvas,
            font,
            icons,
            hits: Vec::new(),
            hover,
        }
    }

    pub fn finish(self) -> Vec<(Area, Action)> {
        self.hits
    }

    pub fn row(&mut self, area: Area, symbol: &Symbol, label: &str, action: Action) {
        if self.hover == Some(action) {
            self.canvas.rounded(area, 8, soft());
        }
        let (x, middle) = (area.0 + 10, area.1 + area.3 / 2);
        let shown = match symbol {
            Symbol::Own(name) => {
                self.canvas.glyph(name, (x + 2, middle - 10), 20, dim());
                true
            }
            symbol => self
                .canvas
                .symbol(self.icons, symbol, (x, middle - 12), 24, text()),
        };
        if !shown {
            let disc = (x, middle - 12, 24, 24);
            self.canvas.rounded(disc, 7, theme::key());
            let initial: String = label.chars().take(1).collect();
            self.strong(&initial, disc, text());
        }
        self.text(label, x + 35, middle + 5, area.0 + area.2 - 8, text());
        self.hits.push((area, action));
    }

    pub fn text(&mut self, value: &str, x: i32, y: i32, right: i32, color: [u8; 4]) {
        if let Some(font) = self.font {
            self.canvas.text(font, value, (x, y), right, color);
        }
    }

    pub fn raw(&mut self, value: &str, x: i32, y: i32, right: i32, color: [u8; 4]) {
        if let Some(font) = self.font {
            self.canvas.raw(font, value, (x, y), right, color);
        }
    }

    pub fn title(&mut self, value: &str, x: i32, y: i32, right: i32) {
        if let Some(font) = self.font {
            self.canvas
                .text(&font.strong(), value, (x, y), right, text());
        }
    }

    pub fn caption(&mut self, value: &str, x: i32, y: i32, right: i32) {
        if let Some(font) = self.font {
            self.canvas
                .sized(font, CAPTION, value, (x, y), right, dim());
        }
    }

    pub fn centered(&mut self, value: &str, area: Area, color: [u8; 4]) {
        let width = theme::text_width(self.font, value);
        let x = area.0 + (area.2 - width).max(0) / 2;
        self.text(value, x, area.1 + area.3 / 2 + 5, area.0 + area.2, color);
    }

    /// `centered` in semibold.
    pub fn strong(&mut self, value: &str, area: Area, color: [u8; 4]) {
        if let Some(font) = self.font {
            let font = font.strong();
            let width = theme::text_width(Some(&font), value);
            let x = area.0 + (area.2 - width).max(0) / 2;
            let at = (x, area.1 + area.3 / 2 + 5);
            self.canvas.text(&font, value, at, area.0 + area.2, color);
        }
    }

    pub fn divider(&mut self, x: i32, y: i32, width: i32) {
        self.canvas.divider(x, y, width);
    }

    pub fn button(&mut self, area: Area, label: &str, action: Action, look: Look) {
        let hovered = self.hover == Some(action);
        if look == Look::Primary {
            self.canvas.primary(area, 9, hovered);
            self.strong(label, area, on_accent());
        } else {
            self.canvas.button(area, 9, hovered);
            self.centered(label, area, text());
        }
        if look == Look::Held {
            let (x, y, width, height) = area;
            self.canvas
                .lit((x + width / 2 - 9, y + height - 4, 18, 2), 1);
        }
        self.hits.push((area, action));
    }

    pub fn measure(&self, value: &str) -> i32 {
        theme::text_width(self.font, value)
    }

    /// Choices side by side in one track, the chosen one raised. Each gets the
    /// room of its label and an equal part of what is left.
    pub fn choice(&mut self, area: Area, options: &[(&str, Action, bool)]) {
        self.canvas.track(area);
        let (x, y, width, height) = area;
        let labels: Vec<i32> = options.iter().map(|o| self.measure(o.0)).collect();
        let count = options.len().max(1) as i32;
        let spare = (width - 6 - labels.iter().sum::<i32>()).max(0);
        let mut used = 0;
        let slots: Vec<Area> = (0..options.len())
            .map(|index| {
                let from = used + spare * index as i32 / count;
                used += labels[index];
                let to = used + spare * (index as i32 + 1) / count;
                (x + 3 + from, y + 3, to - from, height - 6)
            })
            .collect();
        if let Some(index) = options.iter().position(|option| option.2) {
            let (left, top, wide, tall) = slots[index];
            let name = format!("choice-{}-{y}", options[0].0);
            let left = self.slides.at(&format!("{name}-x"), left as f32) as i32;
            let wide = self.slides.at(&format!("{name}-w"), wide as f32) as i32;
            self.canvas.chosen((left, top, wide, tall));
        }
        for ((label, action, chosen), slot) in options.iter().zip(slots) {
            if *chosen {
                self.strong(label, slot, theme::on_chosen());
            } else {
                if self.hover == Some(*action) {
                    self.canvas.rounded(slot, 7, soft());
                }
                self.centered(label, slot, dim());
            }
            self.hits.push((slot, *action));
        }
    }

    /// A value between the buttons that lower and raise it.
    pub fn stepper(&mut self, area: Area, value: &str, less: Action, more: Action) {
        self.canvas.track(area);
        let (x, y, width, height) = area;
        let side = height - 6;
        self.tool((x + 3, y + 3, side, side), "minus", less);
        self.tool((x + width - side - 3, y + 3, side, side), "plus", more);
        self.centered(value, area, text());
    }

    /// A row that turns something on and off.
    pub fn toggle(&mut self, area: Area, label: &str, on: bool, action: Action) {
        let (x, y, width, height) = area;
        self.text(label, x, y + height / 2 + 5, x + width - 54, text());
        let at = (x + width - 42, y + (height - 24) / 2);
        let hovered = self.hover == Some(action);
        let shown = self
            .slides
            .at(&format!("row-{label}"), f32::from(u8::from(on)));
        self.canvas.toggle(at, shown, hovered);
        self.hits.push((area, action));
    }

    /// A toggle row led by the icon it turns on and off.
    pub fn icon_toggle(&mut self, area: Area, icon: &str, label: &str, on: bool, action: Action) {
        let (x, y, width, height) = area;
        if self.hover == Some(action) {
            self.canvas.rounded(area, 8, soft());
        }
        let color = if on { text() } else { dim() };
        self.canvas
            .glyph(icon, (x + 8, y + (height - 18) / 2), 18, color);
        self.text(label, x + 38, y + height / 2 + 5, x + width - 54, text());
        let shown = self
            .slides
            .at(&format!("row-{label}"), f32::from(u8::from(on)));
        let at = (x + width - 50, y + (height - 24) / 2);
        self.canvas.toggle(at, shown, self.hover == Some(action));
        self.hits.push((area, action));
    }

    /// A square button with one of Lume's icons.
    pub fn tool(&mut self, area: Area, icon: &str, action: Action) {
        let hovered = self.hover == Some(action);
        if hovered {
            self.canvas.rounded(area, 8, soft());
        }
        let at = (area.0 + (area.2 - 18) / 2, area.1 + (area.3 - 18) / 2);
        let color = if hovered { text() } else { dim() };
        self.canvas.glyph(icon, at, 18, color);
        self.hits.push((area, action));
    }

    pub fn header(&mut self, title: &str, icon: &str, width: i32) {
        self.canvas.glyph(icon, (18, 15), 18, dim());
        self.title(title, 46, 29, width - 50);
        self.tool((width - 42, 9, 30, 30), "close", Action::Close);
        self.divider(18, 48, width - 36);
    }

    /// The top of a list, with the action that empties it.
    fn head(&mut self, title: &str, width: i32, clear: Option<Action>) {
        self.title(title, 18, 31, width - 18);
        self.divider(18, 45, width - 36);
        if let Some(action) = clear {
            let wide = theme::text_width(self.font, "Clear");
            let area = (width - 28 - wide, 11, wide + 20, 30);
            let hovered = self.hover == Some(action);
            if hovered {
                self.canvas.rounded(area, 8, soft());
            }
            self.centered("Clear", area, if hovered { text() } else { dim() });
            self.hits.push((area, action));
        }
    }

    pub fn input(
        &mut self,
        area: Area,
        field: &Input,
        placeholder: &str,
        style: Style,
        action: Action,
    ) {
        field.paint(self.canvas, self.font, area, placeholder, style);
        self.hits.push((area, action));
    }

    pub fn preview(&mut self, icon: &str, at: (i32, i32)) {
        self.picture(icon, at, 32);
    }

    /// An icon of the theme, `side` pixels wide.
    pub fn picture(&mut self, icon: &str, at: (i32, i32), side: u32) {
        if let Some(pixmap) = self.icons.get(icon, side) {
            self.canvas.pixmap(pixmap, at);
        }
    }

    /// A program's icon or the picture it sent, `side` pixels wide.
    fn sent(&mut self, icon: &Icon, (x, y): (i32, i32), side: i32, alarming: bool) {
        match icon {
            Icon::Own(name) => {
                let color = if alarming { theme::alarm() } else { dim() };
                self.canvas.glyph(name, (x, y), side, color);
            }
            Icon::Named(name) => {
                if let Some(pixmap) = self.icons.get(name, side as u32) {
                    self.canvas.pixmap(pixmap, (x, y));
                }
            }
            Icon::Picture(picture) => {
                let long = picture.width.max(picture.height) as i32;
                let fit = |value: u32| (value as i32 * side / long).max(1);
                self.canvas.image(
                    &picture.pixels,
                    (picture.width, picture.height),
                    (x, y, fit(picture.width), fit(picture.height)),
                );
            }
        }
    }
}

/// Where the row of the system icon at `index` starts.
fn tray_top(index: usize) -> i32 {
    54 + index as i32 * (ROW + 4)
}

fn paint_tray(p: &mut Painter, width: i32) {
    p.header("System tray", "more", width);
    let names = [
        ("Network", "network"),
        ("Battery", "battery"),
        ("Clipboard history", "clipboard"),
        ("Notifications", "bell"),
        ("Volume", "volume"),
        ("Power", "power"),
        ("Microphone in use", "mic"),
    ];
    for (index, ((label, icon), (_, setting))) in
        names.into_iter().zip(panels::SYSTEM_ICONS).enumerate()
    {
        let area = (8, tray_top(index), width - 16, ROW);
        let on = setting.get() == 1;
        if index > 0 {
            p.divider(46, area.1 - 2, width - 58);
        }
        p.icon_toggle(area, icon, label, on, Action::TrayIcon(index));
    }
    p.caption(
        "Running apps always show.",
        16,
        tray_top(panels::SYSTEM_ICONS.len()) + 18,
        width - 12,
    );
}

fn size(kind: Kind) -> (i32, i32) {
    match kind {
        Kind::Launcher => crate::shell::launcher::SIZE,
        Kind::Calendar => (286, 302),
        Kind::Power => (216, power_top(POWER.len() - 1) + ROW + PADDING),
        Kind::Clipboard | Kind::Notifications => (360, TALLEST),
        Kind::Tray => (320, tray_top(panels::SYSTEM_ICONS.len()) + 36),
        Kind::Assistants => (development::POPUP, development::popup_height(4, true)),
        Kind::MenuOptions => menu_options::SIZE,
    }
}

/// Weeks start on Monday where these languages are spoken; the initials in the
/// translations are in the same order.
fn monday_first() -> bool {
    matches!(i18n::code(), "es" | "fr" | "de")
}

fn paint_calendar(p: &mut Painter, status: &Status, offset: i32, width: i32) {
    const CELL: i32 = 36;
    const TOP: i32 = 84;
    let (year, month, today) = status.today;
    if month == 0 {
        return;
    }
    let total = year * 12 + month as i32 - 1 + offset;
    let of = |total: i32| (total.div_euclid(12), total.rem_euclid(12) as u32 + 1);
    let (year, month) = of(total);
    p.tool((14, 12, 30, 30), "left", Action::Month(-1));
    p.tool((width - 44, 12, 30, 30), "right", Action::Month(1));
    let title = format!("{} {year}", i18n::tr(MONTHS[month as usize - 1]));
    p.strong(&title, (44, 12, width - 88, 30), text());
    let left = (width - CELL * 7) / 2;
    for (column, name) in i18n::tr("S M T W T F S").split(' ').enumerate() {
        p.centered(name, (left + column as i32 * CELL, 50, CELL, 28), dim());
    }
    let sunday = weekday(year, month, 1) as i32;
    let first = if monday_first() {
        (sunday + 6) % 7
    } else {
        sunday
    };
    let length = month_length(year, month) as i32;
    let (year_before, month_before) = of(total - 1);
    let before = month_length(year_before, month_before) as i32;
    for index in 0..42 {
        let day = index - first + 1;
        let area = (left + index % 7 * CELL, TOP + index / 7 * 34, CELL, 30);
        if offset == 0 && day == today as i32 {
            let disc = (area.0 + (CELL - 30) / 2, area.1, 30, 30);
            p.canvas.glow(disc, 15, 7, theme::halo());
            p.canvas.rounded(disc, 15, theme::fill());
            p.strong(&day.to_string(), area, on_accent());
        } else {
            let (day, color) = match day {
                day if day < 1 => (day + before, theme::faint()),
                day if day > length => (day - length, theme::faint()),
                day => (day, text()),
            };
            p.centered(&day.to_string(), area, color);
        }
    }
}

fn power_top(row: usize) -> i32 {
    let apart = if last_resort(POWER[row].2) {
        SEPARATOR
    } else {
        0
    };
    PADDING + row as i32 * ROW + apart
}

fn paint_power(p: &mut Painter, confirm: Option<Action>, width: i32) {
    for (row, (label, icon, action)) in POWER.into_iter().enumerate() {
        let area = (PADDING, power_top(row), width - PADDING * 2, ROW);
        let last = last_resort(action);
        // Between ending the work at this screen and ending it on the machine.
        if action == Action::System("suspend") {
            p.divider(19, area.1 - 1, width - 38);
        }
        if last {
            p.divider(19, area.1 - SEPARATOR / 2 - 1, width - 38);
        }
        let asking = confirm == Some(action);
        if asking {
            p.canvas.rounded(area, 8, theme::alarm());
        } else if p.hover == Some(action) {
            p.canvas.rounded(area, 8, soft());
        }
        let ink = theme::ink_on(theme::alarm());
        let (label, icon_color, color) = match (asking, last) {
            (true, _) => ("Click to confirm", ink, ink),
            (false, true) => (label, theme::alarm(), theme::alarm()),
            (false, false) => (label, dim(), text()),
        };
        p.canvas.glyph(icon, (19, area.1 + 8), 18, icon_color);
        p.text(label, 48, area.1 + 22, width - 10, color);
        p.hits.push((area, action));
    }
}

/// Paints the message of an empty list and returns where it ends.
fn paint_empty(p: &mut Painter, message: &str, width: i32) -> i32 {
    p.text(message, 18, 68, width - 18, dim());
    92
}

/// Height of an entry and the space after it.
const ENTRY: i32 = 36;
const STEP: i32 = 42;
/// The name of a section and the space around it.
const HEADING: i32 = 24;

/// An entry of the history, at `top`. `row` is its place there.
fn paint_copy(
    p: &mut Painter,
    entry: &Copied,
    row: usize,
    (top, width): (i32, i32),
    chosen: bool,
    editing: Option<&(Arc<str>, Input)>,
) {
    let area = (14, top, width - 28, ENTRY);
    if let Some((old, field)) = editing
        && entry.text() == Some(old)
    {
        let style = Style {
            focused: true,
            search: false,
            secret: false,
        };
        p.input(area, field, "", style, Action::EditCopy(row));
        return;
    }
    let action = Action::Copy(row);
    if chosen {
        p.canvas.selected(area, 9);
    } else {
        p.canvas.rounded(area, 9, theme::pane());
    }
    if p.hover == Some(action) {
        p.canvas.rounded(area, 9, soft());
    }
    // The buttons come first: a click goes to the first area under it.
    let mut right = width - 46;
    p.tool(
        (right, area.1 + 4, 28, 28),
        "close",
        Action::RemoveCopy(row),
    );
    match entry {
        Copied::Text(entry) => {
            // The field holds one line, so longer texts would lose the rest.
            if !entry.trim_end_matches('\n').contains('\n') {
                right -= 30;
                p.tool((right, area.1 + 4, 28, 28), "pencil", Action::EditCopy(row));
            }
            let start: String = entry.chars().take(200).collect();
            let line = start.split_whitespace().collect::<Vec<_>>().join(" ");
            p.raw(&line, area.0 + 12, area.1 + 23, right - 6, text());
        }
        Copied::Image(picture) => {
            let (width, height) = picture.preview_size;
            let factor = (56.0 / width.max(1) as f32).min(28.0 / height.max(1) as f32);
            let shown = (
                ((width as f32 * factor) as i32).max(1),
                ((height as f32 * factor) as i32).max(1),
            );
            let at = (
                area.0 + 8 + (56 - shown.0) / 2,
                area.1 + 4 + (28 - shown.1) / 2,
                shown.0,
                shown.1,
            );
            p.canvas.image(&picture.preview, picture.preview_size, at);
            let size = picture.size;
            let label = i18n::fill("Image {}×{}", &[&size.0.to_string(), &size.1.to_string()]);
            p.raw(&label, area.0 + 74, area.1 + 23, right - 6, text());
        }
        Copied::Files(files) => {
            let names: Vec<String> = files
                .iter()
                .take(8)
                .map(|path| {
                    path.file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
            let icon = match files.first() {
                Some(path) => crate::services::desktop::icon_for(path),
                None => "text-x-generic",
            };
            p.picture(icon, (area.0 + 8, area.1 + 6), 24);
            let label = match files.len() {
                1 => names.join(""),
                count => format!(
                    "{} · {}",
                    i18n::fill("{} files", &[&count.to_string()]),
                    names.join(", ")
                ),
            };
            p.raw(&label, area.0 + 40, area.1 + 23, right - 6, text());
        }
    }
    p.hits.push((area, action));
}

fn paint_heading(p: &mut Painter, name: &str, top: i32, width: i32) {
    p.caption(name, 18, top + 15, width - 18);
    let after = 18 + theme::width_at(p.font, CAPTION, i18n::tr(name)) + 10;
    p.divider(after, top + 11, width - 18 - after);
}

fn paint_clipboard(
    p: &mut Painter,
    history: &[Copied],
    selected: Option<usize>,
    editing: Option<&(Arc<str>, Input)>,
    first: usize,
    (width, height): (i32, i32),
) -> (i32, usize) {
    let listed = settings::HISTORY.get() != 0 && !history.is_empty();
    let clear = listed.then_some(Action::ClearClipboard);
    p.head("Clipboard history", width, clear);
    if settings::HISTORY.get() == 0 {
        return (paint_empty(p, "Turned off in settings.", width), 0);
    }
    if history.is_empty() {
        return (paint_empty(p, "Nothing copied yet.", width), 0);
    }
    let mut top = 50;
    if let Some(row) = selected
        && let Some(entry) = history.get(row)
    {
        paint_heading(p, "Selected", top, width);
        paint_copy(p, entry, row, (top + HEADING, width), true, editing);
        top += HEADING + STEP;
    }
    let rest: Vec<usize> = (0..history.len())
        .filter(|&row| Some(row) != selected)
        .collect();
    let mut end = top + 8;
    let mut shown = 0;
    if !rest.is_empty() {
        paint_heading(p, "Clipboard", top, width);
        top += HEADING;
    }
    for (line, &row) in rest.iter().skip(first).enumerate() {
        let at = top + line as i32 * STEP;
        if at + ENTRY > height - 14 {
            break;
        }
        paint_copy(p, &history[row], row, (at, width), false, editing);
        end = at + ENTRY + 14;
        shown += 1;
    }
    (end, shown)
}

/// How long ago something happened, in as few letters as possible.
pub fn ago(at: Instant) -> String {
    match at.elapsed().as_secs() / 60 {
        0 => i18n::tr("now").to_string(),
        minutes @ 1..60 => i18n::fill("{} min", &[&minutes.to_string()]),
        minutes @ 60..1440 => i18n::fill("{} h", &[&(minutes / 60).to_string()]),
        minutes => i18n::fill("{} d", &[&(minutes / 1440).to_string()]),
    }
}

fn paint_notifications(
    p: &mut Painter,
    list: &[Notification],
    unavailable: Option<String>,
    first: usize,
    (width, height): (i32, i32),
) -> (i32, usize) {
    let clear = (unavailable.is_none() && !list.is_empty()).then_some(Action::ClearNotifications);
    p.head("Notifications", width, clear);
    if let Some(error) = unavailable {
        let end = paint_empty(p, "Another program already receives notifications.", width);
        p.caption(&error, 18, end, width - 18);
        return (end + 18, 0);
    }
    if list.is_empty() {
        return (paint_empty(p, "No notifications.", width), 0);
    }
    let mut y = 50;
    let mut shown = 0;
    for item in list.iter().skip(first) {
        let left = 26 + if item.icon.is_some() { 42 } else { 0 };
        let right = width - 26;
        let body = item.body.trim();
        let mut lines = match p.font {
            Some(font) if !body.is_empty() => font.wrap(body, theme::BODY, right - left),
            _ => Vec::new(),
        };
        // The second line keeps the rest, so that drawing ends it with "…".
        if lines.len() > 2 {
            let rest = lines.split_off(1).join(" ");
            lines.push(rest);
        }
        let tall = (42 + lines.len() as i32 * 20).max(if item.icon.is_some() { 54 } else { 0 });
        if y + tall > height - 14 {
            break;
        }
        p.canvas
            .rounded((14, y, width - 28, tall), 10, theme::pane());
        let alarming = item.alarming();
        match &item.icon {
            Some(icon @ Icon::Own(_)) => {
                let badge = if alarming {
                    theme::alarm_soft()
                } else {
                    soft()
                };
                p.canvas.rounded((26, y + 12, 30, 30), 9, badge);
                p.sent(icon, (32, y + 18), 18, alarming);
            }
            Some(icon) => p.sent(icon, (26, y + 12), 30, alarming),
            None => {}
        }
        p.tool(
            (width - 46, y + 8, 28, 28),
            "close",
            Action::Dismiss(item.id),
        );
        let when = ago(item.at);
        let until = width - 52;
        let from = until - theme::width_at(p.font, CAPTION, &when);
        p.caption(&when, from, y + 26, until + 4);
        let title = if item.app.is_empty() || item.icon.is_some() {
            item.summary.clone()
        } else {
            format!("{}: {}", item.app, item.summary)
        };
        if let Some(font) = p.font {
            p.canvas
                .raw(&font.strong(), &title, (left, y + 26), from - 8, text());
        }
        for (index, line) in lines.iter().enumerate() {
            p.raw(line, left, y + 46 + index as i32 * 20, right, dim());
        }
        y += tall + 8;
        shown += 1;
    }
    (y + 6, shown)
}

/// The panel item a popup opens from.
fn anchor(kind: Kind) -> Option<&'static str> {
    Some(match kind {
        Kind::Calendar => "clock",
        Kind::Power => "power",
        Kind::Clipboard => "clipboard",
        Kind::Notifications => "notifications",
        Kind::Tray => "tray",
        Kind::Assistants => "assistant",
        // A window of its own, in the middle of the screen.
        Kind::MenuOptions => return None,
        Kind::Launcher => return None,
    })
}

impl Lume {
    pub fn toggle_flyout(&mut self, kind: Kind, from: Option<u32>) {
        self.close_edit();
        self.shell.menu.open = false;
        self.shell.context = None;
        let same = self.shell.flyout.as_ref().is_some_and(|p| p.kind == kind);
        self.shell.flyout = (!same).then(|| Flyout {
            kind,
            from,
            hover: None,
            confirm: None,
            month: 0,
            opened: Instant::now(),
            drawn: None,
            buffer: None,
            hits: Vec::new(),
            tall: None,
            first: 0,
            more: false,
            wheel: 0.0,
            editing: None,
            revision: 0,
        });
    }

    /// Moves a list that does not fit. Returns whether the pointer is over a popup.
    pub fn scroll_flyout(&mut self, position: Point<f64, Logical>, pixels: f64) -> bool {
        let over = self
            .flyout_area()
            .is_some_and(|area| area.to_f64().contains(position));
        if let Some(flyout) = self.shell.flyout.as_mut().filter(|_| over) {
            flyout.wheel += pixels;
            if flyout.wheel.abs() >= NOTCH {
                if flyout.wheel < 0.0 {
                    flyout.first = flyout.first.saturating_sub(1);
                } else if flyout.more {
                    flyout.first += 1;
                }
                flyout.wheel = 0.0;
                flyout.hover = None;
            }
        }
        over
    }

    pub fn close_flyout(&mut self) {
        self.shell.flyout = None;
    }

    /// A popup leaves with the icon it came from, as the clipboard's does when
    /// its last entry is removed.
    pub fn advance_flyout(&mut self) {
        let orphan = self.shell.flyout.as_ref().is_some_and(|flyout| {
            flyout.from.is_some()
                && anchor(flyout.kind)
                    .is_some_and(|item| self.anchor_of(item, flyout.from).is_none())
        });
        if orphan {
            self.close_flyout();
        }
    }

    pub fn flyout_editing(&self) -> bool {
        self.shell
            .flyout
            .as_ref()
            .is_some_and(|flyout| flyout.editing.is_some())
    }

    pub fn key_flyout(&mut self, key: Keysym) {
        let (ctrl, shift) = self.modifiers();
        let Some(flyout) = &mut self.shell.flyout else {
            return;
        };
        let Some((old, field)) = &mut flyout.editing else {
            if key == Keysym::Escape {
                self.close_flyout();
            }
            return;
        };
        flyout.revision += 1;
        match key {
            Keysym::Escape => flyout.editing = None,
            Keysym::Return | Keysym::KP_Enter => {
                let (old, value) = (old.clone(), field.take());
                flyout.editing = None;
                self.rewrite_copy(&old, value);
            }
            key => {
                let edit = field.key(key, ctrl, shift, false);
                self.after_edit(edit);
            }
        }
    }

    pub fn paste_flyout(&mut self, value: &str) {
        if let Some(flyout) = &mut self.shell.flyout
            && let Some((_, field)) = &mut flyout.editing
        {
            field.insert(value);
            flyout.revision += 1;
        }
    }

    pub fn flyout_area(&self) -> Option<Rectangle<i32, Logical>> {
        let flyout = self.shell.flyout.as_ref()?;
        if flyout.kind == Kind::Launcher && self.picking_icon() {
            return None;
        }
        let output = self.screen()?;
        let (width, mut height) = size(flyout.kind);
        height = flyout.tall.unwrap_or(height).min(output.size.h - 8);
        let size = Size::from((width, height));
        let middle =
            output.loc + Point::from(((output.size.w - width) / 2, (output.size.h - height) / 2));
        let Some(item) = anchor(flyout.kind) else {
            return Some(Rectangle::new(middle, size));
        };
        let location = match self.anchor_of(item, flyout.from) {
            Some((panel, center)) => self.beside(Some(panel), Some(center), size),
            None => middle,
        };
        Some(Rectangle::new(location, size))
    }

    fn flyout_action(&self, position: Point<f64, Logical>) -> Option<Action> {
        let area = self.flyout_area()?;
        let local = position.to_i32_floor::<i32>() - area.loc;
        self.shell
            .flyout
            .as_ref()?
            .hits
            .iter()
            .find(|((x, y, w, h), _)| {
                local.x >= *x && local.x < x + w && local.y >= *y && local.y < y + h
            })
            .map(|(_, action)| *action)
    }

    pub fn flyout_cursor(&self, position: Point<f64, Logical>) -> Option<CursorIcon> {
        if !self.flyout_area()?.to_f64().contains(position) {
            return None;
        }
        Some(match self.flyout_action(position) {
            Some(Action::Launcher(crate::shell::launcher::Press::Field(_))) => CursorIcon::Text,
            action => clickable(action.is_some()),
        })
    }

    pub fn hover_flyout(&mut self, position: Point<f64, Logical>) {
        let action = self.flyout_action(position);
        if let Some(flyout) = &mut self.shell.flyout {
            flyout.hover = action;
        }
    }

    fn field_offset(&self, position: Point<f64, Logical>) -> Option<(i32, i32)> {
        let area = self.flyout_area()?;
        let local = position.to_i32_floor::<i32>() - area.loc;
        let flyout = self.shell.flyout.as_ref()?;
        flyout
            .hits
            .iter()
            .map(|(area, _)| *area)
            .rfind(|(x, y, w, h)| {
                local.x >= *x && local.x < x + w && local.y >= *y && local.y < y + h
            })
            .map(|(x, _, w, _)| (local.x - x, w))
    }

    pub fn press_field(&mut self, position: Point<f64, Logical>) -> bool {
        let field = matches!(
            self.flyout_action(position),
            Some(Action::Launcher(crate::shell::launcher::Press::Field(_)))
        );
        if field {
            self.click_flyout(position);
        }
        field
    }

    pub fn click_flyout(&mut self, position: Point<f64, Logical>) {
        let Some(action) = self.flyout_action(position) else {
            return;
        };
        let Some(flyout) = &mut self.shell.flyout else {
            return;
        };
        let needs_confirm = matches!(action, Action::System(_) | Action::Exit);
        if needs_confirm && flyout.confirm != Some(action) {
            flyout.confirm = Some(action);
            return;
        }
        flyout.confirm = None;
        match action {
            Action::Close => {
                self.close_flyout();
                self.refit_maximized();
            }
            Action::Edit(_) => {}
            Action::Disconnect(client) => self.services.development.disconnect(client),
            Action::StopServer => {
                self.cut_assistants();
                self.close_flyout();
            }
            Action::StopInjection => self.services.development.stop_injection(),
            Action::MenuChoice(..) | Action::MenuNew | Action::MenuSection(_) => {
                self.configure_menu(action)
            }
            Action::TrayIcon(index) => {
                let (_, setting) = panels::SYSTEM_ICONS[index];
                setting.set(1 - setting.get());
                if let Err(error) = settings::save() {
                    eprintln!("tray: could not save: {error}");
                }
            }
            Action::Launcher(press) => {
                let field = self.field_offset(position);
                self.press_launcher(press);
                if let (crate::shell::launcher::Press::Field(_), Some((x, width))) = (press, field)
                {
                    self.click_launcher_field(x, width);
                }
            }
            Action::Month(step) => flyout.month += step,
            Action::Exit | Action::System(_) | Action::Lock => self.run_power(action),
            Action::Copy(index) => self.press_copy(index, position),
            Action::EditCopy(index) => {
                if let Some(entry) = self.clipboard.history.get(index).and_then(Copied::text)
                    && flyout.editing.as_ref().is_none_or(|(old, _)| old != entry)
                {
                    let field = Input::new(entry.trim_end_matches('\n'));
                    flyout.editing = Some((entry.clone(), field));
                    flyout.revision += 1;
                }
            }
            Action::RemoveCopy(index) => {
                flyout.editing = None;
                flyout.revision += 1;
                self.remove_copy(index);
            }
            Action::Dismiss(id) => {
                self.services.notifications.dismiss(id);
                flyout.revision += 1;
            }
            Action::ClearClipboard => {
                self.close_flyout();
                self.clear_history();
            }
            Action::ClearNotifications => {
                self.services.notifications.clear();
                self.close_flyout();
            }
        }
    }

    pub fn run_power(&mut self, action: Action) {
        match action {
            Action::Exit => self.loop_signal.stop(),
            Action::Lock => self.lock(),
            Action::System(verb) => {
                if verb == "suspend" && settings::LOCK_SLEEP.get() == 1 {
                    self.lock();
                }
                if let Err(error) = Command::new("systemctl").arg(verb).detach() {
                    eprintln!("failed to run {verb}: {error}");
                }
            }
            _ => {}
        }
    }

    pub fn flyout_layer(&mut self) -> Option<(Sprite, Point<i32, Logical>, f32)> {
        let room = self.screen()?.size.h - 8;
        let status = self.services.monitor.read();
        let connected = self.connected();
        let injecting = self.injection_on();
        let stamp = self.assistants_stamp();
        let flyout = self.shell.flyout.as_mut()?;
        let alpha = render::ease(flyout.opened.elapsed().as_secs_f32() / 0.18);
        let list = match flyout.kind {
            Kind::Notifications => self.services.notifications.list(),
            _ => Vec::new(),
        };
        let live = match flyout.kind {
            Kind::Clipboard => {
                let history = &self.clipboard.history;
                let first = history.first().map_or(0, Copied::id);
                let selected = self.clipboard.selected().map_or(0, |at| at as u64 + 1);
                (first + history.len() as u64).wrapping_mul(31) + selected
            }
            Kind::Notifications => {
                let minutes = list.iter().map(|item| item.at.elapsed().as_secs() / 60);
                self.services.notifications.revision() + minutes.sum::<u64>()
            }
            Kind::Assistants => stamp * 2 + u64::from(injecting),
            Kind::Calendar => status.today.2 as u64,
            Kind::Tray => panels::SYSTEM_ICONS
                .iter()
                .fold(0, |bits, (_, setting)| bits * 2 + setting.get() as u64),
            _ => 0,
        };
        let live_menu = (flyout.kind == Kind::MenuOptions).then(menu_options::stamp);
        let hover = flyout
            .hits
            .iter()
            .position(|(_, a)| Some(*a) == flyout.hover);
        let confirm = flyout
            .hits
            .iter()
            .position(|(_, a)| Some(*a) == flyout.confirm);
        let key = format!(
            "{live}{live_menu:?}-{hover:?}-{confirm:?}-{}-{}-{}-{}-{}-{:?}-{}",
            flyout.revision,
            self.shell
                .editor
                .as_ref()
                .map_or(0, |editor| editor.revision),
            flyout.month,
            settings::light(),
            theme::density(),
            theme::accent(),
            self.shell.art.slides.stamp,
        );
        let count = match flyout.kind {
            Kind::Clipboard => {
                self.clipboard.history.len() - usize::from(self.clipboard.selected().is_some())
            }
            _ => list.len(),
        };
        // Entries may have been removed since.
        flyout.first = flyout.first.min(count.saturating_sub(1));
        let before = flyout.tall;
        // Entries that left can leave room at the end: one more is tried there.
        let mut trying = false;
        let mut settled = false;
        while flyout.drawn != Some(format!("{key}-{}", flyout.first)) {
            let (width, height) = size(flyout.kind);
            let height = height.min(room);
            let mut canvas = Canvas::new(width, height);
            let mut painter = Painter {
                slides: &mut self.shell.art.slides,
                canvas: &mut canvas,
                font: self.shell.art.font.as_ref(),
                icons: &mut self.shell.art.icons,
                hits: Vec::new(),
                hover: flyout.hover,
            };
            let p = &mut painter;
            let first = flyout.first;
            let mut shown = 0;
            let tall = match flyout.kind {
                Kind::Launcher => {
                    if let Some(editor) = &self.shell.editor {
                        crate::shell::launcher::paint(p, editor, width, height);
                    }
                    None
                }
                Kind::Calendar => {
                    paint_calendar(p, &status, flyout.month, width);
                    None
                }
                Kind::Power => {
                    paint_power(p, flyout.confirm, width);
                    None
                }
                Kind::Assistants => {
                    development::paint_popup(p, &connected, injecting, width);
                    Some(development::popup_height(connected.len(), injecting))
                }
                Kind::Tray => {
                    paint_tray(p, width);
                    None
                }
                Kind::MenuOptions => {
                    menu_options::paint(p, width);
                    None
                }
                Kind::Clipboard => {
                    let (end, drawn) = paint_clipboard(
                        p,
                        &self.clipboard.history,
                        self.clipboard.selected(),
                        flyout.editing.as_ref(),
                        first,
                        (width, height),
                    );
                    shown = drawn;
                    Some(end)
                }
                Kind::Notifications => {
                    let unavailable = self.services.notifications.unavailable();
                    let (end, drawn) =
                        paint_notifications(p, &list, unavailable, first, (width, height));
                    shown = drawn;
                    Some(end)
                }
            };
            // While scrolled it keeps its height, which would jump with each step.
            flyout.tall = tall.map(|tall| match before {
                Some(before) if first > 0 => tall.max(before),
                _ => tall,
            });
            flyout.more = shown > 0 && first + shown < count;
            if flyout.more || first > 0 {
                let track = flyout.tall.unwrap_or(height) - 64;
                let thumb = (track * shown as i32 / count.max(1) as i32).max(32);
                let hidden = count.saturating_sub(shown).max(1) as i32;
                let at = 50 + (track - thumb) * first as i32 / hidden;
                p.canvas
                    .rounded((width - 8, at, 4, thumb), 2, theme::faint());
            }
            flyout.hits = painter.hits;
            flyout.buffer = Some(canvas.into_buffer());
            flyout.drawn = Some(format!("{key}-{first}"));
            if trying && flyout.more {
                // It did not fit.
                flyout.first += 1;
                flyout.drawn = None;
                trying = false;
                settled = true;
            } else if !settled && !flyout.more && first > 0 {
                flyout.first -= 1;
                trying = true;
            }
        }
        let buffer = flyout.buffer.clone()?;
        let area = self.flyout_area()?;
        let offset = Point::from((0, ((1.0 - alpha) * 12.0).round() as i32));
        Some((buffer, area.loc + offset, alpha))
    }
}
