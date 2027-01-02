use super::*;
use crate::services::launching;

impl Lume {
    pub(super) fn apply_theme(&mut self, index: usize) {
        let content = match themes::BUILTIN.get(index) {
            Some((_, content)) => Ok((*content).to_string()),
            None => themes::saved()
                .get(index - themes::BUILTIN.len())
                .map_or_else(|| Ok(String::new()), |name| themes::read(name)),
        };
        let Some(prefs) = self.prefs() else {
            return;
        };
        match content {
            Ok(content) => {
                for (key, value) in themes::entries(&content) {
                    prefs.stage(&key, value);
                }
            }
            Err(error) => prefs.notify(
                i18n::fill("Could not read the theme: {}", &[&error.to_string()]),
                false,
            ),
        }
    }

    pub fn apply_keys(&mut self, keys: &[String]) {
        let any = |test: &dyn Fn(&str) -> bool| keys.iter().any(|key| test(key));
        if any(&|key| {
            key.starts_with("repeat-") || key == "switch-layout" || key == settings::LAYOUTS
        }) {
            self.apply_keyboard();
        }
        if any(&|key| key == settings::SCALE.key) {
            self.apply_scale();
        }
        if any(&|key| ["speed", "acceleration", "left-handed", "tap"].contains(&key)) {
            self.apply_devices();
        }
        if any(&|key| on_page(page::SCREEN, key) && key != settings::SCALE.key) {
            self.outputs.displays_changed = true;
        }
        if any(&|key| key == settings::LANGUAGE) {
            i18n::refresh();
            apps::refresh();
        }
        if any(&|key| {
            key.starts_with(launching::GLOBAL)
                || key == launching::ASSISTED
                || key == settings::ACCESSIBLE.key
        }) {
            self.publish_launching();
        }
        if keys.iter().any(|key| !input_only(key)) {
            self.refresh_look();
        }
        if let Some(prefs) = self.prefs() {
            prefs.load();
        }
    }

    pub(super) fn apply_pending(&mut self) {
        let Some(prefs) = self.prefs() else {
            return;
        };
        let (page, searching) = (prefs.page, !prefs.search.is_empty());
        let keys: Vec<String> = prefs
            .staged
            .keys()
            .filter(|key| searching || applies(page, key))
            .cloned()
            .collect();
        let values: Vec<(String, String)> = keys
            .iter()
            .filter_map(|key| prefs.staged.remove(key).map(|value| (key.clone(), value)))
            .collect();
        let (guarded, values): (Vec<_>, Vec<_>) = values
            .into_iter()
            .partition(|(key, _)| development::guarded(key));
        if !guarded.is_empty() {
            let wanted = guarded
                .into_iter()
                .filter_map(|(key, value)| Some((key, value.parse().ok()?)));
            self.services.development.save(wanted.collect());
        }
        // Says so itself, once the password was given.
        if values.is_empty() {
            return;
        }
        let mut undo = Vec::new();
        let updating = settings::UPDATES.get();
        for (key, value) in &values {
            if key == FACE {
                self.change_face(value.clone());
                continue;
            }
            if risky(key) {
                let mut previous = settings::read(key);
                if previous.is_empty()
                    && let Some(display) = key.strip_prefix("mode-").and_then(|name| {
                        self.outputs
                            .displays
                            .iter()
                            .find(|display| display.name == name)
                    })
                {
                    previous = display.current.clone();
                }
                undo.push((key.clone(), previous));
            }
            settings::write(key, value);
        }
        if settings::UPDATES.get() != updating {
            self.services
                .updates
                .choose(updating, settings::UPDATES.get());
        }
        self.apply_keys(&keys);
        if undo.is_empty() {
            self.persist();
            let framegen = keys.iter().any(|key| {
                key.starts_with("framegen-") && !key.starts_with(settings::FRAMEGEN_FPS.key)
            });
            let playing = framegen && self.open_apps().iter().any(|app| self.framegen_marked(app));
            if let Some(prefs) = self.prefs() {
                prefs.notify(if playing { RESTART } else { "Applied" }, true);
            }
        } else {
            self.start_confirm(undo);
        }
    }

    pub(super) fn change_face(&mut self, source: String) {
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let _ = sender.send(face::set(&source));
            wake();
        });
        if let Some(prefs) = self.prefs() {
            prefs.face = Some(receiver);
        }
    }

    pub(super) fn open_notice(&mut self, name: &str) {
        let path = std::path::Path::new("/usr/share/licenses/lume").join(name);
        if !path.is_file() {
            eprintln!("{} is not installed", path.display());
            return;
        }
        let mut command = self.client_command("xdg-open");
        command.arg(path);
        match command.detach() {
            Ok(_) => self.expect_window(),
            Err(error) => eprintln!("cannot open {name}: {error}"),
        }
    }

    pub fn choose_picture(
        &self,
        extensions: &'static [&'static str],
    ) -> Result<picker::Choice, String> {
        picker::open(
            self.client_command("kdialog"),
            "Choose a picture",
            extensions,
        )
    }

    pub fn apply_keyboard(&mut self) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let (layout, variant, options) = settings::xkb();
        let keymap = XkbConfig {
            layout: &layout,
            variant: &variant,
            options: Some(options),
            ..Default::default()
        };
        if let Err(error) = keyboard.set_xkb_config(self, keymap) {
            eprintln!("failed to change the keyboard: {error:?}");
        }
        keyboard.change_repeat_info(
            settings::REPEAT_RATE.get() as i32,
            settings::REPEAT_DELAY.get() as i32,
        );
    }

    pub fn apply_scale(&mut self) {
        let outputs: Vec<_> = self.space.outputs().cloned().collect();
        let scale = settings::SCALE.get() as f64 / 100.0;
        for output in &outputs {
            output.change_current_state(None, None, Some(Scale::Fractional(scale)), None);
        }
        if let [output] = &outputs[..] {
            self.space.map_output(output, (0, 0));
        }
        self.outputs.displays_changed = true;
        self.refit_maximized();
        let fullscreen: Vec<_> = self
            .space
            .elements()
            .filter(|window| {
                crate::core::xwayland::surface_of(window).is_some_and(|s| self.is_fullscreen(&s))
            })
            .cloned()
            .collect();
        for window in fullscreen {
            self.enter_fullscreen(&window);
        }
        self.send_scale();
    }

    pub(super) fn advance_face(&mut self) {
        let Some(prefs) = self.prefs() else {
            return;
        };
        let Some(Ok(result)) = prefs.face.as_ref().map(mpsc::Receiver::try_recv) else {
            return;
        };
        prefs.face = None;
        prefs.cache.face = face::stored();
        prefs.revision += 1;
        match result {
            Ok(()) => prefs.notify("Profile picture updated", true),
            Err(error) => prefs.notify(error, false),
        }
    }

    /// Measured away from the compositor: it takes some seconds.
    pub(super) fn recommend_framegen(&mut self) {
        let place = self.active_screen().map(|screen| screen.loc);
        let output = self
            .space
            .outputs()
            .find(|output| place == Some(output.current_location()))
            .or_else(|| self.space.outputs().next());
        let mode = output.and_then(|output| {
            let mode = output.current_mode()?;
            let size = output.current_transform().transform_size(mode.size);
            Some(((size.w, size.h), f64::from(mode.refresh) / 1000.0))
        });
        let Some((size, refresh)) = mode else {
            return;
        };
        let card = self.framegen.card;
        let Some(prefs) = self.prefs().filter(|prefs| prefs.recommending.is_none()) else {
            return;
        };
        let (sender, receiver) = mpsc::channel();
        prefs.recommending = Some(receiver);
        thread::spawn(move || {
            let _ = sender.send(framegen::recommend(size, refresh, card));
            wake();
        });
    }

    pub(super) fn advance_recommended(&mut self) {
        let Some(prefs) = self.prefs() else {
            return;
        };
        let Some(Ok(result)) = prefs.recommending.as_ref().map(mpsc::Receiver::try_recv) else {
            return;
        };
        prefs.recommending = None;
        match result {
            Ok(values) => {
                for (setting, value) in values {
                    prefs.stage_value(setting, value);
                }
                let message = if prefs.pending() > 0 {
                    "Options picked for your card. Apply to use them."
                } else {
                    "You already use what is recommended."
                };
                prefs.notify(message, true);
            }
            Err(error) => prefs.notify(error, false),
        }
    }

    pub fn advance_installed(&mut self) {
        self.advance_face();
        self.advance_recommended();
        let revision = self.services.development.revision();
        if self
            .shell
            .settings
            .as_ref()
            .is_some_and(|window| window.prefs.assistants.2 != revision)
        {
            let development = &self.services.development;
            let shown = (self.accepted().len(), development.log(), revision);
            if let Some(prefs) = self.prefs() {
                prefs.assistants = shown;
                prefs.revision += 1;
            }
        }
        let update = self.services.updates.all();
        if let Some(prefs) = self.prefs()
            && prefs.update.2 != update.2
        {
            prefs.update = update;
            prefs.revision += 1;
        }
        if self.services.installed.changed() {
            self.shell.art.icons.rescan();
            apps::refresh();
        }
        let listed = apps::refreshed();
        if !self.shell.art.rescanned() && !listed {
            return;
        }
        self.shell.menu.update_apps();
        if let Some(prefs) = self.prefs() {
            prefs.revision += 1;
        }
    }

    pub fn refresh_look(&mut self) {
        self.shell.art.reset();
        self.shell.menu.restyle();
        self.shell.wallpapers.follow();
    }

    /// A brightness key: the backlight where there is one, else the picture.
    pub fn step_brightness(&mut self, up: bool) {
        if system::brightness().is_some() {
            system::step_brightness(up);
            return;
        }
        let setting = &settings::BRIGHTNESS;
        let step = setting.step * 2;
        let value = setting.get();
        setting.set(if up {
            value + step
        } else {
            value.saturating_sub(step)
        });
        if let Err(error) = settings::save() {
            eprintln!("brightness: could not save: {error}");
        }
    }

    pub fn set_setting(&mut self, index: usize, value: usize) {
        let Some(&setting) = settings::ALL.get(index) else {
            return;
        };
        let Some(prefs) = self.prefs() else {
            return;
        };
        if std::ptr::eq(setting, &settings::TERMINAL)
            && let Some(name) = setting.options.get(value)
            && !installed(&name.to_lowercase())
        {
            prefs.notify(i18n::fill("{} is not installed", &[name]), false);
            return;
        }
        prefs.stage_value(setting, value);
    }

    pub(super) fn pick(&mut self, menu: Menu, value: String) {
        match menu {
            Menu::Output => return audio::set(Action::Default(Target::Speaker, value)),
            Menu::Input => return audio::set(Action::Default(Target::Microphone, value)),
            Menu::Program => return self.add_start(&value),
            Menu::Arguments => return self.edit_arguments(value),
            Menu::Injection => return self.open_injection(&value),
            Menu::OfflineGame => return self.services.development.mark_game(value, true),
            Menu::Framegen => {
                self.framegen_mark(&value, true);
                let open = self.open_apps().iter().any(|app| self.framegen_marked(app));
                if let Some(prefs) = self.prefs() {
                    prefs.revision += 1;
                    if open {
                        prefs.notify(RESTART, true);
                    }
                }
                return;
            }
            Menu::Shortcut => {
                if let Some(prefs) = self.prefs() {
                    prefs.recording_app = Some(value);
                    prefs.revision += 1;
                }
                return;
            }
            _ => {}
        }
        let Some(prefs) = self.prefs() else {
            return;
        };
        let display = |index: usize, prefix: &str, prefs: &Prefs| {
            prefs
                .cache
                .displays
                .get(index)
                .map(|(name, ..)| format!("{prefix}-{name}"))
        };
        let key = match menu {
            Menu::Profile(index) => display(index, "profile", prefs),
            Menu::Mode(index) => display(index, "mode", prefs),
            Menu::Icons => Some(settings::ICON_THEME.into()),
            Menu::Cursors => Some(settings::CURSOR_THEME.into()),
            Menu::Gtk => Some(settings::GTK_THEME.into()),
            Menu::Language => Some(settings::LANGUAGE.into()),
            Menu::Region => Some(settings::REGION.into()),
            Menu::Timezone => Some(settings::TIMEZONE.into()),
            Menu::Layout => {
                let mut layouts = prefs.layouts();
                let (layout, variant) = value.split_once(':').unwrap_or((&value, ""));
                let entry = (layout.to_string(), variant.to_string());
                if layouts.contains(&entry) {
                    prefs.notify("That layout is already in the list", false);
                } else if layouts.len() >= 4 {
                    prefs.notify("The keyboard accepts up to 4 layouts", false);
                } else {
                    layouts.push(entry);
                    prefs.stage(settings::LAYOUTS, settings::join_layouts(&layouts));
                    prefs.load();
                }
                return;
            }
            Menu::FramegenFps => Some(settings::FRAMEGEN_FPS_KIND.key.into()),
            Menu::FramegenQuality => Some(settings::FRAMEGEN_QUALITY.key.into()),
            Menu::Output
            | Menu::Input
            | Menu::Program
            | Menu::Shortcut
            | Menu::Framegen
            | Menu::OfflineGame
            | Menu::Arguments
            | Menu::Injection => None,
        };
        if let Some(key) = key {
            prefs.stage(&key, value);
        }
    }

    pub(super) fn add_start(&mut self, command: &str) {
        let command = command.trim();
        if command.is_empty() {
            return;
        }
        let result = autostart::set_enabled(&format!("cmd:{command}"), true);
        if let Some(prefs) = self.prefs() {
            prefs.script.clear();
            prefs.load();
            match result {
                Ok(()) => prefs.notify("Will open the next time Lume starts", true),
                Err(error) => prefs.notify(
                    i18n::fill("Could not save: {}", &[&error.to_string()]),
                    false,
                ),
            }
        }
    }

    /// Applications with a window, by the name their windows give.
    pub(super) fn open_apps(&self) -> Vec<String> {
        let mut apps: Vec<String> = self
            .windows
            .open
            .iter()
            .filter(|window| !self.owns_settings(window))
            .map(|window| title_and_app(window).1)
            .filter(|app| !app.is_empty())
            .collect();
        apps.sort();
        apps.dedup();
        apps
    }

    pub(super) fn run_in_terminal(&mut self, command: &str) {
        let script = format!(
            "{command}; echo; read -rp '{}' _",
            i18n::tr("Press Enter to close ").replace('\'', "")
        );
        let terminal = self.terminal();
        let result = self
            .client_command(&terminal)
            .args(["-e", "bash", "-c", &script])
            .detach();
        if let Err(error) = result {
            prefs_error(
                self,
                i18n::fill("Failed to open the terminal: {}", &[&error.to_string()]),
            );
        }
    }

    pub(super) fn connect_wifi(&mut self) {
        let Some(prefs) = self.prefs() else {
            return;
        };
        let Some(ssid) = prefs.wifi.take() else {
            return;
        };
        let password = prefs.password.take();
        prefs.focus = None;
        prefs.notify(i18n::fill("Connecting to {}", &[&ssid]), true);
        prefs.job = Some(job(move || {
            let error = network::connect(&ssid, &password).err();
            (Loaded::Network(network::read()), error)
        }));
    }

    pub(super) fn capabilities(&self) -> Capabilities {
        let max_scale = self
            .space
            .outputs()
            .filter_map(|output| output.current_mode())
            .map(|mode| {
                let long = mode.size.w.max(mode.size.h) as usize * 100 / 1024;
                let short = mode.size.w.min(mode.size.h) as usize * 100 / 600;
                long.min(short) / 5 * 5
            })
            .min()
            .unwrap_or(200)
            .clamp(100, 200);
        let mut devices = self.devices.clone();
        Capabilities {
            hardware: self.session.is_some(),
            pointer_speed: !self.absolute_pointer
                && devices
                    .iter_mut()
                    .any(|device| device.config_accel_is_available()),
            left_handed: devices
                .iter_mut()
                .any(|device| device.config_left_handed_is_available()),
            tap: devices
                .iter_mut()
                .any(|device| device.config_tap_finger_count() > 0),
            max_scale,
        }
    }

    pub(super) fn advance_picker(&mut self) {
        let Some(prefs) = self.prefs() else {
            return;
        };
        let Some((key, choice)) = &prefs.picking else {
            return;
        };
        let key = *key;
        match choice.try_recv() {
            Ok(Ok(path)) => {
                let shown = [(path.clone(), path.clone())];
                prefs.load_thumbnails(&shown);
                prefs.stage(key, path);
                prefs.picking = None;
            }
            Ok(Err(error)) => {
                prefs.notify(error, false);
                prefs.picking = None;
            }
            Err(mpsc::TryRecvError::Disconnected) => prefs.picking = None,
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    pub fn advance_prefs(&mut self) {
        if self.shell.settings.is_none() {
            return;
        }
        self.advance_picker();
        self.advance_injection();
        let capabilities = self.capabilities();
        let displays: Vec<(String, Vec<String>, String)> = self
            .outputs
            .displays
            .iter()
            .map(|d| (d.name.clone(), d.modes.clone(), d.current.clone()))
            .collect();
        let history = self.clipboard.history.len();
        let notifications = self.services.notifications.list().len();
        let unavailable = self.services.notifications.unavailable().is_some();
        let Some(prefs) = self.prefs() else {
            return;
        };
        if prefs.cache.displays != displays || prefs.cache.capabilities != capabilities {
            prefs.cache.displays = displays;
            prefs.cache.capabilities = capabilities;
            prefs.revision += 1;
        }
        if (history, notifications, unavailable)
            != (
                prefs.cache.history,
                prefs.cache.notifications,
                prefs.cache.unavailable,
            )
        {
            prefs.cache.history = history;
            prefs.cache.notifications = notifications;
            prefs.cache.unavailable = unavailable;
            prefs.revision += 1;
        }
        while let Some(loading) = &prefs.loading {
            match loading.try_recv() {
                Ok((path, pixels)) => {
                    prefs.thumbnails.insert(path, pixels);
                    prefs.revision += 1;
                }
                Err(mpsc::TryRecvError::Disconnected) => prefs.loading = None,
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        if prefs.page == page::APPEARANCE && prefs.checked != Some(prefs.revision) {
            prefs.checked = Some(prefs.revision);
            let pictures: Vec<(String, String)> = themes::contents()
                .into_iter()
                .flat_map(|(name, content, _)| {
                    let look = themes::look(&content);
                    [
                        (name.clone(), look.picture),
                        (name, wallpaper::drawn(look.wallpaper, look.beacon)),
                    ]
                })
                .collect();
            prefs.load_thumbnails(&pictures);
        }
        if let Some(error) = prefs
            .brightness
            .as_ref()
            .and_then(system::Brightness::error)
        {
            prefs.load();
            prefs.notify(error, false);
        }
        let Some(Ok((loaded, error))) = prefs.job.as_ref().map(mpsc::Receiver::try_recv) else {
            return;
        };
        prefs.job = None;
        match loaded {
            Loaded::Network(network) => prefs.cache.network = Some(network),
            Loaded::Bluetooth(bluetooth) => prefs.cache.bluetooth = Some(bluetooth),
            Loaded::Injection(broken) => prefs.cache.broken = broken,
            Loaded::Screen {
                monitors,
                brightness,
            } => {
                prefs.cache.monitors = monitors;
                prefs.cache.brightness = brightness;
            }
            Loaded::Startup {
                entries,
                services,
                stopped,
            } => {
                prefs.cache.entries = entries;
                match services {
                    Ok(services) => {
                        prefs.cache.services = services;
                        prefs.cache.services_error = None;
                    }
                    Err(error) => prefs.cache.services_error = Some(error),
                }
                if let Some(message) = stopped {
                    prefs.notify(message, true);
                }
            }
            Loaded::About { facts, devices } => {
                prefs.cache.facts = facts;
                prefs.cache.devices = devices;
            }
        }
        if let Some(error) = error {
            prefs.notify(error, false);
        }
        prefs.revision += 1;
    }

    pub(super) fn edit_arguments(&mut self, id: String) {
        if let Some(prefs) = self.prefs() {
            let field = Input::new(settings::text(&launching::key(&id)));
            prefs.launching = Some((id, field));
            prefs.focus = Some(Field::AppArguments);
            prefs.revision += 1;
        }
    }

    /// Keeps what was typed for opening applications and tells other programs.
    pub(super) fn save_arguments(&mut self, key: &str, value: &str) {
        settings::set_text(key, value.trim());
        self.persist();
        self.publish_launching();
        if let Some(prefs) = self.prefs() {
            prefs.notify("Saved", true);
            prefs.revision += 1;
        }
    }
}
