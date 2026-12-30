use super::*;

pub(super) fn extent(spec: &Spec, id: &str, here: bool) -> i32 {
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

/// Things that light up as a whole when the pointer is over them.
pub(super) fn is_tile(spec: &Spec, id: &str) -> bool {
    is_launcher(id) || (id == "menu" && (spec.vertical() || spec.thickness >= 40))
}

pub(super) fn center_clock(spec: &Spec, area: Rectangle<i32, Logical>, cells: &mut [Cell]) {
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

    pub(super) fn item_runs(&self, item: &str, window: &Window) -> bool {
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

    pub(super) fn pinned_somewhere(&self, window: &Window) -> bool {
        self.shell
            .panels
            .list
            .iter()
            .flat_map(|panel| &panel.items)
            .any(|item| self.item_runs(item, window))
    }

    pub(super) fn task_groups(&self) -> Vec<(String, Vec<Window>)> {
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

    pub(super) fn entries(&self, spec: &Spec) -> Vec<Entry> {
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
                    let start = entries.len();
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
                    let natural = entries.split_off(start);
                    let names: Vec<String> = natural
                        .iter()
                        .map(|entry| tray_name(entry.tray.as_ref(), &entry.id))
                        .collect();
                    entries.extend(
                        arrangement(&tray_order(), &names)
                            .into_iter()
                            .map(|at| natural[at].clone()),
                    );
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

    pub(super) fn content(&self, spec: &Spec, entries: &[Entry]) -> i32 {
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

    pub(super) fn frames(&self) -> Vec<(Spec, Rectangle<i32, Logical>)> {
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
            // Only what is part of the screen's frame attaches to it. A panel that
            // comes and goes over the window, shorter than the edge, keeps its shape.
            let attaches = settled.visibility == 0 || settled.length == 1;
            if docked && attaches && settled.floating == 1 {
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
    pub(super) fn holds_open(&self, panel: u32) -> bool {
        let shell = &self.shell;
        (shell.menu.open && shell.panels.menu_from == Some(panel))
            || shell.context.as_ref().and_then(|context| context.panel) == Some(panel)
            || shell.flyout.as_ref().and_then(|flyout| flyout.from) == Some(panel)
            || shell.panels.preview.as_ref().and_then(Preview::over) == Some(panel)
            || shell.panels.drag.as_ref().map(|drag| drag.panel) == Some(panel)
    }

    /// The open menu brings every panel of its monitor, not only the one it came from.
    pub(super) fn menu_over(&self, spec: &Spec) -> bool {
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

    pub(super) fn hidden(&self, spec: &Spec, area: Rectangle<i32, Logical>) -> bool {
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

    /// Whether the panel is still sliding in.
    pub fn arriving(&self, id: u32) -> bool {
        self.shell
            .panels
            .slide
            .get(&id)
            .is_some_and(|&slide| slide > 0.0)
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
        match self.shell.panels.still {
            Some(Still::Bare) => return Vec::new(),
            Some(Still::Resting) => {
                return self
                    .frames()
                    .into_iter()
                    .filter(|(spec, area)| {
                        let covered = self
                            .output_area(&spec.monitor)
                            .is_some_and(|screen| self.covered(screen));
                        let visibility = if covered { 1 } else { spec.visibility };
                        !self.tucked_away(visibility, false, *area)
                    })
                    .map(|(spec, area)| (spec, area, area))
                    .collect();
            }
            None => {}
        }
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
        if self.shell.panels.glow.is_empty() || self.shell.panels.still.is_some() {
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
}
