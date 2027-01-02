use crate::services::settings::{self, Setting};

pub const TOP: usize = 0;
pub const BOTTOM: usize = 1;
pub const LEFT: usize = 2;
pub const RIGHT: usize = 3;

pub const EDGES: [&str; 4] = ["Top", "Bottom", "Left", "Right"];
pub const LENGTHS: [&str; 3] = ["Fit", "Fill", "Fixed"];
pub const ALIGNS: [&str; 3] = ["Start", "Center", "End"];
pub const VISIBILITIES: [&str; 3] = ["Always", "Auto hide", "Dodge windows"];
pub const SURFACES: [&str; 3] = ["Adaptive", "Glass", "Solid"];
pub const SWITCHED: [&str; 2] = ["Off", "On"];

pub const THICKNESS: (usize, usize) = (26, 80);
pub const WIDTH: (usize, usize) = (20, 100);
pub const SPACING: (usize, usize) = (0, 32);
pub const LIMIT: usize = 8;

const LIST: &str = "panels";

pub const BUILTIN: [(&str, &str); 9] = [
    ("desktops", "Virtual desktops"),
    ("menu", "Application menu"),
    ("terminal", "New terminal"),
    ("files", "Files"),
    ("monitor", "System monitor"),
    ("settings", "Settings"),
    ("tasks", "Open windows"),
    ("tray", "System tray"),
    ("clock", "Clock and calendar"),
];

pub const SPACER: &str = "spacer";

/// The system's own icons inside the tray, each of which can be turned off.
pub const SYSTEM_ICONS: [(&str, &Setting); 7] = [
    ("network", &settings::TRAY_NETWORK),
    ("battery", &settings::TRAY_BATTERY),
    ("clipboard", &settings::TRAY_CLIPBOARD),
    ("notifications", &settings::TRAY_NOTIFICATIONS),
    ("volume", &settings::TRAY_VOLUME),
    ("power", &settings::TRAY_POWER),
    ("microphone", &settings::TRAY_MICROPHONE),
];

#[derive(Clone, PartialEq, Debug)]
pub struct Spec {
    pub id: u32,
    pub edge: usize,
    pub length: usize,
    pub width: usize,
    pub align: usize,
    pub visibility: usize,
    pub surface: usize,
    pub floating: usize,
    pub thickness: usize,
    pub spacing: usize,
    pub monitor: String,
    pub items: Vec<String>,
}

impl Spec {
    pub fn vertical(&self) -> bool {
        self.edge == LEFT || self.edge == RIGHT
    }

    fn encode(&self) -> String {
        format!(
            "edge={};length={};width={};align={};visibility={};surface={};floating={};thickness={};spacing={};monitor={};items={}",
            self.edge,
            self.length,
            self.width,
            self.align,
            self.visibility,
            self.surface,
            self.floating,
            self.thickness,
            self.spacing,
            self.monitor,
            self.items.join("|"),
        )
    }

    fn decode(id: u32, text: &str) -> Self {
        let mut spec = blank(id);
        for (key, value) in text.split(';').filter_map(|part| part.split_once('=')) {
            let number = |limit: usize, old: usize| {
                value
                    .parse::<usize>()
                    .map_or(old, |number| number.min(limit))
            };
            match key {
                "edge" => spec.edge = number(3, spec.edge),
                "length" => spec.length = number(2, spec.length),
                "width" => spec.width = number(WIDTH.1, spec.width).max(WIDTH.0),
                "align" => spec.align = number(2, spec.align),
                "visibility" => spec.visibility = number(2, spec.visibility),
                "surface" => spec.surface = number(2, spec.surface),
                "floating" => spec.floating = number(1, spec.floating),
                "thickness" => {
                    spec.thickness = number(THICKNESS.1, spec.thickness).max(THICKNESS.0);
                }
                "spacing" => spec.spacing = number(SPACING.1, spec.spacing),
                "monitor" => spec.monitor = value.to_string(),
                "items" => {
                    spec.items = value
                        .split('|')
                        .filter(|item| !item.is_empty())
                        .map(str::to_string)
                        .collect();
                }
                _ => {}
            }
        }
        spec
    }
}

pub fn blank(id: u32) -> Spec {
    Spec {
        id,
        edge: BOTTOM,
        length: 0,
        width: 60,
        align: 1,
        visibility: 0,
        surface: 1,
        floating: 1,
        thickness: 58,
        spacing: 4,
        monitor: String::new(),
        items: Vec::new(),
    }
}

pub fn defaults() -> Vec<Spec> {
    let list = |items: &[&str]| items.iter().map(|item| (*item).to_string()).collect();
    vec![
        Spec {
            edge: TOP,
            length: 1,
            floating: 0,
            thickness: 30,
            items: list(&["menu", "desktops", SPACER, "clock", SPACER, "tray"]),
            ..blank(1)
        },
        Spec {
            visibility: 2,
            items: list(&["menu", "settings", "files", "terminal", "tasks"]),
            ..blank(2)
        },
    ]
}

pub fn load() -> Vec<Spec> {
    let list = settings::text(LIST);
    if list.is_empty() {
        return defaults();
    }
    let mut panels = list
        .split(',')
        .filter_map(|id| id.parse::<u32>().ok())
        .take(LIMIT)
        .map(|id| Spec::decode(id, &settings::text(&format!("panel-{id}"))))
        .collect::<Vec<_>>();
    for (icon, setting) in gather_tray(&mut panels) {
        setting.set(0);
        eprintln!("panels: {icon} was not on any panel, so it is off in the tray");
    }
    panels
}

/// Panels saved when each system icon was its own item get one tray in their
/// place. Returns the icons that were on no panel.
fn gather_tray(panels: &mut [Spec]) -> Vec<(&'static str, &'static Setting)> {
    let single = |item: &String| SYSTEM_ICONS.iter().any(|(icon, _)| icon == item);
    if !panels.iter().any(|spec| spec.items.iter().any(single)) {
        return Vec::new();
    }
    let absent = SYSTEM_ICONS
        .into_iter()
        .filter(|(icon, _)| {
            // Never an item of its own, so its absence says nothing.
            *icon != "microphone"
                && !panels
                    .iter()
                    .any(|spec| spec.items.iter().any(|item| item == icon))
        })
        .collect();
    for spec in panels {
        let Some(first) = spec.items.iter().position(single) else {
            continue;
        };
        spec.items.retain(|item| !single(item));
        if !spec.items.iter().any(|item| item == "tray") {
            spec.items
                .insert(first.min(spec.items.len()), "tray".into());
        }
    }
    absent
}

pub fn save(panels: &[Spec]) {
    let previous = settings::text(LIST);
    for id in previous.split(',').filter_map(|id| id.parse::<u32>().ok()) {
        settings::set_text(&format!("panel-{id}"), "");
    }
    let ids: Vec<String> = panels.iter().map(|panel| panel.id.to_string()).collect();
    let list = if ids.is_empty() {
        "-".to_string()
    } else {
        ids.join(",")
    };
    settings::set_text(LIST, &list);
    for panel in panels {
        settings::set_text(&format!("panel-{}", panel.id), &panel.encode());
    }
    if let Err(error) = settings::save() {
        eprintln!("failed to save settings: {error}");
    }
}

pub fn move_between(list: &mut [Spec], from: (u32, usize), to: (u32, usize)) {
    if !list.iter().any(|spec| spec.id == to.0) {
        return;
    }
    let Some(source) = list.iter_mut().find(|spec| spec.id == from.0) else {
        return;
    };
    if from.1 >= source.items.len() {
        return;
    }
    let item = source.items.remove(from.1);
    let index = if from.0 == to.0 && to.1 > from.1 {
        to.1 - 1
    } else {
        to.1
    };
    if let Some(target) = list.iter_mut().find(|spec| spec.id == to.0) {
        target.items.insert(index.min(target.items.len()), item);
    }
}

pub fn nearest_edge((x, y): (f64, f64), (width, height): (f64, f64)) -> usize {
    let distances = [
        (y / height, TOP),
        ((height - y) / height, BOTTOM),
        (x / width, LEFT),
        ((width - x) / width, RIGHT),
    ];
    distances
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or(TOP, |(_, edge)| edge)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_system_items_become_one_tray() {
        let mut spec = blank(1);
        spec.items = ["clock", "network", "volume"].map(String::from).to_vec();
        let mut panels = [spec];
        let off = gather_tray(&mut panels);
        assert_eq!(panels[0].items, ["clock", "tray"]);
        assert_eq!(off.len(), 4);
        assert!(gather_tray(&mut panels).is_empty());
    }

    #[test]
    fn specs_survive_encoding() {
        for spec in defaults() {
            assert_eq!(Spec::decode(spec.id, &spec.encode()), spec);
        }
    }

    #[test]
    fn invalid_values_stay_in_range() {
        let spec = Spec::decode(3, "edge=9;thickness=1;width=999;floating=x;junk");
        assert_eq!((spec.edge, spec.thickness, spec.width), (3, 26, 100));
        assert_eq!(spec.floating, 1);
    }

    fn listed(id: u32, items: &[&str]) -> Spec {
        Spec {
            items: items.iter().map(|item| item.to_string()).collect(),
            ..blank(id)
        }
    }

    #[test]
    fn items_move_within_and_between_panels() {
        let mut list = vec![
            listed(1, &["menu", "clock", "power"]),
            listed(2, &["clock"]),
        ];
        move_between(&mut list, (1, 0), (1, 3));
        assert_eq!(list[0].items, ["clock", "power", "menu"]);
        move_between(&mut list, (1, 2), (1, 0));
        assert_eq!(list[0].items, ["menu", "clock", "power"]);
        move_between(&mut list, (1, 1), (2, 99));
        assert_eq!(list[0].items, ["menu", "power"]);
        assert_eq!(list[1].items, ["clock", "clock"]);
        move_between(&mut list, (1, 0), (7, 0));
        move_between(&mut list, (1, 9), (2, 0));
        assert_eq!(list[0].items, ["menu", "power"]);
    }

    #[test]
    fn a_dropped_panel_takes_the_nearest_edge() {
        let screen = (1280.0, 800.0);
        assert_eq!(nearest_edge((640.0, 10.0), screen), TOP);
        assert_eq!(nearest_edge((640.0, 790.0), screen), BOTTOM);
        assert_eq!(nearest_edge((10.0, 400.0), screen), LEFT);
        assert_eq!(nearest_edge((1270.0, 400.0), screen), RIGHT);
    }
}
