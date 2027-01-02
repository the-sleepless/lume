use crate::shell::pointer::clickable;
use smithay::input::pointer::CursorIcon;
use std::{collections::HashMap, time::Instant};

use crate::shell::theme::Sprite;
use smithay::{
    input::keyboard::Keysym,
    utils::{Logical, Point, Rectangle, Size},
};

use crate::{
    services::widgets::{self, LIMIT, NOTE_LIMIT, Spec},
    shell::context::Item,
    shell::music,
    shell::theme::{self, Canvas, accent, dim, soft, surface, text},
    state::Lume,
};

const DRAG_THRESHOLD: f64 = 6.0;
const LINE: i32 = 20;
const FOLLOW: f32 = 18.0;
const SHADOW: i32 = 18;

pub struct Drag {
    id: u32,
    origin: Point<f64, Logical>,
    start: (i32, i32),
    moved: bool,
}

pub struct Widgets {
    pub list: Vec<Spec>,
    pub drag: Option<Drag>,
    pub focus: Option<u32>,
    motion: HashMap<u32, Motion>,
    frame: Instant,
    /// The key of each widget's picture.
    painted: HashMap<u32, String>,
}

#[derive(Clone, Copy)]
struct Motion {
    at: (f32, f32),
    lift: f32,
}

impl Widgets {
    pub fn new() -> Self {
        Self {
            list: widgets::load(),
            drag: None,
            focus: None,
            motion: HashMap::new(),
            frame: Instant::now(),
            painted: HashMap::new(),
        }
    }
}

fn size(kind: &str) -> Size<i32, Logical> {
    match kind {
        "clock" => (260, 112),
        "system" => (260, 150),
        "spotify" => (320, 136),
        _ => (250, 210),
    }
    .into()
}

/// Space left between widgets placed by a click.
const GAP: i32 = 16;

/// The centre nearest to the middle of `screen` where a widget of `size`
/// covers none of the `taken` areas; the middle when the screen is full.
fn free_spot(
    screen: Rectangle<i32, Logical>,
    size: Size<i32, Logical>,
    taken: &[Rectangle<i32, Logical>],
) -> Point<i32, Logical> {
    let middle = screen.loc + Point::from((screen.size.w / 2, screen.size.h / 2));
    let half = Point::from((size.w / 2, size.h / 2));
    // Places that touch a side of a widget already there, besides the middle.
    let across = taken.iter().flat_map(|area| {
        [
            area.loc.x - size.w - GAP,
            area.loc.x,
            area.loc.x + area.size.w + GAP,
        ]
    });
    let down = taken.iter().flat_map(|area| {
        [
            area.loc.y - size.h - GAP,
            area.loc.y,
            area.loc.y + area.size.h + GAP,
        ]
    });
    let across: Vec<i32> = across.chain([middle.x - half.x]).collect();
    let down: Vec<i32> = down.chain([middle.y - half.y]).collect();
    across
        .iter()
        .flat_map(|&x| down.iter().map(move |&y| Point::from((x, y))))
        .filter(|&corner| {
            let area = Rectangle::new(corner, size);
            screen.contains_rect(area) && !taken.iter().any(|other| other.overlaps(area))
        })
        .map(|corner| corner + half)
        .min_by_key(|at| {
            let (x, y) = (at.x - middle.x, at.y - middle.y);
            x * x + y * y
        })
        .unwrap_or(middle)
}

impl Lume {
    /// Where a widget chosen without being dragged goes.
    pub fn widget_place(&self, kind: &str) -> Option<Point<i32, Logical>> {
        let taken: Vec<_> = self
            .shell
            .widgets
            .list
            .iter()
            .filter_map(|spec| self.widget_area(spec))
            .collect();
        Some(free_spot(self.work_area()?, size(kind), &taken))
    }

    fn widget_area(&self, spec: &Spec) -> Option<Rectangle<i32, Logical>> {
        let screen = self.work_area()?;
        let size = size(&spec.kind);
        let location = Point::from((
            spec.x.clamp(
                screen.loc.x,
                (screen.loc.x + screen.size.w - size.w).max(screen.loc.x),
            ),
            spec.y.clamp(
                screen.loc.y,
                (screen.loc.y + screen.size.h - size.h).max(screen.loc.y),
            ),
        ));
        Some(Rectangle::new(location, size))
    }

    pub fn widget_at(&self, position: Point<f64, Logical>) -> Option<u32> {
        self.shell
            .widgets
            .list
            .iter()
            .rev()
            .find(|spec| {
                self.widget_area(spec)
                    .is_some_and(|area| area.to_f64().contains(position))
            })
            .map(|spec| spec.id)
    }

    pub fn widget_cursor(&self, position: Point<f64, Logical>) -> CursorIcon {
        let Some(id) = self.widget_at(position) else {
            return CursorIcon::Default;
        };
        let Some(spec) = self.shell.widgets.list.iter().find(|spec| spec.id == id) else {
            return CursorIcon::Default;
        };
        match spec.kind.as_str() {
            "note" => CursorIcon::Text,
            "spotify" => clickable(self.widget_area(spec).is_some_and(|area| {
                let local = position.to_i32_floor::<i32>() - area.loc;
                music::hovered(&self.services.media.read(true), local).is_some()
            })),
            _ => CursorIcon::Default,
        }
    }

    /// Centred on `at`.
    pub fn add_widget(&mut self, kind: &str, at: Point<i32, Logical>) {
        let size = size(kind);
        let list = &mut self.shell.widgets.list;
        if list.len() >= LIMIT {
            return;
        }
        let id = list.iter().map(|spec| spec.id).max().unwrap_or(0) + 1;
        list.push(Spec {
            id,
            kind: kind.to_string(),
            x: at.x - size.w / 2,
            y: at.y - size.h / 2,
            text: String::new(),
        });
        if kind == "note" {
            self.shell.widgets.focus = Some(id);
        }
        widgets::save(&self.shell.widgets.list);
    }

    pub fn widget_items(&self, id: u32) -> Vec<(Item, &'static str)> {
        let mut items = Vec::new();
        if let Some(spec) = self.shell.widgets.list.iter().find(|s| s.id == id)
            && spec.kind == "clock"
        {
            let (time, date) = spec.clock_parts();
            // One of the two always stays.
            if !time {
                items.push((Item::ClockTime, "Show time"));
            } else if date {
                items.push((Item::ClockTime, "Hide time"));
            }
            if !date {
                items.push((Item::ClockDate, "Show date"));
            } else if time {
                items.push((Item::ClockDate, "Hide date"));
            }
        }
        items.push((Item::RemoveWidget, "Remove widget"));
        items
    }

    pub fn toggle_clock(&mut self, id: u32, of_time: bool) {
        let Some(spec) = self.shell.widgets.list.iter_mut().find(|s| s.id == id) else {
            return;
        };
        let (mut time, mut date) = spec.clock_parts();
        if of_time {
            time = !time;
        } else {
            date = !date;
        }
        spec.text = match (time, date) {
            (true, false) => "time",
            (false, true) => "date",
            _ => "",
        }
        .to_string();
        widgets::save(&self.shell.widgets.list);
    }

    pub fn remove_widget(&mut self, id: u32) {
        self.shell.widgets.list.retain(|spec| spec.id != id);
        if self.shell.widgets.focus == Some(id) {
            self.shell.widgets.focus = None;
        }
        widgets::save(&self.shell.widgets.list);
    }

    pub fn press_widget(&mut self, id: u32, position: Point<f64, Logical>) {
        let Some(spec) = self.shell.widgets.list.iter().find(|spec| spec.id == id) else {
            return;
        };
        let start = self
            .widget_area(spec)
            .map_or((spec.x, spec.y), |area| (area.loc.x, area.loc.y));
        let list = &mut self.shell.widgets.list;
        if let Some(index) = list.iter().position(|spec| spec.id == id) {
            let raised = list.remove(index);
            list.push(raised);
        }
        self.shell.widgets.drag = Some(Drag {
            id,
            origin: position,
            start,
            moved: false,
        });
    }

    pub fn drag_widget(&mut self, position: Point<f64, Logical>) {
        let Some(drag) = &mut self.shell.widgets.drag else {
            return;
        };
        let offset = position - drag.origin;
        drag.moved |= offset.x.abs().max(offset.y.abs()) > DRAG_THRESHOLD;
        if !drag.moved {
            return;
        }
        if let Some(spec) = self.shell.widgets.list.iter_mut().find(|s| s.id == drag.id) {
            spec.x = drag.start.0 + offset.x as i32;
            spec.y = drag.start.1 + offset.y as i32;
        }
    }

    pub fn release_widget(&mut self) {
        let Some(drag) = self.shell.widgets.drag.take() else {
            return;
        };
        if drag.moved {
            widgets::save(&self.shell.widgets.list);
        } else {
            let music = self
                .shell
                .widgets
                .list
                .iter()
                .find(|spec| spec.id == drag.id && spec.kind == "spotify")
                .and_then(|spec| self.widget_area(spec));
            if let Some(area) = music {
                self.click_music(drag.origin.to_i32_round() - area.loc);
            }
            let note = self
                .shell
                .widgets
                .list
                .iter()
                .any(|spec| spec.id == drag.id && spec.kind == "note");
            self.shell.widgets.focus = note.then_some(drag.id);
        }
    }

    pub fn leave_note(&mut self) {
        if self.shell.widgets.focus.take().is_some() {
            widgets::save(&self.shell.widgets.list);
        }
    }

    pub fn key_note(&mut self, key: Keysym) {
        let Some(id) = self.shell.widgets.focus else {
            return;
        };
        if key == Keysym::Escape {
            self.leave_note();
            return;
        }
        let (ctrl, shift) = self.modifiers();
        if (ctrl && matches!(key, Keysym::v | Keysym::V)) || (shift && key == Keysym::Insert) {
            self.request_paste();
            return;
        }
        // Other shortcuts would write their letter.
        if ctrl {
            return;
        }
        let Some(spec) = self.shell.widgets.list.iter_mut().find(|s| s.id == id) else {
            return;
        };
        match key {
            Keysym::BackSpace => {
                spec.text.pop();
            }
            Keysym::Return | Keysym::KP_Enter if spec.text.len() < NOTE_LIMIT => {
                spec.text.push('\n');
            }
            key => {
                if let Some(c) = key.key_char().filter(|c| !c.is_control())
                    && spec.text.chars().count() < NOTE_LIMIT
                {
                    spec.text.push(c);
                }
            }
        }
    }

    pub fn paste_note(&mut self, value: &str) {
        let Some(id) = self.shell.widgets.focus else {
            return;
        };
        let Some(spec) = self.shell.widgets.list.iter_mut().find(|s| s.id == id) else {
            return;
        };
        let room = NOTE_LIMIT.saturating_sub(spec.text.chars().count());
        let clean = value.chars().filter(|c| *c == '\n' || !c.is_control());
        spec.text.extend(clean.take(room));
    }

    fn shadow_art(&mut self, (width, height): (i32, i32)) -> Sprite {
        let size = (width + SHADOW * 2, height + SHADOW * 2);
        let key = format!("widget-shadow-{width}-{height}");
        self.shell.art.cached(key, size, |canvas, _, _| {
            canvas.glow(
                (SHADOW, SHADOW, width, height),
                18,
                SHADOW,
                theme::shade(110),
            );
        })
    }

    pub fn widget_layers(&mut self) -> Vec<(Sprite, Point<i32, Logical>, f32)> {
        let status = self.services.monitor.read();
        let specs = self.shell.widgets.list.clone();
        let listening = specs.iter().any(|spec| spec.kind == "spotify");
        let track = self.services.media.read(listening);
        let installed = listening && self.player_app().is_some();
        let pointer = self
            .seat
            .get_pointer()
            .map(|pointer| pointer.current_location().to_i32_round::<i32>())
            .unwrap_or_default();
        let held = self.shell.widgets.drag.as_ref().map(|drag| drag.id);
        let elapsed = self.shell.widgets.frame.elapsed().as_secs_f32().min(0.05);
        self.shell.widgets.frame = Instant::now();
        let blend = crate::services::settings::motion()
            .map_or(1.0, |speed| 1.0 - (-elapsed * FOLLOW / speed).exp());
        let mut layers = Vec::new();
        for spec in specs.iter().rev() {
            let Some(area) = self.widget_area(spec) else {
                continue;
            };
            let focused = self.shell.widgets.focus == Some(spec.id);
            let (width, height) = (area.size.w, area.size.h);
            let live = match spec.kind.as_str() {
                "clock" => format!("{}{}{}", status.time, status.date, spec.text),
                "system" => status.generation.to_string(),
                "spotify" => format!(
                    "{}{}{}{}{}{installed}{:?}{}",
                    track.running,
                    track.playing,
                    track.title,
                    track.artist,
                    track.position,
                    music::hovered(&track, pointer - area.loc),
                    track.cover.as_ref().map_or("", |cover| &cover.url),
                ),
                _ => format!("{focused}{}", spec.text),
            };
            let key = format!(
                "widget-{}-{}-{live}-{}",
                spec.id,
                spec.kind,
                crate::services::settings::light()
            );
            if let Some(old) = self.shell.widgets.painted.insert(spec.id, key.clone())
                && old != key
            {
                self.shell.art.forget(&old);
            }
            let buffer = self
                .shell
                .art
                .cached(key, (width, height), |canvas, font, _| {
                    if spec.kind == "spotify" {
                        let hover = music::hovered(&track, pointer - area.loc);
                        music::paint(canvas, font, (width, height), &track, installed, hover);
                        return;
                    }
                    let mut background = surface();
                    background[3] = 210;
                    canvas.rounded((0, 0, width, height), 16, background);
                    let Some(font) = font else {
                        return;
                    };
                    match spec.kind.as_str() {
                        "clock" => {
                            let (time, date) = spec.clock_parts();
                            if time {
                                let wide = font.width(&status.time, 48.0).ceil() as i32;
                                let at = ((width - wide) / 2, if date { 62 } else { 74 });
                                canvas.sized(font, 48.0, &status.time, at, width, text());
                            }
                            if date {
                                let x = (width - theme::text_width(Some(font), &status.date)) / 2;
                                let (y, color) = if time { (92, dim()) } else { (61, text()) };
                                canvas.text(font, &status.date, (x, y), width, color);
                            }
                        }
                        "system" => {
                            let memory = status.memory.0 as f32 / status.memory.1.max(1) as f32;
                            let disk = status.disk.0 as f32 / status.disk.1.max(1) as f32;
                            let rows = [
                                ("Processor", status.cpu / 100.0),
                                ("Memory", memory),
                                ("Disk", disk),
                            ];
                            for (row, (label, fraction)) in rows.into_iter().enumerate() {
                                let y = 30 + row as i32 * 44;
                                canvas.text(font, label, (18, y), width, text());
                                let value = format!("{:.0}%", fraction * 100.0);
                                let x = width - 18 - theme::text_width(Some(font), &value);
                                canvas.text(font, &value, (x, y), width, dim());
                                meter(canvas, (18, y + 8, width - 36, 8), fraction);
                            }
                        }
                        _ => note(canvas, font, &spec.text, focused, width, height),
                    }
                });
            let target = (area.loc.x as f32, area.loc.y as f32);
            let raised = if held == Some(spec.id) { 1.0 } else { 0.0 };
            let motion = self.shell.widgets.motion.entry(spec.id).or_insert(Motion {
                at: target,
                lift: 0.0,
            });
            motion.at.0 += (target.0 - motion.at.0) * blend;
            motion.at.1 += (target.1 - motion.at.1) * blend;
            motion.lift += (raised - motion.lift) * blend;
            let lift = motion.lift;
            let location = Point::from((
                motion.at.0.round() as i32,
                (motion.at.1 - 6.0 * lift).round() as i32,
            ));
            layers.push((buffer, location, 1.0 - 0.06 * lift));
            if lift > 0.01 {
                let shadow = self.shadow_art((width, height));
                let offset = Point::from((-SHADOW, -SHADOW + (12.0 * lift) as i32));
                layers.push((shadow, location + offset, lift));
            }
        }
        layers
    }
}

fn meter(canvas: &mut Canvas, (x, y, width, height): (i32, i32, i32, i32), fraction: f32) {
    canvas.rounded((x, y, width, height), 4, soft());
    let filled = (width as f32 * fraction.clamp(0.0, 1.0)) as i32;
    if filled >= height {
        canvas.rounded((x, y, filled, height), 4, accent());
    }
}

fn note(
    canvas: &mut Canvas,
    font: &crate::shell::theme::Font,
    value: &str,
    focused: bool,
    width: i32,
    height: i32,
) {
    canvas.rounded((16, 12, 28, 3), 1, accent());
    if value.is_empty() && !focused {
        canvas.text(font, "Click to write", (16, 40), width - 12, dim());
        return;
    }
    let lines = font.wrap(value, 14.0, width - 36);
    let room = ((height - 36) / LINE) as usize;
    let shown = &lines[lines.len().saturating_sub(room)..];
    for (index, line) in shown.iter().enumerate() {
        let y = 40 + index as i32 * LINE;
        canvas.raw(font, line, (16, y), width - 12, text());
    }
    if focused {
        let last = shown.last().map_or("", String::as_str);
        let x = 17 + theme::raw_width(Some(font), last);
        let y = 40 + shown.len().saturating_sub(1) as i32 * LINE;
        canvas.rounded((x, y - 13, 2, 16), 1, accent());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widgets_placed_by_a_click_do_not_cover_each_other() {
        let screen = Rectangle::new((0, 30).into(), (1280, 690).into());
        let mut taken = Vec::new();
        for kind in ["clock", "system", "note", "spotify", "note"] {
            let size = size(kind);
            let at = free_spot(screen, size, &taken);
            let area = Rectangle::new(at - Point::from((size.w / 2, size.h / 2)), size);
            assert!(screen.contains_rect(area), "{kind}");
            assert!(
                taken
                    .iter()
                    .all(|other: &Rectangle<_, _>| !other.overlaps(area))
            );
            taken.push(area);
        }
        let small = Rectangle::new((0, 0).into(), (200, 100).into());
        assert_eq!(free_spot(small, size("note"), &[]), (100, 50).into());
    }
}
