use super::*;

impl Lume {
    pub(super) fn step_slider(&mut self, index: usize, forward: bool) {
        let Some(&setting) = settings::ALL.get(index) else {
            return;
        };
        let Some(current) = self.prefs().map(|prefs| prefs.value(setting)) else {
            return;
        };
        let value = if forward {
            current + setting.step
        } else {
            current.saturating_sub(setting.step)
        };
        let largest = self
            .prefs()
            .map_or(setting.max, |prefs| prefs.largest(setting));
        self.set_setting(index, value.clamp(setting.min, largest));
    }

    pub(super) fn navigate(&mut self, key: Keysym, mods: u32) -> bool {
        let Some(prefs) = self.prefs() else {
            return false;
        };
        let current = prefs
            .cursor
            .as_ref()
            .and_then(|cursor| prefs.order.iter().position(|act| act == cursor));
        match key {
            Keysym::Tab | Keysym::ISO_Left_Tab => {
                let count = prefs.order.len();
                if count == 0 {
                    return true;
                }
                let back = key == Keysym::ISO_Left_Tab || mods & 4 != 0;
                let next = match (current, back) {
                    (None, false) => 0,
                    (None, true) => count - 1,
                    (Some(at), false) => (at + 1) % count,
                    (Some(at), true) => (at + count - 1) % count,
                };
                let act = prefs.order[next].clone();
                prefs.focus = match act {
                    Act::Focus(field) => Some(field),
                    _ => None,
                };
                prefs.cursor = Some(act);
                prefs.confirm = None;
                prefs.follow = true;
                true
            }
            Keysym::Left | Keysym::Right => {
                if prefs.focus.is_some() {
                    return false;
                }
                let Some(Act::Slide(knob)) = prefs.cursor else {
                    return false;
                };
                match knob {
                    Knob::Setting(index) => self.step_slider(index, key == Keysym::Right),
                    Knob::Level(target) => {
                        let step = if key == Keysym::Right { 5 } else { -5 };
                        audio::set(Action::Step(target, step));
                    }
                }
                true
            }
            Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                if prefs.focus.is_some() {
                    return false;
                }
                let Some(act) = prefs.cursor.clone() else {
                    return false;
                };
                if !matches!(act, Act::Slide(_)) {
                    self.click_prefs(act, (0.0, 0.0).into());
                }
                true
            }
            _ => false,
        }
    }

    pub(super) fn begin_drag(&mut self, knob: Knob, position: Point<f64, Logical>) {
        let Some(area) = self.settings_area() else {
            return;
        };
        let Some(window) = &mut self.shell.settings else {
            return;
        };
        let Some(track) = window.track(knob) else {
            return;
        };
        window.prefs.drag = Some((knob, track.0 + area.loc.x, track.1));
        self.drag_prefs(position);
    }

    pub fn drag_prefs(&mut self, position: Point<f64, Logical>) {
        let Some((knob, start, width)) = self.prefs().and_then(|prefs| prefs.drag) else {
            return;
        };
        let fraction = ((position.x - start as f64) / width.max(1) as f64).clamp(0.0, 1.0);
        match knob {
            Knob::Level(target) => {
                let volume = (fraction * audio::LOUDEST as f64).round() as u32;
                if audio::read()
                    .0
                    .level(target)
                    .is_some_and(|level| level.volume != volume)
                {
                    audio::set(Action::Volume(target, volume));
                    if let Some(prefs) = self.prefs() {
                        prefs.revision += 1;
                    }
                }
            }
            Knob::Setting(index) => {
                let Some(&setting) = settings::ALL.get(index) else {
                    return;
                };
                let largest = self
                    .prefs()
                    .map_or(setting.max, |prefs| prefs.largest(setting));
                let raw = fraction * (largest - setting.min) as f64;
                let value = (setting.min
                    + (raw / setting.step as f64).round() as usize * setting.step)
                    .min(largest);
                if let Some(prefs) = self.prefs()
                    && prefs.value(setting) != value
                {
                    prefs.stage_value(setting, value);
                }
            }
        }
    }

    pub fn end_drag(&mut self) {
        if let Some(prefs) = self.prefs()
            && prefs.drag.take().is_some()
        {
            prefs.revision += 1;
        }
    }

    pub fn scroll_prefs(&mut self, pixels: f64) {
        let Some(prefs) = self.prefs() else {
            return;
        };
        if let Some(dialog) = &mut prefs.inject {
            dialog.wheel(pixels < 0.0);
        } else if let Some(dropdown) = &mut prefs.dropdown {
            let last = dropdown.matches().len().saturating_sub(dropdown.rows);
            let step = if pixels > 0.0 { 3 } else { -3 };
            dropdown.first = dropdown.first.saturating_add_signed(step).min(last);
        } else {
            prefs.scroll = (prefs.scroll + pixels as i32 * 2).clamp(0, prefs.overflow);
        }
        prefs.revision += 1;
    }

    pub fn key_prefs(&mut self, key: Keysym, raw: Keysym, mods: u32) {
        let (ctrl, shift) = self.modifiers();
        let Some(prefs) = self.prefs() else {
            return;
        };
        prefs.revision += 1;
        if prefs.recording_shortcut() {
            let sym = raw.raw();
            if (0xffe1..=0xffee).contains(&sym) || sym == 0xfe03 {
                return;
            }
            let index = prefs.recording.take();
            let app = prefs.recording_app.take();
            let global = prefs.recording_global.take();
            // Esc alone cancels; with a modifier it is a shortcut like any other.
            if key == Keysym::Escape && mods == 0 {
                return;
            }
            if let Some(key) = global {
                prefs.record_global(key, mods, sym);
            } else if let Some(app) = app {
                prefs.record_app(&app, mods, sym);
            } else if let Some(index) = index {
                match shortcuts::propose(index, mods, sym, &|key| prefs.read(key)) {
                    Ok((key, value)) => prefs.stage(&key, value),
                    Err(error) => prefs.notify(error, false),
                }
            }
            return;
        }
        if let Some(dropdown) = &mut prefs.dropdown {
            match key {
                Keysym::Escape => {
                    prefs.dropdown = None;
                    prefs.focus = None;
                }
                Keysym::Return | Keysym::KP_Enter => {
                    if let Some(&first) = dropdown.matches().get(dropdown.first) {
                        self.click_prefs(Act::Pick(first), (0.0, 0.0).into());
                    }
                }
                _ => {
                    let edit = dropdown.query.key(key, ctrl, shift, false);
                    if matches!(edit, Edit::Changed | Edit::Cut(_)) {
                        dropdown.first = 0;
                    }
                    self.after_edit(edit);
                }
            }
            return;
        }
        if prefs.inject.is_some() && key == Keysym::Escape {
            self.click_prefs(Act::InjectCancel, (0.0, 0.0).into());
            return;
        }
        if self.navigate(key, mods) {
            return;
        }
        let Some(prefs) = self.prefs() else {
            return;
        };
        if key == Keysym::Escape {
            prefs.cursor = None;
            prefs.focus = None;
            prefs.search.clear();
            return;
        }
        let enter = matches!(key, Keysym::Return | Keysym::KP_Enter);
        if prefs.focus == Some(Field::Script) && enter {
            let text = prefs.script.text().to_string();
            self.add_start(&text);
            return;
        }
        if prefs.focus == Some(Field::Arguments) && enter {
            self.click_prefs(Act::SaveArguments, (0.0, 0.0).into());
            return;
        }
        if prefs.focus == Some(Field::AppArguments) && enter {
            self.click_prefs(Act::SaveAppArguments, (0.0, 0.0).into());
            return;
        }
        if prefs.focus == Some(Field::Password) && enter {
            self.connect_wifi();
            return;
        }
        if prefs.focus.is_none() {
            return;
        }
        let secret = prefs.focus == Some(Field::Password);
        let edit = prefs.focused_input().key(key, ctrl, shift, secret);
        let changed = matches!(edit, Edit::Changed | Edit::Cut(_));
        self.after_edit(edit);
        if changed {
            self.field_changed();
        }
    }

    pub(super) fn field_changed(&mut self) {
        let Some(prefs) = self.prefs() else {
            return;
        };
        prefs.revision += 1;
        match prefs.focus {
            Some(Field::CustomDate) => {
                let format = prefs.custom.text().to_string();
                prefs.stage(settings::CUSTOM_DATE, format);
            }
            Some(Field::Script | Field::Password | Field::Arguments | Field::AppArguments) => {}
            _ => prefs.scroll = 0,
        }
    }

    pub fn paste_prefs(&mut self, value: &str) {
        let Some(prefs) = self.prefs() else {
            return;
        };
        prefs.revision += 1;
        if let Some(dropdown) = &mut prefs.dropdown {
            dropdown.query.insert(value);
            dropdown.first = 0;
            return;
        }
        if prefs.focus.is_none() {
            return;
        }
        prefs.focused_input().insert(value);
        self.field_changed();
    }

    pub fn click_field(&mut self, field: Field, x: i32, width: i32) {
        let font = self.shell.art.font.as_ref();
        let Some(window) = &mut self.shell.settings else {
            return;
        };
        let prefs = &mut window.prefs;
        let style = Style {
            secret: field == Field::Password,
            search: matches!(field, Field::Search | Field::Dropdown),
            focused: true,
        };
        let input = match (&mut prefs.dropdown, field) {
            (Some(dropdown), Field::Dropdown) => &mut dropdown.query,
            _ => prefs.focused_input(),
        };
        input.click(font, x, width, style);
        prefs.revision += 1;
    }

    pub fn run_command(&mut self, command: shortcuts::Command) {
        use shortcuts::Command as Action;
        let focused = self.focused_window();
        match command {
            Action::Terminal => {
                if let Err(error) = self.spawn_terminal() {
                    eprintln!("failed to open the terminal: {error}");
                }
            }
            Action::Cycle => {
                let held = self
                    .seat
                    .get_keyboard()
                    .map(|keyboard| keyboard.modifier_state());
                let hold = held.map_or(0, |held| shortcuts::mask(&held) & !shortcuts::SHIFT);
                self.cycle(hold);
            }
            Action::SnapLeft => self.snap_focused(Keysym::Left),
            Action::SnapRight => self.snap_focused(Keysym::Right),
            Action::Maximize => self.snap_focused(Keysym::Up),
            Action::CloseWindow => {
                if let Some(window) = focused {
                    self.begin_close(window);
                }
            }
            Action::Menu => {
                self.close_flyout();
                self.shell.panels.menu_from = self.keyboard_menu_panel();
                self.shell.menu.toggle();
            }
            Action::Files => self.open_files(),
            Action::Settings => self.open_settings(),
            Action::Leave => self.ask_to_leave(),
            Action::Screenshot => self.request_screenshot(),
            Action::NextDesktop => self.step_desktop(1),
            Action::PreviousDesktop => self.step_desktop(-1),
            Action::SendNext => self.send_focused(1),
            Action::SendPrevious => self.send_focused(-1),
            Action::Overview => self.toggle_overview(),
            Action::ShowDesktop => self.show_desktop(),
            Action::Framegen => self.toggle_framegen(),
            Action::Disconnect => self.cut_assistants(),
            Action::Tiling if settings::TILING_FEATURE.get() == 0 => {}
            Action::Tiling => {
                settings::TILING.set(1 - settings::TILING.get());
                self.persist();
            }
        }
    }

    pub fn lock_timers(&mut self) {
        let inhibited = self.idle_inhibited();
        self.globals.input.idle.set_is_inhibited(inhibited);
        if inhibited {
            self.last_input = Instant::now();
        }
        let idle = self.last_input.elapsed().as_secs();
        let blank = settings::BLANK_MINUTES[settings::BLANK.get()] * 60;
        self.blanked = blank > 0 && idle >= blank;
        let lock = settings::BLANK_MINUTES[settings::LOCK.get()] * 60;
        if lock > 0 && idle >= lock {
            self.lock();
        }
        let suspend = settings::SUSPEND_MINUTES[settings::SUSPEND.get()] * 60;
        if suspend > 0 && idle >= suspend {
            self.last_input = Instant::now();
            if settings::LOCK_SLEEP.get() == 1 {
                self.lock();
            }
            if let Err(error) = Command::new("systemctl").arg("suspend").detach() {
                eprintln!("failed to suspend: {error}");
            }
        }
    }
}
