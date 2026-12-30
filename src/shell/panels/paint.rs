use super::*;
use crate::services::voice;

pub(super) fn arrows(canvas: &mut Canvas, (width, height): (i32, i32), vertical: bool) {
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

/// The icon of a program in a cell of the dock.
pub(super) fn picture(cell: i32) -> i32 {
    cell * 5 / 6
}

/// A program's icon in a square cell, or its initial when it has none.
pub(super) fn program(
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
pub(super) fn clock(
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
pub(super) fn breath(seconds: f32) -> f32 {
    0.675 + 0.325 * (seconds * std::f32::consts::TAU / 0.9).cos()
}

/// Side of a status icon in a cell of this size.
pub(super) fn status_icon(width: i32, height: i32) -> i32 {
    (width.min(height) * 3 / 4).clamp(16, 28)
}

/// The outline comes from the icon; what is left of the charge is painted in it.
pub(super) fn battery(
    canvas: &mut Canvas,
    (x, y): (i32, i32),
    size: i32,
    level: u32,
    charging: bool,
) {
    let low = level <= 20 && !charging;
    let color = if low { theme::alarm() } else { text() };
    canvas.glyph("battery", (x, y), size, color);
    let room = size * 10 / 24;
    let left = (room * level.min(100) as i32 / 100).max(1);
    let tall = (size * 4 / 24).max(3);
    let area = (x + size * 6 / 24, y + (size - tall) / 2, left, tall);
    canvas.rounded(area, 1, if charging { accent() } else { color });
}

impl Lume {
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
        layers
    }

    pub(super) fn opening_strength(&self, cell: &Cell) -> f32 {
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
    pub(super) fn opened_from(&self, panel: u32, item: &str) -> bool {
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
    pub(super) fn glint(&mut self, cell: Rectangle<i32, Logical>, lift: f32) -> Option<Layer> {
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

    pub(super) fn tray_art(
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

    pub(super) fn markers(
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

    pub(super) fn marker(
        &mut self,
        spec: &Spec,
        cell: Rectangle<i32, Logical>,
        focused: bool,
    ) -> Layer {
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

    pub(super) fn item_art(
        &mut self,
        spec: &Spec,
        cell: &Cell,
        status: &Status,
        hovered: bool,
    ) -> Sprite {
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
        let speaking = id == "microphone" && !muted && voice::speaking();
        let connected = !self.accepted().is_empty();
        let assistants = (connected, self.injection_on());
        let key = format!(
            "item-{id}-{width}-{height}-{vertical}-{hovered}-{}-{}-{:?}-{}-{:?}-{unread}-{muted}-{speaking}-{assistants:?}",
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
                    "microphone" => {
                        if speaking {
                            // A lit tube: a soft halo and a bright core.
                            let core = (at.0 + size / 4, at.1 + size / 4, size / 2, size / 2);
                            canvas.glow(core, size / 4, size * 3 / 4, theme::halo());
                            canvas.glyph("mic", at, size, theme::accent_text());
                        } else {
                            canvas.glyph("mic", at, size, accent());
                        }
                    }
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
