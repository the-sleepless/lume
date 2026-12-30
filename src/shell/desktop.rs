use crate::core::wake::poke;
use crate::services::process::Detach;
use crate::shell::theme::Sprite;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
use std::{sync::mpsc, thread};

use smithay::utils::{Logical, Point, Rectangle};

use crate::{
    services::{
        desktop::{self, Entry},
        settings,
    },
    shell::theme::{self, WHITE, accent, soft},
    state::Lume,
};

const CELLS: [(i32, i32); 3] = [(84, 76), (96, 92), (116, 108)];
const MARGIN: i32 = 12;
const ICONS: [i32; 3] = [32, 48, 64];
const DOUBLE_CLICK: u128 = 500;
const DRAG_THRESHOLD: f64 = 6.0;
const POSITIONS: &str = "desktop-positions";

struct IconDrag {
    pressed: usize,
    origin: Point<f64, Logical>,
    offset: Point<i32, Logical>,
    moved: bool,
}

fn load_positions() -> HashMap<String, (i32, i32)> {
    settings::text(POSITIONS)
        .split('/')
        .filter_map(|entry| {
            let mut parts = entry.splitn(3, ',');
            let column = parts.next()?.parse().ok()?;
            let row = parts.next()?.parse().ok()?;
            Some((parts.next()?.to_string(), (column, row)))
        })
        .collect()
}

fn save_positions(positions: &HashMap<String, (i32, i32)>) {
    let mut entries: Vec<String> = positions
        .iter()
        .map(|(name, (column, row))| format!("{column},{row},{name}"))
        .collect();
    entries.sort();
    settings::set_text(POSITIONS, &entries.join("/"));
    if let Err(error) = settings::save() {
        eprintln!("failed to save icon positions: {error}");
    }
}

fn file_name(entry: &Entry) -> Option<String> {
    let name = entry.path.file_name()?.to_str()?;
    (!name.chars().any(char::is_control)).then(|| name.to_string())
}

fn nearest_free(
    wanted: (i32, i32),
    (columns, rows): (i32, i32),
    taken: &HashSet<(i32, i32)>,
) -> (i32, i32) {
    (0..columns)
        .flat_map(|column| (0..rows).map(move |row| (column, row)))
        .filter(|cell| !taken.contains(cell))
        .min_by_key(|(column, row)| (column - wanted.0).pow(2) + (row - wanted.1).pow(2))
        .unwrap_or(wanted)
}

fn arrange(saved: &[Option<(i32, i32)>], (columns, rows): (i32, i32)) -> Vec<(i32, i32)> {
    let mut taken = HashSet::new();
    let fixed: Vec<_> = saved
        .iter()
        .map(|place| {
            place.filter(|&(column, row)| {
                (0..columns).contains(&column)
                    && (0..rows).contains(&row)
                    && taken.insert((column, row))
            })
        })
        .collect();
    let mut next = 0;
    fixed
        .into_iter()
        .map(|place| {
            place.unwrap_or_else(|| {
                loop {
                    let cell = (next / rows, next % rows);
                    next += 1;
                    if taken.insert(cell) {
                        break cell;
                    }
                }
            })
        })
        .collect()
}

pub struct Desktop {
    pub entries: Vec<Entry>,
    selected: Vec<usize>,
    saved: HashMap<String, (i32, i32)>,
    places: Vec<(i32, i32)>,
    drag: Option<IconDrag>,
    band: Option<(Point<i32, Logical>, Point<i32, Logical>)>,
    band_art: Option<(Point<i32, Logical>, Sprite)>,
    clicked: Option<(usize, Instant)>,
    read: Option<Instant>,
    reading: Option<mpsc::Receiver<Vec<Entry>>>,
}

impl Desktop {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            selected: Vec::new(),
            saved: load_positions(),
            places: Vec::new(),
            drag: None,
            band: None,
            band_art: None,
            clicked: None,
            read: None,
            reading: None,
        }
    }

    pub fn deselect(&mut self) {
        self.selected.clear();
    }

    pub fn has_selection(&self) -> bool {
        !self.selected.is_empty()
    }
}

fn cell() -> (i32, i32) {
    CELLS[settings::ICON_SIZE.get()]
}

impl Lume {
    pub fn refresh_desktop(&mut self) {
        self.shell.desktop.read = None;
        // A list already being read is from before the change.
        self.shell.desktop.reading = None;
        self.shell.desktop.selected.clear();
    }

    pub fn desktop_entry_path(&self, index: usize) -> Option<PathBuf> {
        self.shell
            .desktop
            .entries
            .get(index)
            .map(|entry| entry.path.clone())
    }

    pub fn open_desktop_folder(&mut self) {
        let directory = desktop::directory();
        if let Err(error) = std::fs::create_dir_all(&directory) {
            eprintln!("failed to create {}: {error}", directory.display());
            return;
        }
        let opened = ["dolphin", "xdg-open"].iter().any(|program| {
            self.app_command("org.kde.dolphin", program)
                .arg(&directory)
                .detach()
                .is_ok()
        });
        if opened {
            self.expect_window();
        } else {
            eprintln!("failed to open {}", directory.display());
        }
    }

    pub fn advance_desktop(&mut self) {
        let shown = settings::DESKTOP_ICONS.get() == 1;
        let shelf = &mut self.shell.desktop;
        if !shown {
            shelf.entries.clear();
            shelf.read = None;
            shelf.reading = None;
        } else if let Some(reading) = &shelf.reading {
            match reading.try_recv() {
                Ok(entries) => {
                    shelf.entries = entries;
                    shelf.reading = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => shelf.reading = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        } else if shelf.read.is_none_or(|at| at.elapsed().as_secs() >= 2) {
            let (sender, receiver) = mpsc::channel();
            thread::spawn(move || {
                let _ = sender.send(desktop::list());
                poke();
            });
            shelf.reading = Some(receiver);
            shelf.read = Some(Instant::now());
        }
        self.arrange_desktop();
    }

    fn grid(&self) -> Option<(Rectangle<i32, Logical>, (i32, i32))> {
        let area = self.work_area()?;
        let cell = cell();
        let columns = ((area.size.w - MARGIN * 2) / cell.0).max(1);
        let rows = ((area.size.h - MARGIN * 2) / cell.1).max(1);
        Some((area, (columns, rows)))
    }

    fn arrange_desktop(&mut self) {
        let Some((_, grid)) = self.grid() else {
            return;
        };
        let desktop = &mut self.shell.desktop;
        let saved: Vec<_> = desktop
            .entries
            .iter()
            .map(|entry| file_name(entry).and_then(|name| desktop.saved.get(&name).copied()))
            .collect();
        desktop.places = arrange(&saved, grid);
    }

    fn icon_area(&self, index: usize) -> Option<Rectangle<i32, Logical>> {
        let (area, _) = self.grid()?;
        let cell = cell();
        let (column, row) = *self.shell.desktop.places.get(index)?;
        Some(Rectangle::new(
            (
                area.loc.x + MARGIN + column * cell.0,
                area.loc.y + MARGIN + row * cell.1,
            )
                .into(),
            cell.into(),
        ))
    }

    pub fn icon_selected_at(&self, position: Point<f64, Logical>) -> bool {
        self.desktop_icon_at(position)
            .is_some_and(|index| self.shell.desktop.selected.contains(&index))
    }

    pub fn desktop_icon_at(&self, position: Point<f64, Logical>) -> Option<usize> {
        (0..self.shell.desktop.entries.len()).find(|&index| {
            self.icon_area(index)
                .is_some_and(|area| area.to_f64().contains(position))
        })
    }

    pub fn start_band(&mut self, position: Point<f64, Logical>) {
        let at = position.to_i32_round();
        self.shell.desktop.band = Some((at, at));
    }

    pub fn drag_band(&mut self, position: Point<f64, Logical>) {
        let Some((start, end)) = &mut self.shell.desktop.band else {
            return;
        };
        *end = position.to_i32_round();
        let start = *start;
        let end = *end;
        let location = Point::from((start.x.min(end.x), start.y.min(end.y)));
        let size = (
            (start.x - end.x).abs().max(1),
            (start.y - end.y).abs().max(1),
        );
        let area = Rectangle::new(location, size.into());
        self.shell.desktop.selected = (0..self.shell.desktop.entries.len())
            .filter(|&index| {
                self.icon_area(index)
                    .is_some_and(|icon| icon.overlaps(area))
            })
            .collect();
        let mut canvas = theme::Canvas::new(size.0, size.1);
        let mut edge = accent();
        edge[3] = 220;
        let mut fill = accent();
        fill[3] = 45;
        canvas.rounded((0, 0, size.0, size.1), 0, fill);
        canvas.rounded((0, 0, size.0, 1), 0, edge);
        canvas.rounded((0, size.1 - 1, size.0, 1), 0, edge);
        canvas.rounded((0, 0, 1, size.1), 0, edge);
        canvas.rounded((size.0 - 1, 0, 1, size.1), 0, edge);
        self.shell.desktop.band_art = Some((location, canvas.into_buffer()));
    }

    pub fn end_band(&mut self) {
        self.shell.desktop.band = None;
        self.shell.desktop.band_art = None;
    }

    pub fn band_layer(&self) -> Option<(Sprite, Point<i32, Logical>, f32)> {
        self.shell
            .desktop
            .band_art
            .as_ref()
            .map(|(location, buffer)| (buffer.clone(), *location, 1.0))
    }

    pub fn press_desktop_icon(&mut self, index: usize, position: Point<f64, Logical>) {
        let twice = self
            .shell
            .desktop
            .clicked
            .is_some_and(|(last, at)| last == index && at.elapsed().as_millis() < DOUBLE_CLICK);
        if !self.shell.desktop.selected.contains(&index) {
            self.shell.desktop.selected = vec![index];
        }
        self.shell.desktop.clicked = (!twice).then(|| (index, Instant::now()));
        if twice {
            self.shell.desktop.selected = vec![index];
            self.open_desktop_entry(index);
        } else {
            self.shell.desktop.drag = Some(IconDrag {
                pressed: index,
                origin: position,
                offset: Point::default(),
                moved: false,
            });
        }
    }

    pub fn drag_desktop_icons(&mut self, position: Point<f64, Logical>) {
        let Some(drag) = &mut self.shell.desktop.drag else {
            return;
        };
        let offset = position - drag.origin;
        drag.moved |= offset.x.abs().max(offset.y.abs()) > DRAG_THRESHOLD;
        if drag.moved {
            drag.offset = offset.to_i32_round();
        }
    }

    pub fn release_desktop_icons(&mut self) {
        let Some(drag) = self.shell.desktop.drag.take() else {
            return;
        };
        if !drag.moved {
            self.shell.desktop.selected = vec![drag.pressed];
            return;
        }
        let Some((_, grid)) = self.grid() else {
            return;
        };
        let cell = cell();
        let shift = (
            (drag.offset.x as f64 / cell.0 as f64).round() as i32,
            (drag.offset.y as f64 / cell.1 as f64).round() as i32,
        );
        let desktop = &mut self.shell.desktop;
        let mut taken: HashSet<_> = desktop
            .places
            .iter()
            .enumerate()
            .filter(|(index, _)| !desktop.selected.contains(index))
            .map(|(_, place)| *place)
            .collect();
        for (index, entry) in desktop.entries.iter().enumerate() {
            let Some(&(column, row)) = desktop.places.get(index) else {
                break;
            };
            let place = if desktop.selected.contains(&index) {
                let wanted = (
                    (column + shift.0).clamp(0, grid.0 - 1),
                    (row + shift.1).clamp(0, grid.1 - 1),
                );
                let place = nearest_free(wanted, grid, &taken);
                taken.insert(place);
                place
            } else {
                (column, row)
            };
            if let Some(name) = file_name(entry) {
                desktop.saved.insert(name, place);
            }
        }
        let present: HashSet<_> = desktop.entries.iter().filter_map(file_name).collect();
        desktop.saved.retain(|name, _| present.contains(name));
        save_positions(&desktop.saved);
        self.arrange_desktop();
    }

    pub fn trash_selected(&mut self) {
        let paths: Vec<PathBuf> = self
            .shell
            .desktop
            .selected
            .iter()
            .filter_map(|&index| self.desktop_entry_path(index))
            .collect();
        for path in &paths {
            let mut command = Command::new("gio");
            command.arg("trash").arg("--").arg(path);
            if let Err(error) = command.detach() {
                eprintln!("failed to move {} to the trash: {error}", path.display());
            }
        }
        self.shell.desktop.selected.clear();
        self.shell.desktop.read = Some(
            Instant::now()
                .checked_sub(Duration::from_millis(1600))
                .unwrap_or_else(Instant::now),
        );
    }

    pub fn select_for_menu(&mut self, index: usize) {
        if !self.shell.desktop.selected.contains(&index) {
            self.shell.desktop.selected = vec![index];
        }
    }

    pub fn open_desktop_entry(&mut self, index: usize) {
        let Some(path) = self.desktop_entry_path(index) else {
            return;
        };
        self.open_desktop_path(&path);
    }

    pub fn open_desktop_path(&mut self, path: &Path) {
        let Some(entry) = self
            .shell
            .desktop
            .entries
            .iter()
            .find(|entry| entry.path == path)
            .cloned()
        else {
            return;
        };
        let id = entry
            .path
            .file_stem()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let added =
            |exec: &str| crate::services::launching::command(&format!("{id}.desktop"), exec);
        let mut command = match entry.exec.as_deref().map(added) {
            Some(exec) if entry.terminal => {
                let mut command = self.app_command(&id, &self.terminal());
                command.args(["-e", "sh", "-c", &exec]);
                command
            }
            Some(exec) => {
                let mut command = self.app_command(&id, "sh");
                command.args(["-c", &exec]);
                command
            }
            None => {
                let mut command = self.client_command("xdg-open");
                command.arg(&entry.path);
                command
            }
        };
        match command.detach() {
            Ok(_) => self.expect_window(),
            Err(error) => eprintln!("failed to open {}: {error}", entry.path.display()),
        }
    }

    pub fn desktop_layers(&mut self) -> Vec<(Sprite, Point<i32, Logical>, f32)> {
        let mut layers = Vec::new();
        let cell = cell();
        let size = ICONS[settings::ICON_SIZE.get()];
        let mut order: Vec<usize> = (0..self.shell.desktop.entries.len()).collect();
        let held = self.shell.desktop.drag.as_ref().filter(|drag| drag.moved);
        let offset = held.map(|drag| drag.offset);
        if offset.is_some() {
            order.sort_by_key(|index| !self.shell.desktop.selected.contains(index));
        }
        for index in order {
            let Some(area) = self.icon_area(index) else {
                continue;
            };
            let entry = &self.shell.desktop.entries[index];
            let selected = self.shell.desktop.selected.contains(&index);
            let key = format!("desktop-{}-{}-{selected}-{size}", entry.name, entry.icon);
            let buffer = self.shell.art.cached(key, cell, |canvas, font, icons| {
                if selected {
                    let mut tint = accent();
                    tint[3] = 90;
                    canvas.rounded((4, 0, cell.0 - 8, cell.1 - 4), 10, soft());
                    canvas.rounded((4, 0, cell.0 - 8, cell.1 - 4), 10, tint);
                }
                if let Some(pixmap) = icons.get(&entry.icon, size as u32) {
                    canvas.pixmap(pixmap, ((cell.0 - size) / 2, 8));
                } else if let Some(font) = font {
                    let initial: String = entry
                        .name
                        .chars()
                        .take(1)
                        .flat_map(char::to_uppercase)
                        .collect();
                    canvas.rounded(((cell.0 - size) / 2, 8, size, size), size * 2 / 7, soft());
                    canvas.text(
                        font,
                        &initial,
                        (cell.0 / 2 - 5, 8 + size / 2 + 5),
                        cell.0,
                        WHITE,
                    );
                }
                let Some(font) = font else {
                    return;
                };
                let mut label = entry.name.clone();
                let room = cell.0 - 10;
                if theme::raw_width(Some(font), &label) > room {
                    while label.pop().is_some()
                        && theme::raw_width(Some(font), &format!("{label}…")) > room
                    {
                    }
                    label.push('…');
                }
                let x = (cell.0 - theme::raw_width(Some(font), &label)) / 2;
                canvas.raw(
                    font,
                    &label,
                    (x + 1, size + 27),
                    cell.0,
                    theme::pick([0, 0, 0, 190], [255, 255, 255, 190]),
                );
                let color = theme::pick(WHITE, [30, 32, 36, 255]);
                canvas.raw(font, &label, (x, size + 26), cell.0, color);
            });
            match offset.filter(|_| selected) {
                Some(offset) => layers.push((buffer, area.loc + offset, 0.8)),
                None => layers.push((buffer, area.loc, 1.0)),
            }
        }
        layers
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_places_are_kept_and_the_rest_fill_the_gaps() {
        let places = arrange(&[None, Some((0, 0)), Some((9, 9)), None], (3, 2));
        assert_eq!(places, [(0, 1), (0, 0), (1, 0), (1, 1)]);
    }

    #[test]
    fn a_taken_cell_gives_the_closest_free_one() {
        let taken = HashSet::from([(1, 1)]);
        assert_eq!(nearest_free((1, 1), (3, 3), &taken), (0, 1));
        assert_eq!(nearest_free((2, 2), (3, 3), &taken), (2, 2));
    }
}
