use crate::i18n;
use crate::services::process::Detach;
use crate::shell::pointer::clickable;
use crate::shell::theme::Font;
use crate::shell::theme::Sprite;
use smithay::input::pointer::CursorIcon;
use std::sync::Arc;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    time::Instant,
};

use smithay::{
    input::keyboard::Keysym,
    utils::{Logical, Point, Rectangle, Size},
};

use crate::{
    core::render,
    services::apps::{self, App, CATEGORIES, SCREENSHOT_APP, SETTINGS_APP},
    services::launching,
    shell::flyout::{Action, POWER, last_resort},
    shell::input::{Edit, Input, Style},
    shell::menu_options,
    shell::theme::{self, Art, Canvas, dim, key, soft, text},
    state::Lume,
};

const SIDE: i32 = 168;
const PADDING: i32 = 12;
const LIST: i32 = PADDING * 2 + SIDE;
const SEARCH: i32 = 38;
const ROW: i32 = 36;
/// Rows of the categories, and of the list in the smallest menu.
const ROWS: usize = 8;
const CELL: i32 = 72;
const TOP: i32 = PADDING + SEARCH + 10;
const BUTTON: i32 = 32;
/// The scroll bar and the space before it.
const BAR: i32 = 10;
const FACE: i32 = 28;

/// The size and view chosen in the settings.
#[derive(Clone, Copy)]
struct Shape {
    width: i32,
    /// Height of the applications, in rows of the list.
    lines: usize,
    grid: bool,
}

impl Shape {
    fn current() -> Self {
        let (width, lines) =
            [(460, 8), (540, 10), (660, 13)][crate::services::settings::MENU_SIZE.get().min(2)];
        Self {
            width,
            lines,
            grid: crate::services::settings::MENU_VIEW.get() == 1,
        }
    }

    fn area(self) -> i32 {
        ROW * self.lines as i32
    }

    fn room(self) -> i32 {
        self.width - LIST - PADDING - BAR
    }

    fn columns(self) -> usize {
        if self.grid {
            (self.room() / 84).max(1) as usize
        } else {
            1
        }
    }

    fn rows(self) -> usize {
        if self.grid {
            (self.area() / CELL) as usize
        } else {
            self.lines
        }
    }

    fn cell(self) -> (i32, i32) {
        if self.grid {
            (self.room() / self.columns() as i32, CELL)
        } else {
            (self.room(), ROW)
        }
    }

    /// Where the application shown in this slot goes.
    fn slot(self, slot: usize) -> (i32, i32) {
        let (width, height) = self.cell();
        let columns = self.columns();
        (
            LIST + (slot % columns) as i32 * width,
            TOP + (slot / columns) as i32 * height,
        )
    }

    /// The first application shown once the list has `count` of them.
    fn last_first(self, count: usize) -> usize {
        count.div_ceil(self.columns()).saturating_sub(self.rows()) * self.columns()
    }

    fn base(self) -> i32 {
        TOP + self.area() + 10
    }

    fn footer(self) -> i32 {
        self.base() + 11
    }

    fn height(self) -> i32 {
        self.footer() + BUTTON + PADDING
    }

    fn power_x(self, index: usize) -> i32 {
        self.width - PADDING + 6 - (POWER.len() - index) as i32 * (BUTTON + 6)
    }

    fn power_at(self, x: i32, y: i32) -> Option<usize> {
        if !(self.footer()..self.footer() + BUTTON).contains(&y) {
            return None;
        }
        (0..POWER.len()).find(|&i| x >= self.power_x(i) && x < self.power_x(i) + BUTTON)
    }

    fn group_at(self, x: i32, y: i32) -> Option<usize> {
        let inside = (PADDING..LIST).contains(&x) && (TOP..TOP + self.area()).contains(&y);
        inside.then_some(((y - TOP) / ROW) as usize)
    }

    /// The slot of the applications under the pointer.
    fn slot_at(self, x: i32, y: i32) -> Option<usize> {
        let (width, height) = self.cell();
        let (x, y) = (x - LIST, y - TOP);
        if x < 0 || y < 0 || x >= width * self.columns() as i32 {
            return None;
        }
        let (column, row) = ((x / width) as usize, (y / height) as usize);
        (row < self.rows()).then(|| row * self.columns() + column)
    }
}

pub enum Choice {
    Launch(usize),
    Power(Action),
    Options(usize),
}

#[derive(Clone, Copy, PartialEq)]
enum Group {
    Favorites,
    All,
    Category(usize),
}

impl Group {
    fn icon(self) -> &'static str {
        const ICONS: [&str; 8] = [
            "game", "globe", "media", "image", "document", "code", "sliders", "tool",
        ];
        match self {
            Group::Favorites => "star",
            Group::All => "apps",
            Group::Category(index) => ICONS[index],
        }
    }

    fn name(self) -> &'static str {
        match self {
            Group::Favorites => "Favorites",
            Group::All => "All",
            Group::Category(index) => CATEGORIES[index].0,
        }
    }
}

pub struct Menu {
    apps: Arc<Vec<App>>,
    /// Panels ask for the same few windows many times a frame.
    found: RefCell<HashMap<String, Option<usize>>>,
    favorites: HashSet<String>,
    seen: HashSet<String>,
    query: Input,
    groups: Vec<Group>,
    group: Group,
    hovered_group: Option<usize>,
    hovered_power: Option<usize>,
    confirm: Option<usize>,
    matches: Vec<usize>,
    selected: usize,
    first: usize,
    wheel: f64,
    dirty: bool,
    opened: Instant,
    highlight: (f32, f32),
    pill: Sprite,
    pub open: bool,
    buffer: Option<Sprite>,
}

impl Menu {
    pub fn new() -> Self {
        let installed = apps::list();
        let seen = apps::load_seen().unwrap_or_else(|| {
            let all = installed.iter().map(|app| app.id.clone()).collect();
            if let Err(error) = apps::save_seen(&all) {
                eprintln!("failed to save the known applications: {error}");
            }
            all
        });
        Self {
            apps: installed,
            seen,
            found: Default::default(),
            favorites: apps::load_favorites(),
            query: Input::default(),
            groups: Vec::new(),
            group: Group::All,
            hovered_group: None,
            hovered_power: None,
            confirm: None,
            matches: Vec::new(),
            selected: 0,
            first: 0,
            wheel: 0.0,
            dirty: false,
            opened: Instant::now(),
            highlight: (LIST as f32, TOP as f32),
            pill: pill(Shape::current()),
            open: false,
            buffer: None,
        }
    }

    pub fn reload(&mut self) {
        self.set_apps(apps::reload());
        self.matches.clear();
        self.open = false;
    }

    fn set_apps(&mut self, apps: Arc<Vec<App>>) {
        self.apps = apps;
        self.found.get_mut().clear();
    }

    pub fn update_apps(&mut self) {
        self.set_apps(apps::list());
        self.collect_groups();
        let (selected, first) = (self.selected, self.first);
        self.filter();
        self.first = first.min(Shape::current().last_first(self.matches.len()));
        self.select(selected);
    }

    fn collect_groups(&mut self) {
        self.groups = [Group::Favorites, Group::All]
            .into_iter()
            .filter(|group| *group == Group::All || menu_options::shown(group.name()))
            .chain(
                (0..CATEGORIES.len())
                    .filter(|&c| self.apps.iter().any(|app| app.category == c))
                    .filter(|&c| menu_options::shown(CATEGORIES[c].0))
                    .map(Group::Category),
            )
            .collect();
    }

    pub fn has(&self, id: &str) -> bool {
        self.apps.iter().any(|app| app.id == id)
    }

    pub fn description_of(&self, id: &str) -> Option<&str> {
        let app = self.apps.iter().find(|app| app.id == id)?;
        Some(app.description.as_str()).filter(|text| !text.is_empty())
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.set_apps(apps::list());
            apps::refresh();
            self.collect_groups();
            self.query.clear();
            self.hovered_power = None;
            self.confirm = None;
            self.show(Group::All);
            self.opened = Instant::now();
            self.pill = pill(Shape::current());
            self.highlight = (LIST as f32, TOP as f32);
        }
    }

    fn show(&mut self, group: Group) {
        self.group = group;
        self.selected = 0;
        self.first = 0;
        self.wheel = 0.0;
        self.filter();
    }

    fn filter(&mut self) {
        let query = apps::fold(self.query.text());
        self.matches = (0..self.apps.len())
            .filter(|&i| {
                let app = &self.apps[i];
                if !query.is_empty() {
                    return apps::rank(app, &query).is_some();
                }
                match self.group {
                    Group::Favorites => self.favorites.contains(&app.id),
                    Group::All => true,
                    Group::Category(category) => app.category == category,
                }
            })
            .collect();
        let (apps, favorites) = (&self.apps, &self.favorites);
        self.matches.sort_by_key(|&i| {
            let rank = if query.is_empty() {
                None
            } else {
                apps::rank(&apps[i], &query)
            };
            (rank, !favorites.contains(&apps[i].id))
        });
        self.dirty = true;
    }

    fn select(&mut self, index: usize) {
        let shape = Shape::current();
        let columns = shape.columns();
        self.selected = index.min(self.matches.len().saturating_sub(1));
        let row = self.selected / columns;
        let top = (self.first / columns)
            .min(row)
            .max((row + 1).saturating_sub(shape.rows()));
        self.first = top * columns;
        self.dirty = true;
    }

    pub fn restyle(&mut self) {
        self.collect_groups();
        if !self.groups.contains(&self.group) {
            self.show(Group::All);
        }
        self.pill = pill(Shape::current());
        self.dirty = true;
    }

    /// Holds the opening animation while the panel it comes from is on its way.
    pub fn wait(&mut self) {
        self.opened = Instant::now();
    }

    pub fn advance(&mut self, step: f32) {
        let (x, y) = Shape::current().slot(self.selected.saturating_sub(self.first));
        self.highlight.0 += (x as f32 - self.highlight.0) * step;
        self.highlight.1 += (y as f32 - self.highlight.1) * step;
    }

    fn step_group(&mut self, step: isize) {
        let current = self.groups.iter().position(|&g| g == self.group);
        let next = current
            .unwrap_or(0)
            .saturating_add_signed(step)
            .min(self.groups.len().saturating_sub(1));
        if let Some(&group) = self.groups.get(next) {
            self.query.clear();
            self.show(group);
        }
    }

    pub fn scroll(&mut self, pixels: f64) {
        self.wheel += pixels;
        let shape = Shape::current();
        let height = shape.cell().1 as f64;
        let rows = (self.wheel / height) as isize;
        if rows == 0 {
            return;
        }
        self.wheel -= rows as f64 * height;
        let first = self
            .first
            .saturating_add_signed(rows * shape.columns() as isize)
            .min(shape.last_first(self.matches.len()));
        if first != self.first {
            self.first = first;
            self.dirty = true;
        }
    }

    pub fn key(&mut self, key: Keysym, ctrl: bool, shift: bool) -> (Option<usize>, Edit) {
        self.dirty = true;
        let typed = !self.query.is_empty();
        let mut edit = Edit::Ignored;
        match key {
            Keysym::Escape => self.open = false,
            Keysym::Return | Keysym::KP_Enter => {
                return (self.matches.get(self.selected).copied(), edit);
            }
            Keysym::Up => {
                let columns = Shape::current().columns();
                self.select(self.selected.saturating_sub(columns));
            }
            Keysym::Down => self.select(self.selected + Shape::current().columns()),
            Keysym::Left if Shape::current().grid => {
                self.select(self.selected.saturating_sub(1));
            }
            Keysym::Right if Shape::current().grid => self.select(self.selected + 1),
            Keysym::Left if !typed => self.step_group(-1),
            Keysym::Right if !typed => self.step_group(1),
            key => {
                let before = self.query.text().len();
                edit = self.query.key(key, ctrl, shift, false);
                if matches!(edit, Edit::Changed | Edit::Cut(_)) {
                    let grew = self.query.text().len() > before;
                    self.show(if grew { Group::All } else { self.group });
                }
            }
        }
        (None, edit)
    }

    pub fn paste(&mut self, value: &str) {
        self.query.insert(value);
        self.show(Group::All);
        self.dirty = true;
    }

    pub fn click_search(&mut self, font: Option<&Font>, x: i32, y: i32) -> bool {
        let width = Shape::current().width;
        let inside =
            (PADDING..width - PADDING).contains(&x) && (PADDING..PADDING + SEARCH).contains(&y);
        if inside {
            let style = Style {
                search: true,
                focused: true,
                secret: false,
            };
            self.query
                .click(font, x - PADDING, width - PADDING * 2, style);
            self.dirty = true;
        }
        inside
    }

    pub fn hover(&mut self, x: i32, y: i32) {
        let shape = Shape::current();
        let power = shape.power_at(x, y);
        if power != self.hovered_power {
            self.hovered_power = power;
            if self.confirm != power {
                self.confirm = None;
            }
            self.dirty = true;
        }
        let group = shape.group_at(x, y).filter(|&row| row < self.groups.len());
        if let Some(slot) = shape.slot_at(x, y) {
            let index = self.first + slot;
            if index < self.matches.len() && index != self.selected {
                self.selected = index;
            }
        }
        if group != self.hovered_group {
            self.hovered_group = group;
            self.dirty = true;
        }
    }

    pub fn cursor(&self, x: i32, y: i32) -> CursorIcon {
        let shape = Shape::current();
        if (PADDING..shape.width - PADDING).contains(&x) && (PADDING..PADDING + SEARCH).contains(&y)
        {
            return CursorIcon::Text;
        }
        let group = shape
            .group_at(x, y)
            .is_some_and(|row| row < self.groups.len());
        let app = shape
            .slot_at(x, y)
            .is_some_and(|slot| self.first + slot < self.matches.len());
        clickable(group || app || shape.power_at(x, y).is_some())
    }

    pub fn click(&mut self, x: i32, y: i32, secondary: bool) -> Option<Choice> {
        let shape = Shape::current();
        if let Some(index) = shape.power_at(x, y) {
            if self.confirm != Some(index) {
                self.confirm = Some(index);
                self.dirty = true;
                return None;
            }
            self.confirm = None;
            self.open = false;
            return Some(Choice::Power(POWER[index].2));
        }
        if let Some(row) = shape.group_at(x, y) {
            let group = *self.groups.get(row)?;
            self.query.clear();
            self.show(group);
            return None;
        }
        let app = *self.matches.get(self.first + shape.slot_at(x, y)?)?;
        Some(if secondary {
            Choice::Options(app)
        } else {
            Choice::Launch(app)
        })
    }

    pub fn shortcut_index(&self, mods: u32, sym: u32) -> Option<usize> {
        let id = apps::shortcuts(&self.apps, &|key| crate::services::settings::text(key))
            .into_iter()
            .find(|entry| (entry.2, entry.3) == (mods, sym))?
            .0;
        self.apps.iter().position(|app| app.id == id)
    }

    /// The application and command of the action that declares this shortcut.
    pub fn shortcut_action(&self, mods: u32, sym: u32) -> Option<(usize, String)> {
        self.apps.iter().enumerate().find_map(|(index, app)| {
            let action = app.actions.iter().find(|action| {
                let mut keys = action.shortcuts.iter();
                keys.any(|text| crate::services::shortcuts::declares(text, mods, sym))
            })?;
            Some((index, action.exec.clone()))
        })
    }

    fn mark_seen(&mut self, index: usize) {
        if self.seen.insert(self.apps[index].id.clone()) {
            if let Err(error) = apps::save_seen(&self.seen) {
                eprintln!("failed to save the known applications: {error}");
            }
            self.dirty = true;
        }
    }

    pub fn app(&self, index: usize) -> (&str, bool) {
        let app = &self.apps[index];
        (&app.exec, app.terminal)
    }

    pub fn id(&self, index: usize) -> &str {
        &self.apps[index].id
    }

    pub fn id_for(&self, app_id: &str) -> Option<String> {
        self.find(app_id).map(|index| self.apps[index].id.clone())
    }

    /// The application a window belongs to.
    pub fn app_of(&self, app_id: &str) -> Option<&App> {
        self.find(app_id).map(|index| &self.apps[index])
    }

    pub fn find(&self, app_id: &str) -> Option<usize> {
        if app_id.is_empty() {
            return None;
        }
        if let Some(&index) = self.found.borrow().get(app_id) {
            return index;
        }
        let index = self.search(app_id);
        self.found.borrow_mut().insert(app_id.to_string(), index);
        index
    }

    fn search(&self, app_id: &str) -> Option<usize> {
        let file = format!("{app_id}.desktop").to_lowercase();
        let suffix = format!(".{file}");
        let id = |app: &App| app.id.to_lowercase();
        self.apps
            .iter()
            .position(|app| id(app) == file)
            .or_else(|| {
                self.apps
                    .iter()
                    .position(|app| app.wm_class.eq_ignore_ascii_case(app_id))
            })
            .or_else(|| self.apps.iter().position(|app| id(app).ends_with(&suffix)))
    }

    pub fn icon_for(&self, app_id: &str) -> String {
        // The Settings window belongs to no installed application.
        if app_id == crate::core::appwindow::APP_ID {
            return "preferences-system".to_string();
        }
        self.find(app_id)
            .map_or_else(|| app_id.to_string(), |index| self.apps[index].icon.clone())
    }

    pub fn initial_for(&self, app_id: &str) -> String {
        let name = self
            .find(app_id)
            .map_or(app_id, |index| &self.apps[index].name);
        name.chars().take(1).flat_map(char::to_uppercase).collect()
    }

    pub fn favorite_state(&self, app_id: &str) -> Option<bool> {
        self.find(app_id)
            .map(|index| self.favorites.contains(&self.apps[index].id))
    }

    pub fn toggle_favorite(&mut self, app_id: &str) {
        let Some(id) = self.id_for(app_id) else {
            return;
        };
        if !self.favorites.remove(&id) {
            self.favorites.insert(id);
        }
        if let Err(error) = apps::save_favorites(&self.favorites) {
            eprintln!("failed to save favorites: {error}");
        }
        let first = self.first;
        self.filter();
        self.first = first.min(Shape::current().last_first(self.matches.len()));
        self.select(self.selected);
        self.dirty = true;
    }

    pub fn refresh(&mut self, art: &mut Art) {
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        let shape = Shape::current();
        let width = shape.width;
        let mut canvas = Canvas::new(width, shape.height());
        let right = width - PADDING - BAR;
        let field = (PADDING, PADDING, width - PADDING * 2, SEARCH);
        let style = Style {
            search: true,
            focused: true,
            secret: false,
        };
        let font = art.font.as_ref();
        self.query
            .paint(&mut canvas, font, field, "Search applications", style);

        for (row, &group) in self.groups.iter().enumerate().take(ROWS) {
            let y = TOP + row as i32 * ROW;
            let area = (PADDING, y + 1, SIDE, ROW - 2);
            let current = group == self.group;
            if current {
                canvas.selected(area, 8);
            } else if self.hovered_group == Some(row) {
                canvas.rounded(area, 8, soft());
            }
            let color = if current { text() } else { dim() };
            canvas.glyph(group.icon(), (PADDING + 11, y + 9), 18, color);
            if let Some(font) = font {
                let at = (PADDING + 40, y + 23);
                canvas.text(font, group.name(), at, PADDING + SIDE - 4, text());
            }
        }

        if self.matches.is_empty()
            && let Some(font) = font
        {
            let message = if self.query.is_empty() && self.group == Group::Favorites {
                "Right-click an app to favorite"
            } else {
                "Nothing found"
            };
            canvas.text(font, message, (LIST + 11, TOP + 23), right, dim());
        }
        canvas.upright(PADDING * 3 / 2 + SIDE, TOP, shape.area());
        let shown = shape.columns() * shape.rows();
        let highlight = crate::services::settings::MENU_NEW.get() == 1;
        for (slot, &index) in self.matches.iter().skip(self.first).take(shown).enumerate() {
            let (x, y) = shape.slot(slot);
            let (cell, tall) = shape.cell();
            let app = &self.apps[index];
            let (side, at) = if shape.grid {
                (32_i32, (x + (cell - 32) / 2, y + 10))
            } else {
                (24, (x + 11, y + 6))
            };
            if let Some(pixmap) = art.icons.get(&app.icon, side as u32) {
                canvas.pixmap(pixmap, at);
            } else {
                canvas.rounded((at.0, at.1, side, side), 7, key());
                let initial: String = app.name.chars().take(1).collect();
                if let Some(font) = font {
                    let font = font.strong();
                    let spare = side - theme::raw_width(Some(&font), &initial);
                    let base = (at.0 + spare / 2, at.1 + side / 2 + 5);
                    canvas.raw(&font, &initial, base, at.0 + side, text());
                }
            }
            let new = highlight && !self.seen.contains(&app.id);
            if new {
                let dot = if shape.grid {
                    (at.0 + side - 4, at.1 - 2, 8, 8)
                } else {
                    (x + 1, y + tall / 2 - 3, 6, 6)
                };
                canvas.rounded(dot, 4, theme::accent());
            }
            let favorite = self.favorites.contains(&app.id);
            if let Some(font) = font {
                if shape.grid {
                    let room = cell - 8;
                    let wide = theme::text_width(Some(font), &app.name).min(room);
                    let base = (x + (cell - wide) / 2, y + 60);
                    canvas.text(font, &app.name, base, x + cell - 4, text());
                } else {
                    let end = x + cell - if favorite { 34 } else { 10 };
                    canvas.text(font, &app.name, (x + 46, y + 23), end, text());
                }
            }
            if favorite && !shape.grid {
                canvas.glyph("star", (right - 26, y + 10), 16, dim());
            }
        }

        if self.matches.len() > shown {
            let columns = shape.columns();
            let (rows, total) = (shape.rows(), self.matches.len().div_ceil(columns));
            let track = shape.area();
            let thumb = (track * rows as i32 / total as i32).max(24);
            let y = TOP + (track - thumb) * (self.first / columns) as i32 / (total - rows) as i32;
            canvas.rounded((width - PADDING - 4, y, 4, thumb), 2, theme::faint());
        }

        canvas.divider(PADDING, TOP - 5, width - PADDING * 2);
        canvas.divider(PADDING, shape.base(), width - PADDING * 2);
        for (index, (_, icon, action)) in POWER.into_iter().enumerate() {
            let area = (shape.power_x(index), shape.footer(), BUTTON, BUTTON);
            let mut color = dim();
            if self.confirm == Some(index) {
                canvas.rounded(area, 8, theme::alarm());
                color = theme::ink_on(theme::alarm());
            } else if self.hovered_power == Some(index) {
                canvas.rounded(area, 8, soft());
                color = if last_resort(action) {
                    theme::alarm()
                } else {
                    text()
                };
            }
            canvas.glyph(icon, (area.0 + 7, area.1 + 7), 18, color);
        }
        let user = std::env::var("USER").unwrap_or_default();
        let footer = shape.footer();
        let disc = (PADDING + 6, footer + (BUTTON - FACE) / 2, FACE, FACE);
        canvas.rounded(disc, FACE / 2, theme::FACE);
        if let Some(font) = font {
            let strong = font.strong();
            let initial: String = user.chars().take(1).flat_map(char::to_uppercase).collect();
            let spare = FACE - theme::raw_width(Some(&strong), &initial);
            let at = (disc.0 + spare / 2, disc.1 + 19);
            canvas.raw(&strong, &initial, at, disc.0 + FACE, theme::WHITE);
            let (at, end) = ((disc.0 + FACE + 10, footer + 21), shape.power_x(0) - 6);
            match (self.confirm, self.hovered_power) {
                (Some(index), _) => {
                    let name = i18n::tr(POWER[index].0).to_lowercase();
                    let label = i18n::fill("Click again: {}", &[&name]);
                    canvas.raw(&strong, &label, at, end, theme::alarm());
                }
                (None, Some(index)) => canvas.text(font, POWER[index].0, at, end, text()),
                _ => canvas.raw(&strong, &user, at, end, text()),
            }
        }

        self.buffer = Some(canvas.into_buffer());
    }

    fn progress(&self) -> f32 {
        render::ease(self.opened.elapsed().as_secs_f32() / 0.18)
    }

    pub fn layers(
        &self,
        location: Point<i32, Logical>,
        alpha: f32,
    ) -> Vec<(Sprite, Point<i32, Logical>, f32)> {
        let mut layers = Vec::new();
        if let Some(buffer) = &self.buffer {
            layers.push((buffer.clone(), location, alpha));
        }
        let shape = Shape::current();
        let shown = shape.columns() * shape.rows();
        let visible = self.selected >= self.first && self.selected < self.first + shown;
        if visible && !self.matches.is_empty() {
            let (x, y) = self.highlight;
            let offset = Point::from((x.round() as i32, y.round() as i32));
            layers.push((self.pill.clone(), location + offset, alpha));
        }
        layers
    }
}

fn pill(shape: Shape) -> Sprite {
    let (width, height) = shape.cell();
    let mut canvas = Canvas::new(width, height);
    canvas.rounded((0, 0, width, height), 8, soft());
    canvas.into_buffer()
}

impl Lume {
    pub fn menu_frame(&self) -> Option<(Rectangle<i32, Logical>, f32)> {
        let mut area = self.menu_area()?;
        let progress = self.shell.menu.progress();
        area.loc.y += ((1.0 - progress) * 14.0).round() as i32;
        Some((area, progress))
    }

    pub fn menu_area(&self) -> Option<Rectangle<i32, Logical>> {
        if !self.shell.menu.open {
            return None;
        }
        let from = self.shell.panels.menu_from;
        let anchor = self
            .anchor_of("menu", from)
            .or_else(|| self.anchor_of("menu", None));
        let shape = Shape::current();
        let size = Size::from((shape.width, shape.height()));
        let (panel, center) = anchor.map_or((from, None), |(id, at)| (Some(id), Some(at)));
        let center = panel
            .and_then(|id| self.panel_frame(id))
            .map(|(_, area)| area.loc + Point::from((area.size.w / 2, area.size.h / 2)))
            .or(center);
        if crate::services::settings::MENU_PLACE.get() == 1
            && let Some(screen) = panel
                .and_then(|id| self.panel_frame(id))
                .and_then(|(spec, _)| self.output_area(&spec.monitor))
                .or_else(|| self.screen())
        {
            let middle = ((screen.size.w - size.w) / 2, (screen.size.h - size.h) / 2);
            return Some(Rectangle::new(screen.loc + Point::from(middle), size));
        }
        Some(Rectangle::new(self.beside(panel, center, size), size))
    }

    pub fn over_menu(&self, position: Point<f64, Logical>) -> bool {
        self.menu_area()
            .is_some_and(|area| area.to_f64().contains(position))
    }

    pub fn menu_cursor(&self, position: Point<f64, Logical>) -> Option<CursorIcon> {
        let area = self.menu_area()?;
        if !area.to_f64().contains(position) {
            return None;
        }
        let local = position.to_i32_floor::<i32>() - area.loc;
        Some(self.shell.menu.cursor(local.x, local.y))
    }

    pub fn launch(&mut self, index: usize) {
        self.shell.menu.mark_seen(index);
        if self.shell.menu.id(index) == SETTINGS_APP {
            self.shell.menu.open = false;
            self.open_settings();
            return;
        }
        if self.shell.menu.id(index) == SCREENSHOT_APP {
            self.request_screenshot();
            return;
        }
        let exec = self.shell.menu.app(index).0.to_string();
        self.launch_line(index, &exec);
    }

    /// Runs a command of an application.
    pub fn launch_line(&mut self, index: usize, exec: &str) {
        let id = self.shell.menu.id(index).to_string();
        let terminal = self.shell.menu.app(index).1;
        self.launch_exec(&id, exec, terminal);
    }

    /// Runs `exec` as the application with the desktop file `id`, with what
    /// the user adds to how it opens.
    pub fn launch_exec(&mut self, id: &str, exec: &str, terminal: bool) {
        self.refresh_injection_refusals();
        let exec = launching::command(id, exec);
        let id = id.trim_end_matches(".desktop");
        let mut command = if terminal {
            let mut command = self.app_command(id, &self.terminal());
            command.args(["-e", "sh", "-c", &exec]);
            command
        } else {
            let mut command = self.app_command(id, "sh");
            command.args(["-c", &exec]);
            command
        };
        match command.detach() {
            Ok(_) => self.expect_app(id),
            Err(error) => eprintln!("failed to open the application: {error}"),
        }
        self.shell.menu.open = false;
    }

    pub fn launch_app(&mut self, app_id: &str) {
        if let Some(index) = self.shell.menu.find(app_id) {
            self.launch(index);
        }
    }
}
