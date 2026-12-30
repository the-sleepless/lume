use super::*;

impl Lume {
    pub(super) fn activate_cell(&mut self, panel: u32, cell: Cell, position: Point<f64, Logical>) {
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
        let in_tray = self.in_tray(spot.panel, spot.index);
        if in_tray || is_launcher(&cell.id) && cell.window.is_none() {
            self.shell.panels.drag = Some(Drag {
                panel: spot.panel,
                from: spot.index,
                origin: position,
                moved: false,
                tray: in_tray.then(|| tray_name(cell.tray.as_ref(), &cell.id)),
            });
        } else {
            self.activate_cell(spot.panel, cell, position);
        }
    }

    fn in_tray(&self, panel: u32, index: usize) -> bool {
        self.shell
            .panels
            .get(panel)
            .and_then(|spec| spec.items.get(index))
            .is_some_and(|item| item == "tray")
    }

    fn move_in_tray(&mut self, panel: u32, moved: &str, over: &str) {
        if moved == over {
            return;
        }
        let Some((spec, area)) = self.panel_frame(panel) else {
            return;
        };
        let shown: Vec<String> = self
            .cells(&spec, area)
            .iter()
            .filter(|cell| self.in_tray(panel, cell.index))
            .map(|cell| tray_name(cell.tray.as_ref(), &cell.id))
            .collect();
        let order = reordered(&tray_order(), &shown, moved, over);
        settings::set_text(TRAY_ORDER, &order.join(";"));
    }

    pub fn drag_panel(&mut self, position: Point<f64, Logical>) {
        if self.shell.panels.drag.is_none() {
            return;
        }
        let over = self.spot_at(position);
        let target = over.as_ref().map(|(spot, _)| *spot);
        let Some(drag) = &mut self.shell.panels.drag else {
            return;
        };
        let offset = position - drag.origin;
        drag.moved |= offset.x.abs().max(offset.y.abs()) > DRAG_THRESHOLD;
        let Some(target) = target.filter(|target| drag.moved && target.panel == drag.panel) else {
            return;
        };
        if let Some(moved) = drag.tray.clone() {
            if let Some((_, cell)) = over
                && self.in_tray(target.panel, target.index)
            {
                let over = tray_name(cell.tray.as_ref(), &cell.id);
                self.move_in_tray(target.panel, &moved, &over);
            }
            return;
        }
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
        if drag.moved && drag.tray.is_some() {
            self.persist();
        } else if drag.moved {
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
}
