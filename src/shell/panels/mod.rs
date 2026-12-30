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
    services::settings,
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

mod input;
mod layout;
mod paint;

use layout::*;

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
    /// The icon of the tray being dragged among the others, by name.
    tray: Option<String>,
}

/// The order the user dragged the tray's icons into.
const TRAY_ORDER: &str = "tray-order";

/// What an icon of the tray is remembered by. The bus name of an application
/// changes with every run, so its title stands for it.
fn tray_name(item: Option<&tray::Item>, id: &str) -> String {
    let name = match item {
        Some(item) if !item.title.is_empty() => format!("app:{}", item.title),
        Some(item) => format!("app:{}", item.icon_name),
        None => id.to_string(),
    };
    name.replace([';', '\n'], " ")
}

fn tray_order() -> Vec<String> {
    settings::text(TRAY_ORDER)
        .split(';')
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

/// Where each of the icons `shown` goes. Those saved trade places among
/// themselves; one never ordered, such as an application opened for the first
/// time, stays where it would be without any order. Applications' icons and the
/// system's are ordered apart.
fn arrangement(saved: &[String], shown: &[String]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..shown.len()).collect();
    for apps in [true, false] {
        let slots: Vec<usize> = (0..shown.len())
            .filter(|&at| shown[at].starts_with("app:") == apps && saved.contains(&shown[at]))
            .collect();
        let mut ranked = slots.clone();
        ranked.sort_by_key(|&at| saved.iter().position(|name| *name == shown[at]));
        for (slot, at) in slots.into_iter().zip(ranked) {
            order[slot] = at;
        }
    }
    order
}

/// `saved` with `moved` where `target` is among the icons `shown`. Those not
/// on screen now stay after the one they followed.
fn reordered(saved: &[String], shown: &[String], moved: &str, target: &str) -> Vec<String> {
    let mut order: Vec<String> = shown.to_vec();
    let at = |order: &[String], name: &str| order.iter().position(|other| other == name);
    if let (Some(from), Some(to)) = (at(&order, moved), at(&order, target)) {
        let name = order.remove(from);
        order.insert(to, name);
    }
    let mut after = 0;
    for name in saved {
        match at(&order, name) {
            Some(found) => after = found + 1,
            None => {
                order.insert(after, name.clone());
                after += 1;
            }
        }
    }
    order
}

/// What a picture of the screen shows of the panels, whatever is bringing them
/// out at that moment, such as the menu the screenshot was opened from.
#[derive(Clone, Copy, PartialEq)]
pub enum Still {
    /// The ones that stay on screen by themselves, in place.
    Resting,
    /// None, for the picture of a window.
    Bare,
}

pub struct Panels {
    pub still: Option<Still>,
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
            still: None,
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
            .filter(|drag| drag.moved && drag.tray.is_none())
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

#[cfg(test)]
mod tests {
    use super::paint::breath;
    use super::*;

    #[test]
    fn a_dragged_icon_takes_the_place_it_is_dropped_on() {
        let names = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let shown = names(&["a", "b", "c"]);
        let saved = names(&["hidden", "b"]);
        assert_eq!(
            reordered(&saved, &shown, "c", "a"),
            names(&["hidden", "c", "a", "b"])
        );
        assert_eq!(reordered(&[], &shown, "a", "c"), names(&["b", "c", "a"]));
        let between = names(&["a", "hidden", "b", "c"]);
        assert_eq!(
            reordered(&between, &shown, "c", "a"),
            names(&["c", "a", "hidden", "b"])
        );
    }

    #[test]
    fn an_icon_never_ordered_stays_where_it_would_be() {
        let names = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let saved = names(&["app:b", "app:a", "volume", "network"]);
        let shown = names(&[
            "app:a",
            "app:new",
            "app:b",
            "network",
            "clipboard",
            "volume",
        ]);
        // New icons keep their slots, applications stay before the system's.
        assert_eq!(arrangement(&saved, &shown), [2, 1, 0, 5, 4, 3]);
        assert_eq!(arrangement(&[], &shown), [0, 1, 2, 3, 4, 5]);
    }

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
