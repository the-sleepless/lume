use crate::shell::development::icon_color;
use crate::shell::pointer::clickable;
use smithay::input::pointer::CursorIcon;
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use crate::shell::theme::Sprite;
use smithay::{
    desktop::Window,
    utils::{Logical, Point, Rectangle, Size},
};

use crate::{
    core::{layout::GAP, render},
    services::audio::{self, Action},
    services::panels::{self, BOTTOM, LEFT, SPACER, Spec, TOP},
    services::status::Status,
    services::tray::{self, Command as TrayCommand},
    shell::context::Target,
    shell::decor::title_and_app,
    shell::edit::item_icon,
    shell::flyout::Kind,
    shell::icons::Icons,
    shell::prefs::page,
    shell::preview::Preview,
    shell::theme::{self, Canvas, Font, accent, dim, soft, text},
    state::Lume,
};

/// Before the first item and after the last, and beside a dock's icons.
const PADDING: i32 = 9;
const INSET: i32 = 6;
const STATUS: i32 = 28;
const CLOCK: i32 = 200;
/// Room for the mark of the current desktop, and of the others.
const HERE: i32 = 26;
const ELSEWHERE: i32 = 14;
/// How far the glow of a mark spreads.
const GLOW: i32 = 7;
const SPACER_HANDLE: i32 = 16;
const DRAG_THRESHOLD: f64 = 8.0;
/// How long the pointer stays at the edge before a hidden panel comes. One that
/// only overshoots a button there must not get a panel under its click.
const DWELL: Duration = Duration::from_millis(180);
/// How near the edge the pointer has to be to open a hidden panel.
const TRIGGER: f64 = 2.0;
/// How near it has to be for the edge to light up, announcing the panel.
const NEAR: f64 = 24.0;
/// How far the light reaches into the screen.
const LIGHT: i32 = 26;

type Layer = (Sprite, Point<i32, Logical>, f32);

/// The strength of the light with the pointer this far from the edge.
fn glow(distance: f64) -> f32 {
    ((NEAR - distance) / (NEAR - TRIGGER)).clamp(0.0, 1.0) as f32
}

#[derive(Clone)]
struct Entry {
    index: usize,
    id: String,
    /// The application of a group of windows.
    app: String,
    window: Option<Window>,
    windows: Vec<Window>,
    tray: Option<tray::Item>,
    desktop: Option<usize>,
}

fn is_dialog_helper(app: &str) -> bool {
    app.ends_with("kdialog") || app.starts_with("org.freedesktop.impl.portal")
}

pub struct Cell {
    pub windows: Vec<Window>,
    pub index: usize,
    pub id: String,
    app: String,
    pub window: Option<Window>,
    pub tray: Option<tray::Item>,
    pub desktop: Option<usize>,
    pub area: Rectangle<i32, Logical>,
}

/// A panel part way in or out: where it is now and where it rests.
pub type SlidingPanel = (Spec, Rectangle<i32, Logical>, Rectangle<i32, Logical>);

impl Cell {
    pub fn key(&self) -> String {
        match &self.window {
            Some(_) => format!("tasks:{}", self.app),
            None => self.id.clone(),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Spot {
    pub panel: u32,
    pub index: usize,
    pub window: usize,
}

impl PartialEq for Spot {
    fn eq(&self, other: &Self) -> bool {
        (self.panel, self.index, self.window) == (other.panel, other.index, other.window)
    }
}

pub struct Drag {
    panel: u32,
    from: usize,
    origin: Point<f64, Logical>,
    moved: bool,
}

pub struct Panels {
    pub list: Vec<Spec>,
    pub revealed: HashSet<u32>,
    /// Hidden panels with the pointer at their edge, and since when.
    waiting: HashMap<u32, Instant>,
    /// The light at the edge of hidden panels: how strong it is and should be.
    glow: HashMap<u32, (f32, f32)>,
    slide: HashMap<u32, f32>,
    pub hover: Option<Spot>,
    pub lifts: HashMap<(u32, usize, usize), f32>,
    pub drag: Option<Drag>,
    pub fitting: bool,
    pub preview: Option<Preview>,
    pub menu_from: Option<u32>,
    pub tray_menu: Option<(String, u32, Point<i32, Logical>)>,
}

impl Panels {
    pub fn new() -> Self {
        Self {
            list: panels::load(),
            revealed: HashSet::new(),
            waiting: HashMap::new(),
            glow: HashMap::new(),
            slide: HashMap::new(),
            hover: None,
            lifts: HashMap::new(),
            drag: None,
            fitting: false,
            preview: None,
            menu_from: None,
            tray_menu: None,
        }
    }

    pub fn dragged(&self) -> Option<(u32, usize)> {
        self.drag
            .as_ref()
            .filter(|drag| drag.moved)
            .map(|drag| (drag.panel, drag.from))
    }

    pub fn get(&self, id: u32) -> Option<&Spec> {
        self.list.iter().find(|panel| panel.id == id)
    }

    pub fn save(&self) {
        panels::save(&self.list);
    }

    pub fn home(&self) -> Option<u32> {
        self.list
            .iter()
            .find(|panel| panel.items.iter().any(|item| item == "tasks"))
            .or(self.list.last())
            .map(|panel| panel.id)
    }
}

fn margin(spec: &Spec) -> i32 {
    if spec.floating == 1 { GAP } else { 0 }
}

pub fn depth(spec: &Spec) -> i32 {
    spec.thickness as i32 + margin(spec)
}

fn cell_size(spec: &Spec) -> i32 {
    (spec.thickness as i32 - INSET * 2).max(20)
}

fn is_launcher(id: &str) -> bool {
    matches!(id, "terminal" | "files" | "monitor" | "settings" | "tasks")
        || id.ends_with(".desktop")
}

fn arrows(canvas: &mut Canvas, (width, height): (i32, i32), vertical: bool) {
    let (middle, center) = (width as f32 / 2.0, height as f32 / 2.0);
    let reach = (if vertical { height } else { width } as f32 / 2.0 - 3.0).min(12.0);
    let point = |along: f32, across: f32| {
        if vertical {
            (middle + across, center + along)
        } else {
            (middle + along, center + across)
        }
    };
    canvas.line(point(-reach, 0.0), point(reach, 0.0), text());
    for side in [-1.0, 1.0] {
        for across in [-4.0, 4.0] {
            canvas.line(
                point(side * reach, 0.0),
                point(side * (reach - 4.0), across),
                text(),
            );
        }
    }
}

/// The glass of a docked panel passes the border of the screen, so that its
/// outline shows only towards the desktop.
pub fn backing(spec: &Spec, area: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
    const PAST: i32 = 2;
    if spec.floating == 1 {
        return area;
    }
    let start = match spec.edge {
        TOP | LEFT => (PAST, PAST),
        BOTTOM => (PAST, 0),
        _ => (0, PAST),
    };
    let more = if spec.vertical() {
        (PAST, PAST * 2)
    } else {
        (PAST * 2, PAST)
    };
    Rectangle::new(area.loc - Point::from(start), area.size + Size::from(more))
}

fn retreat(edge: usize, distance: i32) -> Point<i32, Logical> {
    match edge {
        TOP => (0, -distance),
        BOTTOM => (0, distance),
        LEFT => (-distance, 0),
        _ => (distance, 0),
    }
    .into()
}

/// The icon of a program in a cell of the dock.
fn picture(cell: i32) -> i32 {
    cell * 5 / 6
}

fn extent(spec: &Spec, id: &str, here: bool) -> i32 {
    let thickness = spec.thickness as i32;
    match id {
        SPACER => 0,
        "clock" if !spec.vertical() => CLOCK,
        "clock" => thickness.max(40),
        "menu" if !spec.vertical() && thickness < 40 => STATUS.min(thickness + 4),
        "network" | "battery" | "clipboard" | "notifications" | "volume" | "power"
        | "microphone" | "assistant" | "tray" => STATUS.min(thickness + 4),
        "desktops" => if here { HERE } else { ELSEWHERE }.min(thickness),
        _ => cell_size(spec),
    }
}

impl Lume {
    /// Whether some panel shows the system's icons.
    pub fn has_tray(&self) -> bool {
        self.shell
            .panels
            .list
            .iter()
            .any(|spec| spec.items.iter().any(|item| item == "tray"))
    }

    pub fn output_area(&self, name: &str) -> Option<Rectangle<i32, Logical>> {
        self.space
            .outputs()
            .find(|output| output.name() == name)
            .and_then(|output| self.space.output_geometry(output))
            .or_else(|| self.screen())
    }

    fn item_runs(&self, item: &str, window: &Window) -> bool {
        if self.owns_settings(window) {
            return item == "settings" || item == crate::services::apps::SETTINGS_APP;
        }
        let app = title_and_app(window).1.to_lowercase();
        if app.is_empty() {
            return false;
        }
        match item {
            "files" => app == "org.kde.dolphin",
            "monitor" => app == "org.kde.plasma-systemmonitor",
            "terminal" => {
                // Only a terminal's window is worth looking for the chosen one.
                let name = app.rsplit('.').next().unwrap_or_default();
                let known = crate::services::settings::TERMINAL
                    .options
                    .iter()
                    .any(|option| option.eq_ignore_ascii_case(name));
                (known || self.terminal.as_deref() == Some(name)) && name == self.terminal()
            }
            item if item.ends_with(".desktop") => {
                self.shell.menu.id_for(&app).as_deref() == Some(item)
            }
            _ => false,
        }
    }

    /// The application an item of a panel opens, without `.desktop`.
    pub fn app_of_item(&self, item: &str) -> Option<String> {
        Some(match item {
            "files" => "org.kde.dolphin".to_string(),
            "monitor" => "org.kde.plasma-systemmonitor".to_string(),
            "settings" => crate::services::apps::SETTINGS_APP
                .trim_end_matches(".desktop")
                .to_string(),
            "terminal" => {
                let terminal = self.terminal();
                let known = self.shell.menu.id_for(&terminal);
                known.map_or(terminal, |id| id.trim_end_matches(".desktop").to_string())
            }
            item => item.strip_suffix(".desktop")?.to_string(),
        })
    }

    /// The item that already opens this application in some panel.
    pub fn pinned_as(&self, id: &str) -> Option<String> {
        let app = id.trim_end_matches(".desktop");
        let mut items = self.shell.panels.list.iter().flat_map(|panel| &panel.items);
        items
            .find(|item| self.app_of_item(item).as_deref() == Some(app))
            .cloned()
    }

    /// The windows of the application this item opens, on every desktop.
    pub fn windows_of_item(&self, item: &str) -> Vec<Window> {
        self.windows
            .open
            .iter()
            .filter(|window| self.item_runs(item, window))
            .cloned()
            .collect()
    }

    fn pinned_somewhere(&self, window: &Window) -> bool {
        self.shell
            .panels
            .list
            .iter()
            .flat_map(|panel| &panel.items)
            .any(|item| self.item_runs(item, window))
    }

    fn task_groups(&self) -> Vec<(String, Vec<Window>)> {
        let mut groups: Vec<(String, Vec<Window>)> = Vec::new();
        for window in &self.windows.open {
            if self.desktop_of(window) != self.windows.current
                || self.pinned_somewhere(window)
                || is_dialog_helper(&title_and_app(window).1)
            {
                continue;
            }
            // The same application may name itself differently on X11.
            let app = title_and_app(window).1;
            let app = self.shell.menu.id_for(&app).unwrap_or(app);
            match groups
                .iter_mut()
                .find(|(other, _)| !app.is_empty() && *other == app)
            {
                Some((_, list)) => list.push(window.clone()),
                None => groups.push((app, vec![window.clone()])),
            }
        }
        groups
    }

    /// The windows that share the dock icon of this one.
    pub fn group_of(&self, window: &Window) -> Vec<Window> {
        self.task_groups()
            .into_iter()
            .map(|(_, windows)| windows)
            .find(|windows| windows.contains(window))
            .unwrap_or_default()
    }

    fn entries(&self, spec: &Spec) -> Vec<Entry> {
        let editing = self.editing().is_some();
        let battery = self.services.monitor.has_battery();
        let copied =
            crate::services::settings::HISTORY.get() != 0 && !self.clipboard.history.is_empty();
        let recording = audio::read().0.recording;
        let mut entries = Vec::new();
        for (index, id) in spec.items.iter().enumerate() {
            let plain = Entry {
                index,
                id: id.clone(),
                app: String::new(),
                window: None,
                windows: Vec::new(),
                tray: None,
                desktop: None,
            };
            let placeholder = plain.clone();
            let before = entries.len();
            match id.as_str() {
                "desktops" if self.desktop_count() < 2 => {}
                "clipboard" if !copied => {}
                "desktops" => entries.extend((0..self.desktop_count()).map(|desktop| Entry {
                    desktop: Some(desktop),
                    ..plain.clone()
                })),
                "tasks" => {
                    let focused = self.focused_window();
                    entries.extend(self.task_groups().into_iter().map(|(app, windows)| {
                        Entry {
                            app,
                            window: windows
                                .iter()
                                .find(|window| Some(*window) == focused.as_ref())
                                .or(windows.first())
                                .cloned(),
                            windows,
                            ..plain.clone()
                        }
                    }));
                }
                "tray" => {
                    entries.extend(self.services.tray.items().into_iter().map(|item| Entry {
                        tray: Some(item),
                        ..plain.clone()
                    }));
                    entries.extend(
                        panels::SYSTEM_ICONS
                            .iter()
                            .filter(|(icon, shown)| {
                                shown.get() == 1
                                    && match *icon {
                                        "battery" => battery,
                                        "clipboard" => copied,
                                        "microphone" => recording,
                                        _ => true,
                                    }
                            })
                            .map(|(icon, _)| Entry {
                                id: (*icon).to_string(),
                                ..plain.clone()
                            }),
                    );
                    // Not among the icons above: it cannot be hidden.
                    if self.services.development.serving() {
                        entries.push(Entry {
                            id: "assistant".to_string(),
                            ..plain.clone()
                        });
                    }
                }
                app if app.ends_with(".desktop") && !self.shell.menu.has(app) => {}
                item if is_launcher(item) => entries.push(Entry {
                    windows: self.windows_of_item(item),
                    ..plain
                }),
                _ => entries.push(plain),
            }
            if editing && entries.len() == before {
                entries.push(placeholder);
            }
        }
        entries
    }

    fn content(&self, spec: &Spec, entries: &[Entry]) -> i32 {
        let lengths: Vec<i32> = entries
            .iter()
            .filter(|entry| entry.id != SPACER || self.editing().is_some())
            .map(|entry| match entry.id.as_str() {
                SPACER => SPACER_HANDLE,
                id => extent(spec, id, entry.desktop == Some(self.windows.current)),
            })
            .collect();
        let count = lengths.len() as i32;
        lengths.iter().sum::<i32>() + spec.spacing as i32 * (count - 1).max(0) + PADDING * 2
    }

    pub fn panels_docked(&self) -> bool {
        self.shell.panels.fitting
            || self.windows.open.iter().any(|window| {
                self.desktop_of(window) == self.windows.current
                    && crate::core::xwayland::surface_of(window)
                        .is_some_and(|surface| self.is_maximized(&surface))
                    && !self
                        .windows
                        .minimized
                        .iter()
                        .any(|(other, ..)| other == window)
            })
    }

    fn frames(&self) -> Vec<(Spec, Rectangle<i32, Logical>)> {
        let mut frames = Vec::new();
        let mut used: HashMap<(i32, i32, usize), i32> = HashMap::new();
        let ordered = self
            .shell
            .panels
            .list
            .iter()
            .filter(|spec| !spec.vertical())
            .chain(self.shell.panels.list.iter().filter(|spec| spec.vertical()));
        let docked = self.panels_docked();
        for spec in ordered {
            let mut settled = spec.clone();
            if docked && settled.floating == 1 {
                settled.floating = 0;
            }
            let spec = &settled;
            let Some(screen) = self.output_area(&spec.monitor) else {
                continue;
            };
            let origin = (screen.loc.x, screen.loc.y);
            let taken = |edge: usize, used: &HashMap<(i32, i32, usize), i32>| {
                used.get(&(origin.0, origin.1, edge)).copied().unwrap_or(0)
            };
            let margin = margin(spec);
            let thickness = spec.thickness as i32;
            let (before, after) = if spec.vertical() {
                (taken(TOP, &used), taken(BOTTOM, &used))
            } else {
                (0, 0)
            };
            let full = if spec.vertical() {
                screen.size.h
            } else {
                screen.size.w
            };
            let room = (full - before - after - margin * 2).max(thickness);
            let content = self.content(spec, &self.entries(spec));
            let length = match spec.length {
                0 => content,
                1 => room,
                _ => content.max(room * spec.width as i32 / 100),
            }
            .min(room);
            let along = before
                + margin
                + match spec.align {
                    0 => 0,
                    1 => (room - length) / 2,
                    _ => room - length,
                };
            let offset = taken(spec.edge, &used) + margin;
            let (x, y, width, height) = match spec.edge {
                TOP => (along, offset, length, thickness),
                BOTTOM => (along, screen.size.h - offset - thickness, length, thickness),
                LEFT => (offset, along, thickness, length),
                _ => (screen.size.w - offset - thickness, along, thickness, length),
            };
            *used.entry((origin.0, origin.1, spec.edge)).or_default() += depth(spec);
            let area = Rectangle::new(
                (screen.loc.x + x, screen.loc.y + y).into(),
                (width, height).into(),
            );
            frames.push((spec.clone(), area));
        }
        frames
    }

    /// Something this panel opened is still on screen, so it cannot leave.
    fn holds_open(&self, panel: u32) -> bool {
        let shell = &self.shell;
        (shell.menu.open && shell.panels.menu_from == Some(panel))
            || shell.context.as_ref().and_then(|context| context.panel) == Some(panel)
            || shell.flyout.as_ref().and_then(|flyout| flyout.from) == Some(panel)
            || shell.panels.preview.as_ref().and_then(Preview::over) == Some(panel)
            || shell.panels.drag.as_ref().map(|drag| drag.panel) == Some(panel)
    }

    /// The open menu brings every panel of its monitor, not only the one it came from.
    fn menu_over(&self, spec: &Spec) -> bool {
        if !self.shell.menu.open {
            return false;
        }
        let from = self.shell.panels.menu_from;
        let source = self
            .shell
            .panels
            .list
            .iter()
            .find(|source| Some(source.id) == from);
        source.is_some_and(|source| {
            self.output_area(&source.monitor) == self.output_area(&spec.monitor)
        })
    }

    fn hidden(&self, spec: &Spec, area: Rectangle<i32, Logical>) -> bool {
        let covered = self
            .output_area(&spec.monitor)
            .is_some_and(|screen| self.covered(screen));
        let visibility = if covered { 1 } else { spec.visibility };
        // Over a full-screen window the pointer brings no panel.
        let pointed = !covered && self.shell.panels.revealed.contains(&spec.id);
        let revealed = pointed || self.menu_over(spec) || self.holds_open(spec.id);
        self.tucked_away(visibility, revealed, area)
    }

    pub fn visible_panels(&self) -> Vec<(Spec, Rectangle<i32, Logical>)> {
        self.frames()
            .into_iter()
            .filter(|(spec, area)| !self.hidden(spec, *area))
            .collect()
    }

    pub fn advance_panels(&mut self, travel: f32) {
        let panels = &mut self.shell.panels;
        panels.waiting.retain(|id, since| {
            let arrived = since.elapsed() >= DWELL;
            if arrived {
                panels.revealed.insert(*id);
            }
            crate::core::wake::wake();
            !arrived
        });
        let quiet = self.shell.overview.open || self.shell.lock.is_some();
        self.shell.panels.glow.retain(|_, (shown, target)| {
            if quiet {
                *target = 0.0;
            }
            *shown = render::approach(*shown, *target, travel);
            if shown != target {
                crate::core::wake::wake();
            }
            *shown > 0.0 || *target > 0.0
        });
        for (spec, area) in self.frames() {
            let target = if self.hidden(&spec, area) { 1.0 } else { 0.0 };
            let slide = self.shell.panels.slide.entry(spec.id).or_insert(target);
            *slide = render::approach(*slide, target, travel);
            if *slide != target {
                crate::core::wake::wake();
            }
        }
    }

    pub fn sliding_panels(&self) -> Vec<SlidingPanel> {
        self.frames()
            .into_iter()
            .filter_map(|(spec, rest)| {
                let slide = self
                    .shell
                    .panels
                    .slide
                    .get(&spec.id)
                    .copied()
                    .unwrap_or(0.0);
                if slide >= 1.0 {
                    return None;
                }
                let gap = if spec.floating == 1 { GAP } else { 0 };
                // Without animations `ease` is always at the end.
                let gone = if slide > 0.0 {
                    render::ease(slide)
                } else {
                    0.0
                };
                let distance = (gone * (depth(&spec) + gap + 2) as f32) as i32;
                let mut area = rest;
                area.loc += retreat(spec.edge, distance);
                Some((spec, rest, area))
            })
            .collect()
    }

    pub fn panel_frame(&self, id: u32) -> Option<(Spec, Rectangle<i32, Logical>)> {
        self.frames().into_iter().find(|(spec, _)| spec.id == id)
    }

    pub fn cells(&self, spec: &Spec, area: Rectangle<i32, Logical>) -> Vec<Cell> {
        let entries = self.entries(spec);
        let vertical = spec.vertical();
        let length = if vertical { area.size.h } else { area.size.w };
        let spacers = entries.iter().filter(|entry| entry.id == SPACER).count() as i32;
        let slack = (length - self.content(spec, &entries)).max(0);
        let share = if spacers > 0 { slack / spacers } else { 0 };
        let mut at = PADDING
            + if spacers > 0 {
                0
            } else {
                match spec.align {
                    0 => 0,
                    1 => slack / 2,
                    _ => slack,
                }
            };
        let mut cells: Vec<Cell> = Vec::new();
        for Entry {
            index,
            id,
            app,
            window,
            windows,
            tray,
            desktop,
        } in entries
        {
            if id == SPACER && self.editing().is_none() {
                at += share;
                continue;
            }
            let size = match id.as_str() {
                SPACER => SPACER_HANDLE + share,
                id => extent(spec, id, desktop == Some(self.windows.current)),
            };
            let across = match id.as_str() {
                // As a tile, the menu button lines up with the launchers beside it.
                "menu" if is_tile(spec, &id) => cell_size(spec),
                "menu" | "clock" | "network" | "battery" | "clipboard" | "notifications"
                | "volume" | "power" | "microphone" | "assistant" | "tray" | "desktops"
                | SPACER => spec.thickness as i32 - 6,
                _ => cell_size(spec),
            };
            let inset = (spec.thickness as i32 - across) / 2;
            let (location, size): (Point<i32, Logical>, Size<i32, Logical>) = if vertical {
                (
                    (area.loc.x + inset, area.loc.y + at).into(),
                    (across, size).into(),
                )
            } else {
                (
                    (area.loc.x + at, area.loc.y + inset).into(),
                    (size, across).into(),
                )
            };
            cells.push(Cell {
                index,
                id,
                app,
                window,
                windows,
                tray,
                desktop,
                area: Rectangle::new(location, size),
            });
            at += if vertical { size.h } else { size.w } + spec.spacing as i32;
        }
        center_clock(spec, area, &mut cells);
        cells
    }

    pub fn panel_under(&self, position: Point<f64, Logical>) -> Option<u32> {
        self.visible_panels()
            .iter()
            .find(|(_, area)| area.to_f64().contains(position))
            .map(|(spec, _)| spec.id)
    }

    pub fn over_panel(&self, position: Point<f64, Logical>) -> bool {
        self.panel_under(position).is_some()
    }

    pub fn spot_at(&self, position: Point<f64, Logical>) -> Option<(Spot, Cell)> {
        let (spec, area) = self
            .visible_panels()
            .into_iter()
            .find(|(_, area)| area.to_f64().contains(position))?;
        for (window, cell) in self.cells(&spec, area).into_iter().enumerate() {
            if cell.area.to_f64().contains(position) {
                let spot = Spot {
                    panel: spec.id,
                    index: cell.index,
                    window,
                };
                return Some((spot, cell));
            }
        }
        None
    }

    pub fn panel_cursor(&self, position: Point<f64, Logical>) -> Option<CursorIcon> {
        if !self.over_panel(position) {
            return None;
        }
        Some(clickable(
            self.spot_at(position)
                .is_some_and(|(_, cell)| cell.id != SPACER),
        ))
    }

    pub fn reveal_panels(&mut self, position: Point<f64, Logical>) {
        for (spec, area) in self.frames() {
            let Some(screen) = self.output_area(&spec.monitor) else {
                continue;
            };
            let (distance, along, start, end) = match spec.edge {
                TOP => (
                    position.y - screen.loc.y as f64,
                    position.x,
                    area.loc.x,
                    area.loc.x + area.size.w,
                ),
                BOTTOM => (
                    (screen.loc.y + screen.size.h) as f64 - position.y,
                    position.x,
                    area.loc.x,
                    area.loc.x + area.size.w,
                ),
                LEFT => (
                    position.x - screen.loc.x as f64,
                    position.y,
                    area.loc.y,
                    area.loc.y + area.size.h,
                ),
                _ => (
                    (screen.loc.x + screen.size.w) as f64 - position.x,
                    position.y,
                    area.loc.y,
                    area.loc.y + area.size.h,
                ),
            };
            let beside =
                |slack: i32| along < (start - slack) as f64 || along >= (end + slack) as f64;
            let hidden = self.hidden(&spec, area);
            let covered = self.covered(screen);
            let strength = if hidden && !covered && !beside(0) {
                glow(distance)
            } else {
                0.0
            };
            let lights = &mut self.shell.panels.glow;
            if strength > 0.0 || lights.contains_key(&spec.id) {
                lights.entry(spec.id).or_default().1 = strength;
                crate::core::wake::wake();
            }
            if covered {
                self.shell.panels.waiting.remove(&spec.id);
                self.shell.panels.revealed.remove(&spec.id);
                continue;
            }
            let at_edge = distance <= TRIGGER && !beside(0);
            if !at_edge {
                self.shell.panels.waiting.remove(&spec.id);
            }
            if at_edge {
                if hidden {
                    let waiting = &mut self.shell.panels.waiting;
                    waiting.entry(spec.id).or_insert_with(Instant::now);
                } else {
                    self.shell.panels.revealed.insert(spec.id);
                }
            } else if distance > (depth(&spec) + 4) as f64 || beside(depth(&spec)) {
                self.shell.panels.revealed.remove(&spec.id);
            }
        }
    }

    /// The light at the edges the pointer is close to.
    pub fn glow_layers(&mut self, origin: Point<i32, Logical>) -> Vec<Layer> {
        if self.shell.panels.glow.is_empty() {
            return Vec::new();
        }
        let mut layers = Vec::new();
        for (spec, area) in self.frames() {
            let Some(&(shown, _)) = self.shell.panels.glow.get(&spec.id) else {
                continue;
            };
            let Some(screen) = self.output_area(&spec.monitor) else {
                continue;
            };
            if shown <= 0.0 || screen.loc != origin {
                continue;
            }
            let far = screen.loc + Point::from((screen.size.w - LIGHT, screen.size.h - LIGHT));
            let (location, size) = match spec.edge {
                TOP => ((area.loc.x, screen.loc.y), (area.size.w, LIGHT)),
                BOTTOM => ((area.loc.x, far.y), (area.size.w, LIGHT)),
                LEFT => ((screen.loc.x, area.loc.y), (LIGHT, area.size.h)),
                _ => ((far.x, area.loc.y), (LIGHT, area.size.h)),
            };
            let edge = spec.edge;
            let color = accent();
            let picture = self.shell.art.cached(
                format!("edge-{edge}-{size:?}-{color:?}"),
                size,
                |canvas, _, _| {
                    canvas.shine(color, |across, down| match edge {
                        TOP => (across, down),
                        BOTTOM => (across, 1.0 - down),
                        LEFT => (down, across),
                        _ => (down, 1.0 - across),
                    });
                },
            );
            layers.push((picture, location.into(), shown));
        }
        layers
    }

    /// The panel the menu opens from when a key asks for it: a bottom one if any.
    pub fn keyboard_menu_panel(&self) -> Option<u32> {
        self.frames()
            .iter()
            .filter(|(spec, area)| self.cells(spec, *area).iter().any(|c| c.id == "menu"))
            .min_by_key(|(spec, _)| spec.edge != BOTTOM)
            .map(|(spec, _)| spec.id)
    }

    pub fn anchor_of(&self, item: &str, panel: Option<u32>) -> Option<(u32, Point<i32, Logical>)> {
        let frames = self.frames();
        let preferred = frames
            .iter()
            .filter(|(spec, _)| panel.is_none_or(|id| spec.id == id));
        for (spec, area) in preferred {
            let inside = |cell: &Cell| {
                item == "tray" && spec.items.get(cell.index).is_some_and(|id| id == item)
            };
            let found = self
                .cells(spec, *area)
                .into_iter()
                .find(|cell| cell.id == item || inside(cell));
            if let Some(cell) = found {
                let center =
                    cell.area.loc + Point::from((cell.area.size.w / 2, cell.area.size.h / 2));
                return Some((spec.id, center));
            }
        }
        None
    }

    pub fn beside(
        &self,
        id: Option<u32>,
        center: Option<Point<i32, Logical>>,
        size: Size<i32, Logical>,
    ) -> Point<i32, Logical> {
        let frame = id.and_then(|id| self.panel_frame(id));
        let screen = frame
            .as_ref()
            .and_then(|(spec, _)| self.output_area(&spec.monitor))
            .or_else(|| self.screen())
            .unwrap_or_default();
        let middle = screen.loc + Point::from((screen.size.w / 2, screen.size.h / 2));
        let center = center.unwrap_or(middle);
        let mut location: Point<i32, Logical> =
            Point::from((center.x - size.w / 2, center.y - size.h / 2));
        if let Some((spec, area)) = frame {
            match spec.edge {
                TOP => location.y = area.loc.y + area.size.h + 4,
                BOTTOM => location.y = area.loc.y - size.h - 4,
                LEFT => location.x = area.loc.x + area.size.w + 4,
                _ => location.x = area.loc.x - size.w - 4,
            }
        }
        let limit = |value: i32, start: i32, length: i32, size: i32| {
            value.min(start + length - size - 4).max(start + 4)
        };
        Point::from((
            limit(location.x, screen.loc.x, screen.size.w, size.w),
            limit(location.y, screen.loc.y, screen.size.h, size.h),
        ))
    }

    pub fn task_target(&self, window: &Window) -> Option<Point<i32, Logical>> {
        self.visible_panels().into_iter().find_map(|(spec, area)| {
            self.cells(&spec, area)
                .into_iter()
                .find(|cell| cell.windows.contains(window))
                .map(|cell| {
                    cell.area.loc + Point::from((cell.area.size.w / 2, cell.area.size.h / 2))
                })
        })
    }

    fn activate_cell(&mut self, panel: u32, cell: Cell, position: Point<f64, Logical>) {
        if let Some(desktop) = cell.desktop {
            self.close_flyout();
            self.switch_desktop(desktop);
            return;
        }
        if cell.windows.len() > 1 {
            self.shell.menu.open = false;
            self.close_flyout();
            self.show_preview(panel, cell.key());
            return;
        }
        if let Some(window) = cell.windows.into_iter().next() {
            self.shell.menu.open = false;
            self.close_flyout();
            self.shell.panels.preview = None;
            self.activate(window);
            return;
        }
        if let Some(item) = cell.tray {
            self.close_flyout();
            // An item that refuses activation answers with its menu.
            self.shell.panels.tray_menu = Some((item.key.clone(), panel, position.to_i32_round()));
            self.services.tray.send(TrayCommand::Activate(item.key));
            return;
        }
        if cell.id == "menu" {
            self.close_flyout();
            self.shell.panels.menu_from = Some(panel);
            self.shell.menu.toggle();
            return;
        }
        self.shell.menu.open = false;
        match cell.id.as_str() {
            "terminal" => {
                self.close_flyout();
                if let Err(error) = self.spawn_terminal() {
                    eprintln!("failed to open the terminal: {error}");
                }
            }
            "files" => {
                self.close_flyout();
                self.open_files();
            }
            "monitor" => {
                self.close_flyout();
                self.open_monitor();
            }
            "settings" => self.open_settings(),
            "clock" => self.toggle_flyout(Kind::Calendar, Some(panel)),
            "power" => self.toggle_flyout(Kind::Power, Some(panel)),
            "clipboard" => self.toggle_flyout(Kind::Clipboard, Some(panel)),
            "notifications" => self.toggle_flyout(Kind::Notifications, Some(panel)),
            "assistant" => self.toggle_flyout(Kind::Assistants, Some(panel)),
            "battery" => self.open_page(page::POWER),
            "network" => self.open_page(page::NETWORK),
            "microphone" => {
                self.close_flyout();
                audio::set(Action::MuteMicrophones(
                    !audio::read().0.microphones_muted(),
                ));
            }
            "volume" => {
                self.close_flyout();
                audio::set(Action::ToggleMute(audio::Target::Speaker));
            }
            app => {
                self.close_flyout();
                self.launch_app(app.trim_end_matches(".desktop"));
            }
        }
    }

    pub fn press_panel(&mut self, position: Point<f64, Logical>) {
        let Some((spot, cell)) = self.spot_at(position) else {
            return;
        };
        if is_launcher(&cell.id) && cell.window.is_none() {
            self.shell.panels.drag = Some(Drag {
                panel: spot.panel,
                from: spot.index,
                origin: position,
                moved: false,
            });
        } else {
            self.activate_cell(spot.panel, cell, position);
        }
    }

    pub fn drag_panel(&mut self, position: Point<f64, Logical>) {
        if self.shell.panels.drag.is_none() {
            return;
        }
        let target = self.spot_at(position).map(|(spot, _)| spot);
        let Some(drag) = &mut self.shell.panels.drag else {
            return;
        };
        let offset = position - drag.origin;
        drag.moved |= offset.x.abs().max(offset.y.abs()) > DRAG_THRESHOLD;
        let Some(target) = target.filter(|target| drag.moved && target.panel == drag.panel) else {
            return;
        };
        let Some(spec) = self
            .shell
            .panels
            .list
            .iter_mut()
            .find(|p| p.id == drag.panel)
        else {
            return;
        };
        if target.index != drag.from
            && target.index < spec.items.len()
            && drag.from < spec.items.len()
        {
            let item = spec.items.remove(drag.from);
            spec.items.insert(target.index, item);
            drag.from = target.index;
        }
    }

    pub fn release_panel(&mut self, position: Point<f64, Logical>) {
        let Some(drag) = self.shell.panels.drag.take() else {
            return;
        };
        if drag.moved {
            self.shell.panels.save();
        } else if let Some((spot, cell)) = self.spot_at(position) {
            self.activate_cell(spot.panel, cell, position);
        }
    }

    pub fn context_panel(&mut self, position: Point<f64, Logical>) {
        let Some(panel) = self.panel_under(position) else {
            return;
        };
        let target = match self.spot_at(position) {
            Some((
                _,
                Cell {
                    window: Some(window),
                    ..
                },
            )) => Target::Window(window),
            Some((
                _,
                Cell {
                    tray: Some(item), ..
                },
            )) => {
                let point = position.to_i32_round();
                self.shell.panels.tray_menu = Some((item.key.clone(), panel, point));
                self.services.tray.send(TrayCommand::Menu(item.key));
                return;
            }
            Some((spot, cell)) if cell.id == "volume" => Target::Volume(panel, spot.index),
            Some((spot, _)) => Target::Item(panel, spot.index),
            None => Target::Panel(panel),
        };
        let center = position.to_i32_round();
        self.open_context_beside(target, panel, center);
    }

    pub fn scroll_volume(&mut self, amount: f64) {
        if amount != 0.0 {
            let step = if amount < 0.0 { 5 } else { -5 };
            audio::set(Action::Step(audio::Target::Speaker, step));
        }
    }

    pub fn panel_radius(spec: &Spec) -> i32 {
        if spec.floating == 1 {
            (spec.thickness as i32 / 3).min(18)
        } else {
            0
        }
    }

    pub fn panel_layers(&mut self, spec: &Spec, area: Rectangle<i32, Logical>) -> Vec<Layer> {
        let mut layers = Vec::new();
        let status = self.services.monitor.read();
        if self
            .editing()
            .is_some_and(|state| state.panel == Some(spec.id))
        {
            let (width, height) = (area.size.w, area.size.h);
            let radius = Self::panel_radius(spec);
            let outline = self.shell.art.cached(
                format!("outline-{width}-{height}-{radius}"),
                (width, height),
                |canvas, _, _| canvas.ring((0, 0, width, height), radius, 2, accent()),
            );
            layers.push((outline, area.loc, 1.0));
        }
        let focus = self.focused_surface();
        let hover = self.shell.panels.hover;
        for (window, cell) in self.cells(spec, area).into_iter().enumerate() {
            let spot = Spot {
                panel: spec.id,
                index: cell.index,
                window,
            };
            let hovered = hover == Some(spot);
            let lift = self
                .shell
                .panels
                .lifts
                .get(&(spot.panel, spot.index, spot.window))
                .copied()
                .unwrap_or(0.0);
            let grow = if is_launcher(&cell.id) {
                (lift * 2.0).round() as i32
            } else {
                0
            };
            let location = cell.area.loc - Point::from((grow, grow));
            let mut cell = cell;
            let base = cell.area;
            let tile = if self.opened_from(spec.id, &cell.id) {
                1.0
            } else if is_tile(spec, &cell.id) {
                lift
            } else {
                0.0
            };
            cell.area = Rectangle::new(
                location,
                (base.size.w + grow * 2, base.size.h + grow * 2).into(),
            );
            if let Some(window) = &cell.window {
                let focused = cell.windows.iter().any(|window| {
                    crate::core::xwayland::surface_of(window).is_some_and(|s| Some(s) == focus)
                });
                let minimized = self.windows.minimized.iter().any(|(w, ..)| w == window);
                let alpha = if minimized { 0.5 } else { 1.0 };
                layers.push((self.window_icon(window, cell.area.size.w), location, alpha));
                layers.extend(self.markers(spec, base, cell.windows.len(), focused));
                layers.extend(self.glint(base, tile));
                continue;
            }
            if let Some(item) = &cell.tray {
                let size = (cell.area.size.w, cell.area.size.h);
                layers.push((self.tray_art(item, size, hovered), location, 1.0));
                continue;
            }
            let strength = self.opening_strength(&cell);
            layers.push((
                self.item_art(spec, &cell, &status, hovered),
                location,
                strength,
            ));
            if !cell.windows.is_empty() {
                let focused = cell.windows.iter().any(|window| {
                    crate::core::xwayland::surface_of(window).is_some_and(|s| Some(s) == focus)
                });
                layers.extend(self.markers(spec, base, cell.windows.len(), focused));
            }
            layers.extend(self.glint(base, tile));
        }
        layers.extend(self.tray_backing(spec, area));
        layers
    }

    /// A quiet plate under the tray, so its icons read as one widget. Layers
    /// are listed from the front, so it goes last.
    fn tray_backing(&mut self, spec: &Spec, area: Rectangle<i32, Logical>) -> Option<Layer> {
        let whole = self
            .cells(spec, area)
            .into_iter()
            .filter(|cell| spec.items.get(cell.index).is_some_and(|id| id == "tray"))
            .map(|cell| cell.area)
            .reduce(Rectangle::merge)?;
        let (width, height) = (whole.size.w, whole.size.h);
        let radius = width.min(height) / 2;
        let key = format!("tray-backing-{width}-{height}-{:?}", soft());
        let buffer = self.shell.art.cached(key, (width, height), |canvas, _, _| {
            canvas.rounded((0, 0, width, height), radius, soft());
        });
        Some((buffer, whole.loc, 1.0))
    }

    /// How visible the icon is: it breathes while its application opens.
    fn opening_strength(&self, cell: &Cell) -> f32 {
        let Some((app, waited)) = self.opening() else {
            return 1.0;
        };
        if self.app_of_item(&cell.id).as_deref() != Some(app) {
            return 1.0;
        }
        if crate::services::settings::motion().is_none() {
            return 0.5;
        }
        crate::core::wake::wake();
        breath(waited)
    }

    /// What this item opened is still open.
    fn opened_from(&self, panel: u32, item: &str) -> bool {
        let shell = &self.shell;
        let flyout = shell
            .flyout
            .as_ref()
            .filter(|flyout| flyout.from == Some(panel))
            .map(|flyout| flyout.kind);
        match item {
            "menu" => shell.menu.open && shell.panels.menu_from == Some(panel),
            "clock" => flyout == Some(Kind::Calendar),
            "power" => flyout == Some(Kind::Power),
            "clipboard" => flyout == Some(Kind::Clipboard),
            "notifications" => flyout == Some(Kind::Notifications),
            _ => false,
        }
    }

    /// The light behind an item, as strong as `lift`.
    fn glint(&mut self, cell: Rectangle<i32, Logical>, lift: f32) -> Option<Layer> {
        let (width, height) = (cell.size.w, cell.size.h);
        let radius = if height >= 40 { 11 } else { 8 };
        (lift > 0.01).then(|| {
            let picture = self.shell.art.cached(
                format!("tile-{width}-{height}"),
                (width, height),
                |canvas, _, _| canvas.rounded((0, 0, width, height), radius, soft()),
            );
            (picture, cell.loc, lift)
        })
    }

    fn tray_art(
        &mut self,
        item: &tray::Item,
        (width, height): (i32, i32),
        hovered: bool,
    ) -> Sprite {
        let revision = self.services.tray.revision();
        let key = format!("tray-{}-{revision}-{width}-{height}-{hovered}", item.key);
        self.shell
            .art
            .cached(key, (width, height), |canvas, font, icons| {
                if hovered {
                    canvas.rounded((0, 0, width, height), 8, soft());
                }
                let size = status_icon(width, height);
                let at = ((width - size) / 2, (height - size) / 2);
                if let Some(pixels) = &item.pixels {
                    canvas.image(
                        &pixels.data,
                        (pixels.width, pixels.height),
                        (at.0, at.1, size, size),
                    );
                } else if let Some(pixmap) = icons.get(&item.icon_name, size as u32) {
                    canvas.pixmap(pixmap, at);
                } else if let Some(font) = font {
                    let initial: String = item.title.chars().take(1).collect();
                    canvas.text(
                        font,
                        &initial,
                        (width / 2 - 5, height / 2 + 5),
                        width,
                        text(),
                    );
                }
            })
    }

    pub fn advance_tray(&mut self) {
        let Some((key, entries)) = self.services.tray.take_menu() else {
            return;
        };
        let Some((wanted, panel, point)) = self.shell.panels.tray_menu.take() else {
            return;
        };
        if wanted == key && !entries.is_empty() {
            self.open_tray_menu(key, entries, panel, point);
        }
    }

    fn markers(
        &mut self,
        spec: &Spec,
        cell: Rectangle<i32, Logical>,
        windows: usize,
        focused: bool,
    ) -> Vec<Layer> {
        let count = windows.clamp(1, 3) as i32;
        let (buffer, location, alpha) = self.marker(spec, cell, focused && count == 1);
        (0..count)
            .map(|index| {
                let shift = index * 8 - (count - 1) * 4;
                let offset = if spec.vertical() {
                    Point::from((0, shift))
                } else {
                    Point::from((shift, 0))
                };
                let dot = if index == 0 && focused && count > 1 {
                    self.marker(spec, cell, false).0
                } else {
                    buffer.clone()
                };
                (dot, location + offset, alpha)
            })
            .collect()
    }

    fn marker(&mut self, spec: &Spec, cell: Rectangle<i32, Logical>, focused: bool) -> Layer {
        let (long, thick) = if focused { (18, 3) } else { (4, 4) };
        let (width, height) = if spec.vertical() {
            (thick, long)
        } else {
            (long, thick)
        };
        let dot = self.shell.art.cached(
            format!("dot-{focused}-{width}"),
            (width + GLOW * 2, height + GLOW * 2),
            |canvas, _, _| {
                let area = (GLOW, GLOW, width, height);
                if focused {
                    canvas.lit(area, 1);
                } else {
                    canvas.rounded(area, 2, dim());
                }
            },
        );
        let along = (cell.size.w - long) / 2;
        let location: Point<i32, Logical> = match spec.edge {
            TOP => (cell.loc.x + along, cell.loc.y - 1 - thick).into(),
            BOTTOM => (cell.loc.x + along, cell.loc.y + cell.size.h + 1).into(),
            LEFT => (cell.loc.x - 1 - thick, cell.loc.y + along).into(),
            _ => (cell.loc.x + cell.size.w + 1, cell.loc.y + along).into(),
        };
        (dot, location - Point::from((GLOW, GLOW)), 1.0)
    }

    /// The icon of the application a panel item opens, the same the menu shows.
    pub fn launcher_icon(&self, id: &str) -> String {
        let app = match id {
            "terminal" => self.terminal.clone().unwrap_or_else(|| {
                crate::services::settings::TERMINAL.options
                    [crate::services::settings::TERMINAL.get()]
                .to_lowercase()
            }),
            "files" => "org.kde.dolphin".to_string(),
            "monitor" => "org.kde.plasma-systemmonitor".to_string(),
            "settings" => crate::core::appwindow::APP_ID.to_string(),
            app => app.trim_end_matches(".desktop").to_string(),
        };
        self.shell.menu.icon_for(&app)
    }

    pub fn window_icon(&mut self, window: &Window, size: i32) -> Sprite {
        let (title, app_id) = title_and_app(window);
        let icon = self.shell.menu.icon_for(&app_id);
        let initial: String = app_id
            .rsplit('.')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or(&title)
            .chars()
            .take(1)
            .flat_map(char::to_uppercase)
            .collect();
        self.shell.art.cached(
            format!("app-{icon}-{initial}-{size}"),
            (size, size),
            |canvas, font, icons| program(canvas, font, icons, (0, 0, size), &icon, &initial),
        )
    }

    fn item_art(&mut self, spec: &Spec, cell: &Cell, status: &Status, hovered: bool) -> Sprite {
        let (width, height) = (cell.area.size.w, cell.area.size.h);
        let id = cell.id.clone();
        let empty = cell.window.is_none() && cell.tray.is_none() && cell.desktop.is_none();
        let grouped = matches!(id.as_str(), "desktops" | "tasks" | "tray");
        let absent = id == "battery" && status.battery.is_none();
        if self.editing().is_some() && (id == SPACER || absent || (grouped && empty)) {
            let vertical = spec.vertical();
            let key = format!("placeholder-{id}-{width}-{height}-{vertical}-{:?}", text());
            return self
                .shell
                .art
                .cached(key, (width, height), |canvas, _, icons| {
                    canvas.rounded((0, 0, width, height), 6, soft());
                    if id == SPACER {
                        arrows(canvas, (width, height), vertical);
                        return;
                    }
                    let size = width.min(height).min(18);
                    let at = ((width - size) / 2, (height - size) / 2);
                    canvas.symbol(icons, &item_icon(&id), at, size, dim());
                });
        }
        if let Some(desktop) = cell.desktop {
            let active = desktop == self.windows.current;
            let used = !self.windows_on(desktop).is_empty();
            let vertical = spec.vertical();
            let key = format!(
                "pager-{active}-{used}-{hovered}-{vertical}-{width}-{height}-{:?}-{:?}",
                accent(),
                text()
            );
            return self.shell.art.cached(key, (width, height), |canvas, _, _| {
                let (long, short) = if active { (22, 8) } else { (8, 8) };
                let (wide, tall) = if vertical {
                    (short, long)
                } else {
                    (long, short)
                };
                let area = ((width - wide) / 2, (height - tall) / 2, wide, tall);
                if active {
                    canvas.lit(area, 4);
                } else if used || hovered {
                    let color = if hovered { text() } else { dim() };
                    canvas.rounded(area, 4, color);
                } else {
                    canvas.ring(area, 4, 1, dim());
                }
            });
        }
        if is_tile(spec, &id) {
            let themed = (id != "menu").then(|| self.launcher_icon(&id));
            let initial = self.shell.menu.initial_for(id.trim_end_matches(".desktop"));
            let key = format!("item-{id}-{themed:?}-{initial}-{width}-{height}");
            return self
                .shell
                .art
                .cached(key, (width, height), |canvas, font, icons| {
                    let size = width.min(height);
                    let origin = ((width - size) / 2, (height - size) / 2);
                    match themed {
                        Some(name) => {
                            let place = (origin.0, origin.1, size);
                            program(canvas, font, icons, place, &name, &initial);
                        }
                        None => {
                            let side = size * 17 / 25;
                            let at = ((width - side) / 2, (height - side) / 2);
                            canvas.glyph("lume-moon", at, side, accent());
                        }
                    }
                });
        }
        let unread = self.services.notifications.unread;
        let vertical = spec.vertical();
        let muted = status.sound.microphones_muted();
        let connected = !self.accepted().is_empty();
        let assistants = (connected, self.injection_on());
        let key = format!(
            "item-{id}-{width}-{height}-{vertical}-{hovered}-{}-{}-{:?}-{}-{:?}-{unread}-{muted}-{assistants:?}",
            status.time, status.date, status.volume, status.network, status.battery,
        );
        let status = status.clone();
        self.shell
            .art
            .cached(key, (width, height), |canvas, font, _| {
                if hovered {
                    canvas.rounded((0, 0, width, height), 8, soft());
                }
                let size = status_icon(width, height);
                let at = ((width - size) / 2, (height - size) / 2);
                match id.as_str() {
                    "menu" => {
                        canvas.glyph("lume-moon", at, size, accent());
                    }
                    "clock" => {
                        if let Some(font) = font {
                            clock(canvas, font, (width, height), &status, vertical);
                        }
                    }
                    "power" => canvas.glyph("power", at, size, text()),
                    "clipboard" => canvas.glyph("clipboard", at, size, text()),
                    "notifications" => {
                        canvas.glyph("bell-body", at, size, text());
                        if unread > 0 {
                            let tongue = (width / 2 - 2, at.1 + size * 5 / 6, 4, 3);
                            canvas.glow(tongue, 1, 6, theme::halo());
                            canvas.glyph("bell-tongue", at, size, accent());
                        } else {
                            canvas.glyph("bell-tongue", at, size, text());
                        }
                    }
                    "assistant" => {
                        let color = icon_color(assistants.0, assistants.1);
                        canvas.glyph("assistant", at, size, color);
                        if assistants.0 {
                            canvas.rounded((width / 2 + size / 4, at.1, 6, 6), 3, color);
                        }
                    }
                    "microphone" if muted => canvas.glyph("mic-off", at, size, theme::alarm()),
                    "microphone" => canvas.glyph("mic", at, size, accent()),
                    "volume" => {
                        let name = match status.volume {
                            Some((_, true)) | None => "mute",
                            Some((level, _)) if level < 50 => "volume-low",
                            Some(_) => "volume",
                        };
                        canvas.glyph(name, at, size, text());
                    }
                    "network" if status.network => canvas.glyph("network", at, size, text()),
                    "network" => canvas.glyph("network-off", at, size, dim()),
                    "battery" => {
                        if let Some((level, charging)) = status.battery {
                            let size = size + 4;
                            let at = ((width - size) / 2, (height - size) / 2);
                            battery(canvas, at, size, level, charging);
                        }
                    }
                    _ => {}
                }
            })
    }
}

/// A program's icon in a square cell, or its initial when it has none.
fn program(
    canvas: &mut Canvas,
    font: Option<&Font>,
    icons: &mut Icons,
    (x, y, cell): (i32, i32, i32),
    icon: &str,
    initial: &str,
) {
    let side = picture(cell);
    let at = (x + (cell - side) / 2, y + (cell - side) / 2);
    if let Some(pixmap) = icons.get(icon, side as u32) {
        canvas.pixmap(pixmap, at);
        return;
    }
    canvas.rounded((at.0, at.1, side, side), side / 4, theme::key());
    if let Some(font) = font {
        let font = font.strong();
        let size = side as f32 / 2.0;
        let start = at.0 + (side - theme::width_at(Some(&font), size, initial)) / 2;
        let baseline = at.1 + side * 7 / 10;
        canvas.written(&font, size, initial, (start, baseline), at.0 + side, text());
    }
}

/// The date quiet and the time strong, side by side or one over the other.
fn clock(
    canvas: &mut Canvas,
    font: &Font,
    (width, height): (i32, i32),
    status: &Status,
    vertical: bool,
) {
    let strong = font.strong();
    let middle = height / 2;
    if vertical {
        let time = status.time.split(' ').next().unwrap_or_default();
        let (hours, minutes) = time.split_once(':').unwrap_or((time, ""));
        for (font, value, y) in [(&strong, hours, middle - 2), (font, minutes, middle + 15)] {
            let x = (width - theme::raw_width(Some(font), value)) / 2;
            canvas.raw(font, value, (x.max(0), y), width, text());
        }
        return;
    }
    let date = theme::raw_width(Some(font), &status.date);
    let time = theme::raw_width(Some(&strong), &status.time);
    let gap = if date > 0 { 9 } else { 0 };
    let x = ((width - date - gap - time) / 2).max(4);
    let end = width - 4 - time - gap;
    let baseline = middle + 5;
    canvas.raw(font, &status.date, (x, baseline), end, dim());
    let at = ((x + date).min(end) + gap, baseline);
    canvas.raw(&strong, &status.time, at, width, text());
}

/// From full to faint and back in 0.9 s, starting full.
fn breath(seconds: f32) -> f32 {
    0.675 + 0.325 * (seconds * std::f32::consts::TAU / 0.9).cos()
}

/// Side of a status icon in a cell of this size.
fn status_icon(width: i32, height: i32) -> i32 {
    (width.min(height) * 3 / 4).clamp(16, 28)
}

/// Things that light up as a whole when the pointer is over them.
fn is_tile(spec: &Spec, id: &str) -> bool {
    is_launcher(id) || (id == "menu" && (spec.vertical() || spec.thickness >= 40))
}

fn center_clock(spec: &Spec, area: Rectangle<i32, Logical>, cells: &mut [Cell]) {
    let spacers: Vec<usize> = spec
        .items
        .iter()
        .enumerate()
        .filter(|(_, id)| *id == SPACER)
        .map(|(index, _)| index)
        .collect();
    let [first, second] = spacers[..] else {
        return;
    };
    let Some(position) = cells
        .iter()
        .position(|c| c.id == "clock" && c.index > first && c.index < second)
    else {
        return;
    };
    let along = |r: Rectangle<i32, Logical>| {
        if spec.vertical() {
            (r.loc.y, r.size.h)
        } else {
            (r.loc.x, r.size.w)
        }
    };
    let (start, length) = along(area);
    let (_, size) = along(cells[position].area);
    let low = position
        .checked_sub(1)
        .map_or(start, |i| along(cells[i].area).0 + along(cells[i].area).1);
    let high = cells
        .get(position + 1)
        .map_or(start + length, |c| along(c.area).0);
    let wanted = (start + (length - size) / 2).min(high - size).max(low);
    if spec.vertical() {
        cells[position].area.loc.y = wanted;
    } else {
        cells[position].area.loc.x = wanted;
    }
}

/// The outline comes from the icon; what is left of the charge is painted in it.
fn battery(canvas: &mut Canvas, (x, y): (i32, i32), size: i32, level: u32, charging: bool) {
    let low = level <= 20 && !charging;
    let color = if low { theme::alarm() } else { text() };
    canvas.glyph("battery", (x, y), size, color);
    let room = size * 10 / 24;
    let left = (room * level.min(100) as i32 / 100).max(1);
    let tall = (size * 4 / 24).max(3);
    let area = (x + size * 6 / 24, y + (size - tall) / 2, left, tall);
    canvas.rounded(area, 1, if charging { accent() } else { color });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_edge_lights_up_before_the_panel_opens() {
        assert_eq!(glow(NEAR + 1.0), 0.0);
        assert!(glow(12.0) > 0.0 && glow(12.0) < glow(6.0));
        assert_eq!(glow(TRIGGER), 1.0);
    }

    #[test]
    fn an_opening_icon_starts_whole_and_never_disappears() {
        assert_eq!(breath(0.0), 1.0);
        assert!((breath(0.45) - 0.35).abs() < 0.001);
        assert!((0..100).all(|step| breath(step as f32 / 20.0) >= 0.349));
    }
}
