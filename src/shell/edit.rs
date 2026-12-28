use crate::i18n;
use crate::shell::flyout::Kind;
use crate::shell::pointer::clickable;
use smithay::input::pointer::CursorIcon;
use std::collections::HashMap;

use crate::shell::theme::Sprite;
use smithay::{
    input::keyboard::Keysym,
    utils::{Logical, Point, Rectangle, Size},
};

use crate::{
    services::{
        apps,
        panels::{self, Spec},
        settings, widgets,
    },
    shell::input::{Edit, Input, Style},
    shell::{
        flyout::{Action, Area, Look, Painter},
        icons::Symbol,
        prefs::page,
        theme::{self, Canvas, Font, accent, dim, soft, text},
    },
    state::Lume,
};

const LEFT: i32 = 20;
const CONTROLS: i32 = 176;
const ROW: i32 = 44;
const OPTIONS: i32 = 624;
/// The options start below the title and the choice of panel.
const OPTIONS_TOP: i32 = 110;
const OPTIONS_BOTTOM: i32 = 62;
const CONTROL: i32 = 34;
const EXPLORER: i32 = 300;
const ENTRY: i32 = 40;
const LIST_TOP: i32 = 102;
const GHOST: i32 = 44;
const HANDLE: f64 = 5.0;
const THRESHOLD: f64 = 6.0;
const EDGE_THRESHOLD: f64 = 40.0;
const WIDGET: &str = "widget:";

#[derive(Clone, Copy, PartialEq)]
pub enum Press {
    Search,
    Widgets,
    Spacer,
    Options,
    Done,
    Tab(u32),
    Set(Field, usize),
    AddPanel,
    Clone,
    Delete,
    Reset,
    Entry(usize),
    Remove,
    Configure,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Piece {
    Item,
    Bar,
    Options,
    Explorer,
}

struct Drawn {
    key: String,
    buffer: Sprite,
    hits: Vec<(Area, Action)>,
}

struct Listed {
    id: String,
    name: String,
    icon: Symbol,
    group: &'static str,
}

#[derive(Clone, Copy)]
enum Source {
    Item(u32, usize),
    New(usize),
    Panel(u32),
    Thickness(u32),
}

struct Drag {
    source: Source,
    origin: Point<f64, Logical>,
    position: Point<f64, Logical>,
    moved: bool,
}

pub struct Mode {
    pub panel: Option<u32>,
    options: bool,
    explorer: bool,
    listed: Vec<Listed>,
    search: Input,
    scroll: usize,
    item: Option<usize>,
    hover: Option<(Piece, Action)>,
    drawn: HashMap<Piece, Drawn>,
    drag: Option<Drag>,
}

/// A picture, where it goes, the area it shows in and how much it has risen.
pub type EditLayer = (Sprite, Point<i32, Logical>, Rectangle<i32, Logical>, f32);

impl Mode {
    fn new(panel: Option<u32>) -> Self {
        Self {
            panel,
            options: false,
            explorer: false,
            listed: Vec::new(),
            search: Input::default(),
            scroll: 0,
            item: None,
            hover: None,
            drawn: HashMap::new(),
            drag: None,
        }
    }

    /// The lines of the list: a heading before each group, then its entries.
    fn lines(&self) -> Vec<Result<usize, &'static str>> {
        let mut lines = Vec::new();
        let mut group = "";
        for index in self.matches() {
            if self.listed[index].group != group {
                group = self.listed[index].group;
                lines.push(Err(group));
            }
            lines.push(Ok(index));
        }
        lines
    }

    fn matches(&self) -> Vec<usize> {
        let wanted = apps::fold(self.search.text());
        (0..self.listed.len())
            .filter(|&index| apps::fold(i18n::tr(&self.listed[index].name)).contains(&wanted))
            .collect()
    }
}

#[derive(Clone, Copy)]
pub struct State {
    pub panel: Option<u32>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Field {
    Edge,
    Length,
    Width,
    Align,
    Visibility,
    Surface,
    Floating,
    Thickness,
    Spacing,
    Monitor,
}

/// The icon of what Lume draws itself; applications' come from `panel_symbol`.
pub fn item_icon(id: &str) -> Symbol {
    let own = match id {
        "desktops" => "overview",
        "menu" => "lume-moon",
        "tasks" => "window",
        "tray" => "more",
        "clock" => "clock",
        "network" => "network",
        "battery" => "battery",
        "clipboard" => "clipboard",
        "notifications" => "bell",
        "volume" => "volume",
        "power" => "power",
        _ => "spacer",
    };
    Symbol::Own(own)
}

/// Everything that can be added, in the order of its groups.
fn catalog() -> Vec<Listed> {
    let listed = |id: &str, name: &str, icon: Symbol, group: &'static str| Listed {
        id: id.to_string(),
        name: name.to_string(),
        icon,
        group,
    };
    let builtin = |group: &'static str, ids: &[&str]| {
        ids.iter()
            .map(|id| listed(id, &item_name(id), item_icon(id), group))
            .collect::<Vec<_>>()
    };
    let mut entries = builtin(
        "Panel",
        &["menu", "tasks", "desktops", "clock", "tray", panels::SPACER],
    );
    entries.extend(builtin(
        "Launchers",
        &["terminal", "files", "monitor", "settings"],
    ));
    for (kind, name) in widgets::KINDS {
        let icon = Symbol::Own(match kind {
            "clock" => "clock",
            "system" => "pulse",
            "spotify" => "music",
            _ => "note",
        });
        let id = format!("{WIDGET}{kind}");
        entries.push(listed(&id, name, icon, "Desktop widgets"));
    }
    let apps = apps::list();
    for (category, (group, _)) in apps::CATEGORIES.iter().enumerate() {
        entries.extend(
            apps.iter()
                .filter(|app| app.category == category)
                .map(|app| listed(&app.id, &app.name, Symbol::Theme(app.icon.clone()), group)),
        );
    }
    entries
}

fn settings_page(id: &str) -> Option<usize> {
    match id {
        "clock" => Some(page::LANGUAGE),
        "network" => Some(page::NETWORK),
        "battery" => Some(page::POWER),
        "volume" => Some(page::SOUND),
        "notifications" => Some(page::NOTIFICATIONS),
        "desktops" | "tasks" => Some(page::WINDOWS),
        "terminal" => Some(page::APPLICATIONS),
        _ => None,
    }
}

fn configurable(id: &str) -> bool {
    id == "tray" || id.ends_with(".desktop") || settings_page(id).is_some()
}

fn inner_distance(spec: &Spec, area: Rectangle<i32, Logical>, at: Point<f64, Logical>) -> f64 {
    let area = area.to_f64();
    match spec.edge {
        panels::TOP => at.y - area.loc.y,
        panels::BOTTOM => area.loc.y + area.size.h - at.y,
        panels::LEFT => at.x - area.loc.x,
        _ => area.loc.x + area.size.w - at.x,
    }
}

fn alongside(spec: &Spec, area: Rectangle<i32, Logical>, at: Point<f64, Logical>) -> bool {
    let area = area.to_f64();
    if spec.vertical() {
        at.y >= area.loc.y && at.y < area.loc.y + area.size.h
    } else {
        at.x >= area.loc.x && at.x < area.loc.x + area.size.w
    }
}

pub fn item_name(id: &str) -> String {
    if id == panels::SPACER {
        return "Spacer".to_string();
    }
    panels::BUILTIN
        .iter()
        .find(|item| item.0 == id)
        .map(|item| item.1.to_string())
        .or_else(|| {
            apps::list()
                .iter()
                .find(|app| app.id == id)
                .map(|app| app.name.clone())
        })
        .unwrap_or_else(|| id.to_string())
}

fn get(spec: &Spec, field: Field, monitors: &[String]) -> usize {
    match field {
        Field::Edge => spec.edge,
        Field::Length => spec.length,
        Field::Width => spec.width,
        Field::Align => spec.align,
        Field::Visibility => spec.visibility,
        Field::Surface => spec.surface,
        Field::Floating => spec.floating,
        Field::Thickness => spec.thickness,
        Field::Spacing => spec.spacing,
        Field::Monitor => monitors
            .iter()
            .position(|name| *name == spec.monitor)
            .map_or(0, |index| index + 1),
    }
}

const BUTTONS: [(&str, Press); 4] = [
    ("Add widgets", Press::Widgets),
    ("Add spacer", Press::Spacer),
    ("Panel options", Press::Options),
    ("Done", Press::Done),
];

/// Where the buttons of the bar go: their labels change with the language.
fn button_areas(font: Option<&Font>) -> Vec<Area> {
    let mut x = 8;
    BUTTONS
        .iter()
        .map(|(label, _)| {
            let width = theme::text_width(font, label) + 32;
            let area = (x, 8, width, 32);
            x += width + 6;
            area
        })
        .collect()
}

fn bar_size(font: Option<&Font>) -> Size<i32, Logical> {
    let end = button_areas(font)
        .last()
        .map_or(0, |(x, _, width, _)| x + width);
    (end + 8, 48).into()
}

fn paint_bar(p: &mut Painter, areas: &[Area], options: bool, explorer: bool) {
    for ((label, press), area) in BUTTONS.into_iter().zip(areas) {
        let look = match press {
            Press::Done => Look::Primary,
            Press::Options if options => Look::Held,
            Press::Widgets if explorer => Look::Held,
            _ => Look::Plain,
        };
        p.button(*area, label, Action::Edit(press), look);
    }
}

/// Panels are told apart by their edge, and by a number when it repeats.
fn panel_name(list: &[Spec], index: usize) -> String {
    let edge = list[index].edge;
    let name = i18n::tr(panels::EDGES[edge]);
    match list[..index]
        .iter()
        .filter(|spec| spec.edge == edge)
        .count()
    {
        0 => name.to_string(),
        before => format!("{name} {}", before + 1),
    }
}

const CHOICES: [(&str, Field, &[&str]); 6] = [
    ("Edge", Field::Edge, &panels::EDGES),
    ("Length", Field::Length, &panels::LENGTHS),
    ("Alignment", Field::Align, &panels::ALIGNS),
    ("Visibility", Field::Visibility, &panels::VISIBILITIES),
    ("Surface", Field::Surface, &panels::SURFACES),
    ("Floating", Field::Floating, &panels::SWITCHED),
];

type Step = (&'static str, Field, usize, (usize, usize), &'static str);

fn steps(spec: &Spec) -> Vec<Step> {
    let mut steps = vec![
        ("Thickness", Field::Thickness, 2, panels::THICKNESS, " px"),
        ("Icon spacing", Field::Spacing, 2, panels::SPACING, " px"),
    ];
    if spec.length == 2 {
        steps.push(("Fixed width", Field::Width, 5, panels::WIDTH, "%"));
    }
    steps
}

fn options_height(spec: Option<&Spec>, monitors: usize) -> i32 {
    let rows = spec.map_or(1, |spec| {
        CHOICES.len() + steps(spec).len() + usize::from(monitors > 1)
    });
    OPTIONS_TOP + rows as i32 * ROW + OPTIONS_BOTTOM
}

fn paint_options(
    p: &mut Painter,
    panel: Option<u32>,
    list: &[Spec],
    monitors: &[String],
    height: i32,
) {
    let width = OPTIONS;
    p.header("Panel options", "sliders", width);

    let names: Vec<String> = (0..list.len()).map(|at| panel_name(list, at)).collect();
    let mut room = width - LEFT * 2;
    if list.len() < panels::LIMIT {
        let wide = p.measure("Add panel") + 30;
        let area = (width - LEFT - wide, 60, wide, CONTROL);
        p.button(
            area,
            "Add panel",
            Action::Edit(Press::AddPanel),
            Look::Plain,
        );
        room -= wide + 12;
    }
    if !names.is_empty() {
        let tabs: Vec<(&str, Action, bool)> = list
            .iter()
            .zip(&names)
            .map(|(spec, name)| {
                let action = Action::Edit(Press::Tab(spec.id));
                (name.as_str(), action, panel == Some(spec.id))
            })
            .collect();
        let wide: i32 = names.iter().map(|name| p.measure(name) + 34).sum();
        p.choice((LEFT, 60, wide.min(room), CONTROL), &tabs);
    }

    let bottom = height - OPTIONS_BOTTOM + 14;
    p.divider(LEFT, height - OPTIONS_BOTTOM + 2, width - LEFT * 2);
    let mut at = LEFT;
    for (label, press) in [
        ("Reset all", Press::Reset),
        ("Clone", Press::Clone),
        ("Delete", Press::Delete),
    ] {
        let wide = p.measure(label) + 30;
        if press == Press::Reset {
            p.button(
                (at, bottom, wide, 32),
                label,
                Action::Edit(press),
                Look::Plain,
            );
            at = width - LEFT;
        } else if panel.is_some() {
            at -= wide;
            p.button(
                (at, bottom, wide, 32),
                label,
                Action::Edit(press),
                Look::Plain,
            );
            at -= 8;
        }
    }

    let Some(spec) = list.iter().find(|spec| Some(spec.id) == panel) else {
        p.text(
            "There are no panels. Add one with Add panel.",
            LEFT,
            OPTIONS_TOP + 22,
            width,
            dim(),
        );
        return;
    };
    let mut y = OPTIONS_TOP;
    let room = width - CONTROLS - LEFT;
    let label = |p: &mut Painter, value: &str, y: i32| {
        p.text(value, LEFT, y + 22, CONTROLS, text());
    };
    for (name, field, options) in CHOICES {
        label(p, name, y);
        let chosen = get(spec, field, monitors);
        let options: Vec<(&str, Action, bool)> = options
            .iter()
            .enumerate()
            .map(|(value, option)| {
                let action = Action::Edit(Press::Set(field, value));
                (*option, action, value == chosen)
            })
            .collect();
        p.choice((CONTROLS, y, room, CONTROL), &options);
        y += ROW;
    }
    for (name, field, step, (min, max), unit) in steps(spec) {
        let value = get(spec, field, monitors);
        let less = Action::Edit(Press::Set(field, value.saturating_sub(step).max(min)));
        let more = Action::Edit(Press::Set(field, (value + step).min(max)));
        label(p, name, y);
        let area = (CONTROLS, y, 150, CONTROL);
        p.stepper(area, &format!("{value}{unit}"), less, more);
        y += ROW;
    }
    if monitors.len() > 1 {
        label(p, "Monitor", y);
        let chosen = get(spec, Field::Monitor, monitors);
        let options: Vec<(&str, Action, bool)> = std::iter::once("Primary")
            .chain(monitors.iter().map(String::as_str))
            .enumerate()
            .map(|(value, name)| {
                let action = Action::Edit(Press::Set(Field::Monitor, value));
                (name, action, value == chosen)
            })
            .collect();
        p.choice((CONTROLS, y, room, CONTROL), &options);
    }
}

/// How many lines of the list fit in an explorer this tall.
fn rows(height: i32) -> usize {
    ((height - LIST_TOP - 8) / ENTRY).max(1) as usize
}

fn paint_explorer(p: &mut Painter, mode: &Mode, height: i32) {
    p.header("Add widgets", "plus", EXPLORER);
    let style = Style {
        search: true,
        focused: true,
        secret: false,
    };
    p.input(
        (12, 58, EXPLORER - 24, 34),
        &mode.search,
        "Type to search",
        style,
        Action::Edit(Press::Search),
    );
    let lines = mode.lines();
    if lines.is_empty() {
        p.text("Nothing matches.", LEFT, LIST_TOP + 24, EXPLORER, dim());
    }
    for (row, line) in lines
        .iter()
        .skip(mode.scroll)
        .take(rows(height))
        .enumerate()
    {
        let y = LIST_TOP + row as i32 * ENTRY;
        match *line {
            Err(group) => p.caption(group, LEFT, y + 26, EXPLORER - 12),
            Ok(index) => {
                let entry = &mode.listed[index];
                let area = (8, y, EXPLORER - 16, ENTRY - 4);
                p.row(
                    area,
                    &entry.icon,
                    &entry.name,
                    Action::Edit(Press::Entry(index)),
                );
            }
        }
    }
}

fn paint_item(p: &mut Painter, id: &str, width: i32) {
    p.strong(&item_name(id), (8, 8, width - 16, 26), text());
    let mut y = 40;
    if configurable(id) {
        p.button(
            (10, y, width - 20, 32),
            "Configure",
            Action::Edit(Press::Configure),
            Look::Plain,
        );
        y += 38;
    }
    p.button(
        (10, y, width - 20, 32),
        "Remove",
        Action::Edit(Press::Remove),
        Look::Plain,
    );
}

impl Lume {
    pub fn monitor_names(&self) -> Vec<String> {
        self.space.outputs().map(|output| output.name()).collect()
    }

    pub fn editing(&self) -> Option<State> {
        self.shell
            .edit
            .as_ref()
            .map(|mode| State { panel: mode.panel })
    }

    pub fn open_edit(&mut self, panel: Option<u32>) {
        let panels = &self.shell.panels;
        let panel = panel
            .filter(|id| panels.get(*id).is_some())
            .or_else(|| panels.list.first().map(|spec| spec.id));
        self.shell.context = None;
        self.shell.menu.open = false;
        self.close_flyout();
        match &mut self.shell.edit {
            Some(mode) => {
                mode.panel = panel;
                mode.item = None;
            }
            None => self.shell.edit = Some(Mode::new(panel)),
        }
        self.refit_maximized();
    }

    pub fn close_edit(&mut self) {
        if self.shell.edit.take().is_some() {
            self.shell.panels.save();
            self.refit_maximized();
        }
    }

    pub fn add_panel(&mut self, template: Option<u32>) {
        let list = &self.shell.panels.list;
        if list.len() >= panels::LIMIT {
            return;
        }
        let id = list.iter().map(|spec| spec.id).max().unwrap_or(0) + 1;
        let spec = match template.and_then(|other| self.shell.panels.get(other)) {
            Some(other) => Spec {
                id,
                ..other.clone()
            },
            None => Spec {
                items: vec!["clock".to_string()],
                ..panels::blank(id)
            },
        };
        self.shell.panels.list.push(spec);
        self.open_edit(Some(id));
        self.panels_changed();
    }

    pub fn remove_panel(&mut self, id: u32) {
        self.shell.panels.list.retain(|spec| spec.id != id);
        let first = self.shell.panels.list.first().map(|spec| spec.id);
        if let Some(mode) = &mut self.shell.edit
            && mode.panel == Some(id)
        {
            mode.panel = first;
        }
        self.panels_changed();
    }

    pub fn panels_changed(&mut self) {
        self.shell.panels.save();
        self.refit_maximized();
    }

    fn set_field(&mut self, field: Field, value: usize) {
        let monitors = self.monitor_names();
        let id = self.shell.edit.as_ref().and_then(|mode| mode.panel);
        let Some(spec) = self
            .shell
            .panels
            .list
            .iter_mut()
            .find(|spec| Some(spec.id) == id)
        else {
            return;
        };
        match field {
            Field::Edge => spec.edge = value,
            Field::Length => spec.length = value,
            Field::Width => spec.width = value,
            Field::Align => spec.align = value,
            Field::Visibility => spec.visibility = value,
            Field::Surface => spec.surface = value,
            Field::Floating => spec.floating = value,
            Field::Thickness => spec.thickness = value,
            Field::Spacing => spec.spacing = value,
            Field::Monitor => {
                spec.monitor = value
                    .checked_sub(1)
                    .and_then(|index| monitors.get(index).cloned())
                    .unwrap_or_default();
            }
        }
    }

    fn edit_items(&mut self, id: u32, edit: impl FnOnce(&mut Vec<String>)) {
        if let Some(spec) = self.shell.panels.list.iter_mut().find(|spec| spec.id == id) {
            edit(&mut spec.items);
            self.panels_changed();
        }
    }

    pub fn remove_item(&mut self, panel: u32, index: usize) {
        self.edit_items(panel, |items| {
            if index < items.len() {
                items.remove(index);
            }
        });
    }

    pub fn move_item(&mut self, panel: u32, index: usize, step: isize) {
        self.edit_items(panel, |items| {
            if let Some(other) = index.checked_add_signed(step)
                && other < items.len()
                && index < items.len()
            {
                items.swap(index, other);
            }
        });
    }

    pub fn pin(&mut self, id: &str) {
        self.pin_to(None, id);
    }

    pub fn pin_to(&mut self, panel: Option<u32>, id: &str) {
        if let Some(panel) = panel.or_else(|| self.shell.panels.home()) {
            let id = id.to_string();
            self.edit_items(panel, |items| {
                if items.contains(&id) {
                    return;
                }
                let at = items
                    .iter()
                    .position(|item| item == "tasks")
                    .unwrap_or(items.len());
                items.insert(at, id);
            });
        }
    }

    pub fn pin_at(&mut self, panel: u32, index: Option<usize>, id: &str) {
        let Some(index) = index else {
            return self.pin_to(Some(panel), id);
        };
        let id = id.to_string();
        self.edit_items(panel, |items| {
            if !items.contains(&id) {
                items.insert(index.min(items.len()), id);
            }
        });
    }

    pub fn unpin(&mut self, id: &str) {
        while let Some(pinned) = self.pinned_as(id) {
            for spec in &mut self.shell.panels.list {
                spec.items.retain(|item| *item != pinned);
            }
        }
        self.panels_changed();
    }

    fn edit_frames(&self) -> Vec<(Piece, Rectangle<i32, Logical>)> {
        let (Some(mode), Some(screen)) = (&self.shell.edit, self.screen()) else {
            return Vec::new();
        };
        let mut frames = Vec::new();
        let clamp = |location: Point<i32, Logical>, size: Size<i32, Logical>| {
            let limit = |value: i32, start: i32, length: i32, size: i32| {
                value.min(start + length - size - 4).max(start + 4)
            };
            Point::from((
                limit(location.x, screen.loc.x, screen.size.w, size.w),
                limit(location.y, screen.loc.y, screen.size.h, size.h),
            ))
        };
        let frame = mode.panel.and_then(|id| self.panel_frame(id));
        let size = bar_size(self.shell.art.font.as_ref());
        let center = frame.as_ref().map(|(spec, area)| {
            let along = if spec.vertical() {
                size.h / 2 + 8
            } else {
                area.size.h / 2
            };
            area.loc + Point::from((area.size.w / 2, along))
        });
        let bar = Rectangle::new(self.beside(mode.panel, center, size), size);

        if let (Some(index), Some((spec, area))) = (mode.item, &frame)
            && let Some(id) = spec.items.get(index)
            && let Some(cell) = self
                .cells(spec, *area)
                .into_iter()
                .find(|c| c.index == index)
        {
            let size = Size::from((220, if configurable(id) { 120 } else { 82 }));
            let center = cell.area.loc + Point::from((cell.area.size.w / 2, cell.area.size.h / 2));
            let mut popup = Rectangle::new(self.beside(mode.panel, Some(center), size), size);
            if popup.overlaps(bar) {
                popup.loc = clamp(
                    match spec.edge {
                        panels::TOP => (popup.loc.x, bar.loc.y + bar.size.h + 6).into(),
                        panels::BOTTOM => (popup.loc.x, bar.loc.y - size.h - 6).into(),
                        panels::LEFT => (popup.loc.x, bar.loc.y + bar.size.h + 6).into(),
                        _ => (popup.loc.x, bar.loc.y + bar.size.h + 6).into(),
                    },
                    size,
                );
            }
            frames.push((Piece::Item, popup));
        }
        frames.push((Piece::Bar, bar));

        if mode.options {
            let height = options_height(
                frame.as_ref().map(|(spec, _)| spec),
                self.space.outputs().count(),
            );
            let size = Size::from((OPTIONS, height.min(screen.size.h - 8)));
            let middle = bar.loc.x + (bar.size.w - size.w) / 2;
            let location: Point<i32, Logical> = match frame.as_ref().map(|(spec, _)| spec.edge) {
                Some(panels::TOP) => (middle, bar.loc.y + bar.size.h + 6).into(),
                Some(panels::BOTTOM) => (middle, bar.loc.y - size.h - 6).into(),
                Some(panels::LEFT) => (bar.loc.x, bar.loc.y + bar.size.h + 6).into(),
                _ => (bar.loc.x + bar.size.w - size.w, bar.loc.y + bar.size.h + 6).into(),
            };
            frames.push((Piece::Options, Rectangle::new(clamp(location, size), size)));
        }
        if mode.explorer {
            let room = self.work_area().unwrap_or(screen);
            let x = if frame
                .as_ref()
                .is_some_and(|(spec, _)| spec.edge == panels::LEFT)
            {
                room.loc.x + room.size.w - EXPLORER - 8
            } else {
                room.loc.x + 8
            };
            let area = Rectangle::new(
                (x, room.loc.y + 8).into(),
                (EXPLORER, room.size.h - 16).into(),
            );
            frames.push((Piece::Explorer, area));
        }
        frames
    }

    fn edit_hit(&self, position: Point<f64, Logical>) -> Option<(Piece, Option<Action>)> {
        let mode = self.shell.edit.as_ref()?;
        let (piece, area) = self
            .edit_frames()
            .into_iter()
            .find(|(_, area)| area.to_f64().contains(position))?;
        let local = position.to_i32_floor::<i32>() - area.loc;
        let action = mode.drawn.get(&piece).and_then(|drawn| {
            drawn
                .hits
                .iter()
                .find(|((x, y, w, h), _)| {
                    local.x >= *x && local.x < x + w && local.y >= *y && local.y < y + h
                })
                .map(|(_, action)| *action)
        });
        Some((piece, action))
    }

    /// `None` lets the rest of the shell answer, as a press there would.
    pub fn edit_cursor(&self, position: Point<f64, Logical>) -> Option<CursorIcon> {
        self.shell.edit.as_ref()?;
        if let Some((_, action)) = self.edit_hit(position) {
            return Some(match action {
                Some(Action::Edit(Press::Search)) => CursorIcon::Text,
                action => clickable(action.is_some()),
            });
        }
        if let Some(panel) = self.resize_handle(position) {
            let vertical = self
                .visible_panels()
                .iter()
                .any(|(spec, _)| spec.id == panel && spec.vertical());
            return Some(if vertical {
                CursorIcon::EwResize
            } else {
                CursorIcon::NsResize
            });
        }
        self.panel_under(position)?;
        Some(clickable(self.spot_at(position).is_some()))
    }

    pub fn over_edit(&self, position: Point<f64, Logical>) -> bool {
        self.edit_hit(position).is_some()
            || self
                .shell
                .edit
                .as_ref()
                .is_some_and(|mode| mode.drag.is_some())
    }

    fn resize_handle(&self, position: Point<f64, Logical>) -> Option<u32> {
        self.visible_panels()
            .into_iter()
            .find(|(spec, area)| {
                alongside(spec, *area, position)
                    && (inner_distance(spec, *area, position) - spec.thickness as f64).abs()
                        <= HANDLE
            })
            .map(|(spec, _)| spec.id)
    }

    fn drop_target(&self, position: Point<f64, Logical>) -> Option<(u32, usize)> {
        let (spec, area) = self
            .visible_panels()
            .into_iter()
            .find(|(_, area)| area.to_f64().contains(position))?;
        let index = self
            .cells(&spec, area)
            .iter()
            .find(|cell| {
                let cell = cell.area.to_f64();
                if spec.vertical() {
                    position.y < cell.loc.y + cell.size.h / 2.0
                } else {
                    position.x < cell.loc.x + cell.size.w / 2.0
                }
            })
            .map_or(spec.items.len(), |cell| cell.index);
        Some((spec.id, index))
    }

    pub fn edit_press(&mut self, position: Point<f64, Logical>, secondary: bool) -> bool {
        if let Some((piece, action)) = self.edit_hit(position) {
            match action {
                Some(Action::Edit(Press::Entry(index))) => {
                    self.start_edit_drag(Source::New(index), position);
                }
                Some(Action::Edit(Press::Search)) => {
                    self.click_explorer_search(position);
                    if secondary {
                        self.offer_paste(position.to_i32_round());
                    }
                }
                Some(Action::Edit(press)) => self.press_edit(press),
                Some(Action::Close) => {
                    if let Some(mode) = &mut self.shell.edit {
                        match piece {
                            Piece::Options => mode.options = false,
                            _ => mode.explorer = false,
                        }
                    }
                }
                _ => {}
            }
            return true;
        }
        if !secondary && let Some(panel) = self.resize_handle(position) {
            self.start_edit_drag(Source::Thickness(panel), position);
            return true;
        }
        if let Some(panel) = self.panel_under(position) {
            if let Some(mode) = &mut self.shell.edit {
                if mode.panel != Some(panel) {
                    mode.item = None;
                }
                mode.panel = Some(panel);
            }
            if secondary {
                self.context_panel(position);
            } else {
                let source = self
                    .spot_at(position)
                    .map_or(Source::Panel(panel), |(spot, _)| {
                        Source::Item(panel, spot.index)
                    });
                self.start_edit_drag(source, position);
            }
            return true;
        }
        self.close_edit();
        false
    }

    fn click_explorer_search(&mut self, position: Point<f64, Logical>) {
        let Some((_, area)) = self
            .edit_frames()
            .into_iter()
            .find(|(_, area)| area.to_f64().contains(position))
        else {
            return;
        };
        let font = self.shell.art.font.as_ref();
        if let Some(mode) = &mut self.shell.edit {
            let x = position.x as i32 - area.loc.x - 12;
            let style = Style {
                search: true,
                focused: true,
                secret: false,
            };
            mode.search.click(font, x, EXPLORER - 24, style);
        }
    }

    fn start_edit_drag(&mut self, source: Source, position: Point<f64, Logical>) {
        if let Some(mode) = &mut self.shell.edit {
            mode.drag = Some(Drag {
                source,
                origin: position,
                position,
                moved: false,
            });
        }
    }

    pub fn edit_motion(&mut self, position: Point<f64, Logical>) {
        let hover = self
            .edit_hit(position)
            .and_then(|(piece, action)| Some((piece, action?)));
        let Some(mode) = &mut self.shell.edit else {
            return;
        };
        mode.hover = hover;
        let Some(drag) = &mut mode.drag else {
            return;
        };
        drag.position = position;
        let offset = position - drag.origin;
        let distance = offset.x.abs().max(offset.y.abs());
        drag.moved |= distance > THRESHOLD;
        if !drag.moved {
            return;
        }
        mode.item = None;
        match drag.source {
            Source::Panel(panel) if distance > EDGE_THRESHOLD => {
                let screen = self
                    .shell
                    .panels
                    .get(panel)
                    .and_then(|spec| self.output_area(&spec.monitor));
                if let Some(screen) = screen
                    && let Some(spec) = self.shell.panels.list.iter_mut().find(|s| s.id == panel)
                {
                    spec.edge = panels::nearest_edge(
                        (
                            position.x - screen.loc.x as f64,
                            position.y - screen.loc.y as f64,
                        ),
                        (screen.size.w as f64, screen.size.h as f64),
                    );
                }
            }
            Source::Thickness(panel) => {
                let Some((spec, area)) = self.panel_frame(panel) else {
                    return;
                };
                let (min, max) = panels::THICKNESS;
                let wanted = inner_distance(&spec, area, position).max(0.0) as usize / 2 * 2;
                if let Some(spec) = self.shell.panels.list.iter_mut().find(|s| s.id == panel) {
                    spec.thickness = wanted.clamp(min, max);
                }
            }
            _ => {}
        }
    }

    pub fn edit_release(&mut self, position: Point<f64, Logical>) {
        let Some(drag) = self.shell.edit.as_mut().and_then(|mode| mode.drag.take()) else {
            return;
        };
        match drag.source {
            Source::Item(panel, index) => {
                if !drag.moved {
                    if let Some(mode) = &mut self.shell.edit {
                        mode.item = (mode.item != Some(index)).then_some(index);
                    }
                } else if let Some(to) = self.drop_target(position) {
                    panels::move_between(&mut self.shell.panels.list, (panel, index), to);
                    if let Some(mode) = &mut self.shell.edit {
                        mode.panel = Some(to.0);
                    }
                    self.panels_changed();
                }
            }
            Source::New(entry) => self.drop_entry(entry, drag.moved.then_some(position)),
            Source::Panel(_) | Source::Thickness(_) => {
                if drag.moved {
                    self.panels_changed();
                }
            }
        }
    }

    fn drop_entry(&mut self, entry: usize, at: Option<Point<f64, Logical>>) {
        let Some(mode) = &self.shell.edit else {
            return;
        };
        let Some(id) = mode.listed.get(entry).map(|entry| entry.id.clone()) else {
            return;
        };
        let current = mode.panel;
        if let Some(kind) = id.strip_prefix(WIDGET) {
            let over = at.is_some_and(|at| self.over_panel(at) || self.over_edit(at));
            if !over {
                let middle = self
                    .work_area()
                    .map(|area| area.loc + Point::from((area.size.w / 2, area.size.h / 2)));
                if let Some(at) = at.map(|at| at.to_i32_round()).or(middle) {
                    self.add_widget(kind, at);
                }
            }
            return;
        }
        let target = match at {
            Some(at) => self.drop_target(at),
            None => current.map(|panel| (panel, usize::MAX)),
        };
        if let Some((panel, index)) = target {
            self.edit_items(panel, |items| items.insert(index.min(items.len()), id));
        }
    }

    fn press_edit(&mut self, press: Press) {
        // Read before the edit state is borrowed.
        let mut listed = catalog();
        for entry in &mut listed {
            if entry.group == "Launchers" {
                entry.icon = self.panel_symbol(&entry.id);
            }
        }
        let Some(mode) = &mut self.shell.edit else {
            return;
        };
        let current = mode.panel;
        let item = mode.item;
        match press {
            Press::Search => {}
            Press::Widgets => {
                if !mode.explorer {
                    mode.listed = listed;
                    mode.search.clear();
                    mode.scroll = 0;
                }
                mode.explorer = !mode.explorer;
                mode.options = false;
                mode.item = None;
            }
            Press::Options => {
                mode.options = !mode.options;
                mode.explorer = false;
                mode.item = None;
            }
            Press::Spacer => {
                if let Some(panel) = current {
                    self.edit_items(panel, |items| items.push(panels::SPACER.to_string()));
                }
            }
            Press::Done => self.close_edit(),
            Press::Tab(id) => {
                mode.panel = Some(id);
                mode.item = None;
            }
            Press::Set(field, value) => {
                self.set_field(field, value);
                self.panels_changed();
            }
            Press::AddPanel => self.add_panel(None),
            Press::Clone => self.add_panel(current),
            Press::Delete => {
                if let Some(id) = current {
                    self.remove_panel(id);
                }
            }
            Press::Reset => {
                self.shell.panels.list = panels::defaults();
                mode.panel = self.shell.panels.list.first().map(|spec| spec.id);
                self.panels_changed();
            }
            Press::Remove => {
                mode.item = None;
                if let (Some(panel), Some(index)) = (current, item) {
                    self.remove_item(panel, index);
                }
            }
            Press::Configure => {
                let id = current
                    .and_then(|id| self.shell.panels.get(id))
                    .zip(item)
                    .and_then(|(spec, index)| spec.items.get(index))
                    .cloned();
                let Some(id) = id else {
                    return;
                };
                self.close_edit();
                match settings_page(&id) {
                    Some(page) => self.open_page(page),
                    None if id == "tray" => self.toggle_flyout(Kind::Tray, current),
                    None => self.edit_launcher(&id),
                }
            }
            Press::Entry(_) => {}
        }
    }

    pub fn key_edit(&mut self, key: Keysym) {
        let (ctrl, shift) = self.modifiers();
        let Some(mode) = &mut self.shell.edit else {
            return;
        };
        match key {
            Keysym::Escape if mode.explorer || mode.options || mode.item.is_some() => {
                mode.explorer = false;
                mode.options = false;
                mode.item = None;
            }
            Keysym::Escape => self.close_edit(),
            key => {
                if mode.explorer {
                    let edit = mode.search.key(key, ctrl, shift, false);
                    if matches!(edit, Edit::Changed | Edit::Cut(_)) {
                        mode.scroll = 0;
                    }
                    self.after_edit(edit);
                }
            }
        }
    }

    pub fn paste_edit(&mut self, value: &str) {
        if let Some(mode) = &mut self.shell.edit
            && mode.explorer
        {
            mode.search.insert(value);
            mode.scroll = 0;
        }
    }

    pub fn scroll_edit(&mut self, position: Point<f64, Logical>, amount: f64) -> bool {
        let Some((_, area)) = self
            .edit_frames()
            .into_iter()
            .find(|(piece, area)| *piece == Piece::Explorer && area.to_f64().contains(position))
        else {
            return false;
        };
        if let Some(mode) = &mut self.shell.edit {
            let last = mode.lines().len().saturating_sub(rows(area.size.h));
            let step = if amount > 0.0 { 2 } else { -2 };
            mode.scroll = mode.scroll.saturating_add_signed(step).min(last);
        }
        true
    }

    pub fn edit_layers(&mut self) -> Vec<EditLayer> {
        let frames = self.edit_frames();
        let monitors = self.monitor_names();
        let mut layers = Vec::new();
        if let Some((ghost, at)) = self.ghost_layer() {
            layers.push((ghost, at, Rectangle::new(at, (GHOST, GHOST).into()), 0.0));
        }
        if let Some((marker, area)) = self.marker_layer() {
            layers.push((marker, area.loc, area, 0.0));
        }
        let Some(mode) = &mut self.shell.edit else {
            return layers;
        };
        let list = &self.shell.panels.list;
        for (piece, area) in frames {
            let hover = mode
                .hover
                .filter(|(on, _)| *on == piece)
                .map(|(_, action)| action);
            let drawn = mode.drawn.get(&piece);
            let hovered = drawn.and_then(|d| d.hits.iter().position(|(_, a)| Some(*a) == hover));
            let key = format!(
                "{:?}-{list:?}-{monitors:?}-{}-{}-{:?}-{hovered:?}-{}-{:?}-{:?}-{}",
                mode.panel,
                mode.options,
                mode.explorer,
                mode.item,
                mode.search.state(false),
                mode.scroll,
                (area.size.w, area.size.h, settings::light(), accent()),
                self.shell.art.slides.stamp,
            );
            if drawn.is_none_or(|drawn| drawn.key != key) {
                let mut canvas = Canvas::new(area.size.w, area.size.h);
                let art = &mut self.shell.art;
                let mut painter = Painter::new(
                    &mut canvas,
                    art.font.as_ref(),
                    &mut art.icons,
                    hover,
                    &mut art.slides,
                );
                match piece {
                    Piece::Bar => {
                        let areas = button_areas(art.font.as_ref());
                        paint_bar(&mut painter, &areas, mode.options, mode.explorer);
                    }
                    Piece::Options => {
                        let height = area.size.h;
                        paint_options(&mut painter, mode.panel, list, &monitors, height);
                    }
                    Piece::Explorer => paint_explorer(&mut painter, mode, area.size.h),
                    Piece::Item => {
                        let id = list
                            .iter()
                            .find(|spec| Some(spec.id) == mode.panel)
                            .zip(mode.item)
                            .and_then(|(spec, index)| spec.items.get(index));
                        if let Some(id) = id {
                            paint_item(&mut painter, id, area.size.w);
                        }
                    }
                }
                let hits = painter.finish();
                let buffer = canvas.into_buffer();
                mode.drawn.insert(piece, Drawn { key, buffer, hits });
            }
            if let Some(drawn) = mode.drawn.get(&piece) {
                let radius = if piece == Piece::Bar { 14.0 } else { 16.0 };
                layers.push((drawn.buffer.clone(), area.loc, area, radius));
            }
        }
        layers
    }

    fn panel_symbol(&self, id: &str) -> Symbol {
        let application =
            matches!(id, "terminal" | "files" | "monitor" | "settings") || id.ends_with(".desktop");
        if application {
            Symbol::Theme(self.launcher_icon(id))
        } else {
            item_icon(id)
        }
    }

    fn ghost_layer(&mut self) -> Option<(Sprite, Point<i32, Logical>)> {
        let mode = self.shell.edit.as_ref()?;
        let drag = mode.drag.as_ref().filter(|drag| drag.moved)?;
        let (name, icon) = match drag.source {
            Source::New(index) => {
                let entry = mode.listed.get(index)?;
                (entry.name.clone(), entry.icon.clone())
            }
            Source::Item(panel, index) => {
                let id = self.shell.panels.get(panel)?.items.get(index)?;
                (item_name(id), self.panel_symbol(id))
            }
            Source::Panel(_) | Source::Thickness(_) => return None,
        };
        let at = drag.position.to_i32_round::<i32>() - Point::from((GHOST / 2, GHOST / 2));
        let buffer = self.shell.art.cached(
            format!("ghost-{name}-{icon:?}"),
            (GHOST, GHOST),
            |canvas, font, icons| {
                canvas.rounded((0, 0, GHOST, GHOST), 11, soft());
                if !canvas.symbol(icons, &icon, (6, 6), 32, text())
                    && let Some(font) = font
                {
                    let initial: String = name.chars().take(1).collect();
                    let x = (GHOST - theme::raw_width(Some(font), &initial)) / 2;
                    canvas.raw(font, &initial, (x, GHOST / 2 + 5), GHOST, text());
                }
            },
        );
        Some((buffer, at))
    }

    fn marker_layer(&mut self) -> Option<(Sprite, Rectangle<i32, Logical>)> {
        let mode = self.shell.edit.as_ref()?;
        let drag = mode.drag.as_ref().filter(|drag| drag.moved)?;
        let accepts = match drag.source {
            Source::Item(..) => true,
            Source::New(index) => !mode.listed.get(index)?.id.starts_with(WIDGET),
            Source::Panel(_) | Source::Thickness(_) => false,
        };
        let (panel, index) = accepts.then(|| self.drop_target(drag.position)).flatten()?;
        let (spec, area) = self.panel_frame(panel)?;
        let cells = self.cells(&spec, area);
        let along = |cell: Rectangle<i32, Logical>| {
            if spec.vertical() {
                (cell.loc.y, cell.size.h)
            } else {
                (cell.loc.x, cell.size.w)
            }
        };
        let at = match cells.iter().find(|cell| cell.index >= index) {
            Some(cell) => along(cell.area).0 - 3,
            None => cells.last().map_or(along(area).0 + 4, |cell| {
                let (start, length) = along(cell.area);
                start + length + 1
            }),
        };
        let marker: Rectangle<i32, Logical> = if spec.vertical() {
            Rectangle::new((area.loc.x + 3, at).into(), (area.size.w - 6, 3).into())
        } else {
            Rectangle::new((at, area.loc.y + 3).into(), (3, area.size.h - 6).into())
        };
        let size = (marker.size.w, marker.size.h);
        let buffer = self.shell.art.cached(
            format!("drop-{size:?}-{:?}", accent()),
            size,
            |canvas, _, _| canvas.rounded((0, 0, size.0, size.1), 1, accent()),
        );
        Some((buffer, marker))
    }
}
