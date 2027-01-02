use super::*;
use crate::services::launching;

impl Lume {
    pub fn click_prefs(&mut self, act: Act, position: Point<f64, Logical>) {
        let open = match act {
            Act::Open(Menu::Framegen | Menu::OfflineGame) => self.open_apps(),
            _ => Vec::new(),
        };
        let Some(prefs) = self.prefs() else {
            return;
        };
        prefs.revision += 1;
        if act.dangerous() && prefs.confirm.as_ref() != Some(&act) {
            prefs.confirm = Some(act);
            return;
        }
        prefs.confirm = None;
        if !matches!(act, Act::Focus(_)) {
            prefs.focus = None;
        }
        match act {
            Act::Apply => self.apply_pending(),
            Act::Discard => {
                let searching = !prefs.search.is_empty();
                let page = prefs.page;
                prefs
                    .staged
                    .retain(|key, _| !searching && !applies(page, key));
                prefs.open(page);
            }
            Act::Choose(key, value) => prefs.stage(key, value),
            Act::Legal(name) => self.open_notice(name),
            Act::PickFile(key) => match self.choose_picture(picker::PICTURES) {
                Ok(choice) => {
                    if let Some(prefs) = self.prefs() {
                        prefs.picking = Some((key, choice));
                    }
                }
                Err(error) => prefs_error(self, error),
            },
            Act::Page(page) => prefs.open(page),
            Act::Set(index, value) => self.set_setting(index, value),
            Act::Slide(knob) => self.begin_drag(knob, position),
            Act::Open(menu) => self.open_dropdown(menu, open),
            act @ (Act::InjectSwitch(_)
            | Act::InjectRemove(_)
            | Act::InjectChoose
            | Act::InjectCancel
            | Act::InjectApply) => self.click_injection(act),
            Act::Pick(index) => {
                if let Some(dropdown) = prefs.dropdown.take()
                    && let Some((_, value)) = dropdown.items.get(index)
                {
                    self.pick(dropdown.menu, value.clone());
                }
            }
            Act::Dismiss => prefs.dropdown = None,
            Act::Focus(field) => prefs.focus = Some(field),
            Act::Advanced => prefs.advanced = !prefs.advanced,
            Act::InjectTab(system) => {
                prefs.inject_system = system;
                prefs.scroll = 0;
            }
            Act::MenuOptions => self.toggle_flyout(Kind::MenuOptions, None),
            act @ (Act::SaveArguments
            | Act::SaveAppArguments
            | Act::EditArguments(_)
            | Act::RemoveArguments(_)
            | Act::Assisted(..)) => self.click_launching(act),
            Act::AddScript => {
                let script = prefs.script.text().to_string();
                self.add_start(&script);
            }
            Act::Start(id, value) => {
                let result = autostart::set_enabled(&id, value);
                prefs.load();
                if let Err(error) = result {
                    prefs.notify(
                        i18n::fill("Could not save: {}", &[&error.to_string()]),
                        false,
                    );
                }
            }
            Act::RemoveStart(id) => {
                let result = autostart::set_enabled(&id, false);
                prefs.load();
                match result {
                    Ok(()) => prefs.notify("Removed", true),
                    Err(error) => prefs.notify(
                        i18n::fill("Could not remove: {}", &[&error.to_string()]),
                        false,
                    ),
                }
            }
            Act::Stop(unit) => {
                prefs.job = Some(job(move || match autostart::stop_service(&unit) {
                    Ok(()) => (startup(Some(format!("{unit} stopped"))), None),
                    Err(error) => (startup(None), Some(error)),
                }));
            }
            Act::Mute(target) => audio::set(Action::ToggleMute(target)),
            Act::Brightness(step) => {
                let value = prefs
                    .cache
                    .brightness
                    .unwrap_or(100)
                    .saturating_add_signed(step as isize)
                    .clamp(5, 100);
                prefs.cache.brightness = Some(value);
                prefs
                    .brightness
                    .get_or_insert_with(system::Brightness::new)
                    .set(value);
            }
            act @ (Act::Record(_)
            | Act::RecordApp(_)
            | Act::RecordGlobal(_)
            | Act::ClearGlobal(_)
            | Act::AcceptGlobal(..)
            | Act::ClearApp(_)
            | Act::RestoreShortcut(_)
            | Act::ResetShortcuts) => self.click_shortcut(act),
            Act::ForgetRule(index) => {
                if let Some(app) = rules::apps().get(index) {
                    rules::set(app, &Default::default());
                }
            }
            Act::ForgetFramegen(app) => {
                self.framegen_mark(&app, false);
            }
            Act::Recommend => self.recommend_framegen(),
            Act::PrimaryLayout(index) => {
                let mut layouts = prefs.layouts();
                if index < layouts.len() {
                    let entry = layouts.remove(index);
                    layouts.insert(0, entry);
                    prefs.stage(settings::LAYOUTS, settings::join_layouts(&layouts));
                    prefs.load();
                }
            }
            Act::RemoveLayout(index) => {
                let mut layouts = prefs.layouts();
                if layouts.len() > 1 && index < layouts.len() {
                    layouts.remove(index);
                    prefs.stage(settings::LAYOUTS, settings::join_layouts(&layouts));
                    prefs.load();
                }
            }
            Act::ResetPage(page) => {
                for setting in page_settings(page) {
                    prefs.stage_value(setting, setting.default_value());
                }
                for key in page_texts(page) {
                    if *key != FACE {
                        prefs.stage(key, "");
                    }
                }
                prefs.load();
                prefs.custom.clear();
                prefs.notify("Defaults selected. Press Apply to use them", true);
            }
            Act::Power(index) => {
                if let Some(entry) = crate::shell::flyout::POWER.get(index) {
                    self.run_power(entry.2);
                }
            }
            Act::EditPanels => self.open_edit(None),
            act @ (Act::SaveTheme | Act::ApplyTheme(_) | Act::DeleteTheme(_)) => {
                self.click_theme(act)
            }
            Act::Rotate(index, turn) => {
                if let Some((name, ..)) = prefs.cache.displays.get(index) {
                    let key = format!("rotation-{name}");
                    prefs.stage(&key, turn.to_string());
                }
            }
            Act::Primary(index) => {
                if let Some((name, ..)) = prefs.cache.displays.get(index) {
                    let name = name.clone();
                    prefs.stage("primary-monitor", name);
                }
            }
            Act::TestSound => notify::play("message"),
            Act::ClearHistory => self.clear_history(),
            Act::ClearNotifications => self.services.notifications.clear(),
            Act::Reload => prefs.load(),
            act @ (Act::WifiPower(_)
            | Act::Wifi(_)
            | Act::WifiConnect
            | Act::Device(..)
            | Act::BluetoothPower(_)
            | Act::BluetoothDevice(..)
            | Act::BluetoothScan
            | Act::BluetoothPair(_)
            | Act::BluetoothForget(_)) => self.click_connection(act),
            act @ (Act::AssistantLog
            | Act::ForgetGame(_)
            | Act::ForgetFilter(_)
            | Act::ForgetAssistant(_)
            | Act::ShowAssistants) => self.click_assistants(act),
            act @ (Act::CheckUpdates
            | Act::InstallUpdates
            | Act::InstallPrograms
            | Act::UpdateNews
            | Act::Update(_)
            | Act::IconPack(_)) => self.click_software(act),
        }
    }

    /// Shows the choices of a field; `open` are the applications running now.
    fn open_dropdown(&mut self, menu: Menu, open: Vec<String>) {
        let Some(prefs) = self.prefs() else {
            return;
        };
        let mut items = prefs.items(menu);
        let mut icons = match menu {
            Menu::Program => programs().into_iter().map(|(.., icon)| icon).collect(),
            Menu::Shortcut | Menu::Framegen | Menu::OfflineGame => {
                apps::list().iter().map(|app| app.icon.clone()).collect()
            }
            Menu::Arguments | Menu::Injection => apps::list()
                .iter()
                .filter(|app| !apps::own(&app.id))
                .map(|app| app.icon.clone())
                .collect(),
            _ => Vec::new(),
        };
        if matches!(menu, Menu::Framegen | Menu::OfflineGame) {
            // Games often are in no list of applications, so what is open goes first.
            for app in open {
                items.insert(0, (apps::name(&app), app));
                icons.insert(0, "application-x-executable".to_string());
            }
        }
        prefs.dropdown = Some(Dropdown {
            menu,
            items,
            icons,
            query: Input::default(),
            first: 0,
            rows: 1,
        });
    }

    /// How applications open.
    fn click_launching(&mut self, act: Act) {
        let Some(prefs) = self.prefs() else {
            return;
        };
        match act {
            Act::SaveArguments => {
                let value = prefs.arguments.text().to_string();
                self.save_arguments(launching::GLOBAL, &value);
            }
            Act::SaveAppArguments => {
                if let Some((id, field)) = prefs.launching.take() {
                    let value = field.text().to_string();
                    self.save_arguments(&launching::key(&id), &value);
                }
            }
            Act::EditArguments(id) => self.edit_arguments(id),
            Act::RemoveArguments(id) => {
                prefs.launching = None;
                self.save_arguments(&launching::key(&id), "");
            }
            Act::Assisted(id, chosen) => {
                let listed = prefs.read(launching::ASSISTED);
                let listed = listed
                    .split(';')
                    .filter(|id| !id.is_empty())
                    .map(str::to_string)
                    .collect();
                let listed = launching::assisted_list(listed, &id, chosen);
                prefs.stage(launching::ASSISTED, listed);
            }
            _ => {}
        }
    }

    /// Recording and clearing keys.
    fn click_shortcut(&mut self, act: Act) {
        let Some(prefs) = self.prefs() else {
            return;
        };
        match act {
            Act::Record(index) => {
                prefs.recording = Some(index);
                prefs.recording_app = None;
                prefs.recording_global = None;
            }
            Act::RecordApp(app) => {
                prefs.recording = None;
                prefs.recording_app = Some(app);
                prefs.recording_global = None;
            }
            Act::RecordGlobal(key) => {
                prefs.recording = None;
                prefs.recording_app = None;
                prefs.recording_global = Some(key);
            }
            Act::ClearGlobal(key) => prefs.stage(&key, ""),
            Act::AcceptGlobal(key, (mods, sym)) => prefs.record_global(key, mods, sym),
            Act::ClearApp(app) => {
                let declared = apps::list()
                    .iter()
                    .any(|entry| entry.id == app && !entry.shortcuts.is_empty());
                let (key, value) = shortcuts::clear_app(&app, declared, &|key| prefs.read(key));
                prefs.stage(&key, value);
            }
            Act::RestoreShortcut(index) => {
                match shortcuts::restore(index, &|key| prefs.read(key)) {
                    Ok((key, value)) => prefs.stage(&key, value),
                    Err(error) => prefs.notify(error, false),
                }
            }
            Act::ResetShortcuts => {
                let own = apps::list()
                    .iter()
                    .map(|app| shortcuts::app_key(&app.id))
                    .collect::<Vec<_>>();
                let global = global_shortcuts::actions()
                    .into_iter()
                    .map(|action| action.key());
                for key in shortcuts::all_keys().chain(own).chain(global) {
                    prefs.stage(&key, "");
                }
            }
            _ => {}
        }
    }

    /// The saved themes.
    fn click_theme(&mut self, act: Act) {
        let Some(prefs) = self.prefs() else {
            return;
        };
        match act {
            Act::SaveTheme => {
                let result = themes::save();
                match result {
                    Ok(name) => prefs.notify(i18n::fill("Saved as {}", &[&name.to_string()]), true),
                    Err(error) => prefs.notify(
                        i18n::fill("Could not save: {}", &[&error.to_string()]),
                        false,
                    ),
                }
            }
            Act::ApplyTheme(index) => self.apply_theme(index),
            Act::DeleteTheme(index) => {
                let result = themes::saved()
                    .get(index)
                    .map_or(Ok(()), |name| themes::delete(name));
                if let Err(error) = result {
                    prefs.notify(
                        i18n::fill("Could not remove: {}", &[&error.to_string()]),
                        false,
                    );
                }
            }
            _ => {}
        }
    }

    /// Networks and Bluetooth.
    fn click_connection(&mut self, act: Act) {
        let Some(prefs) = self.prefs() else {
            return;
        };
        match act {
            Act::WifiPower(on) => {
                prefs.job = Some(job(move || {
                    let error = network::set_wifi(on).err();
                    (Loaded::Network(network::read()), error)
                }));
            }
            Act::Wifi(index) => {
                let Some(wifi) = prefs.cache.network.as_ref().and_then(|n| n.wifi.get(index))
                else {
                    return;
                };
                let (ssid, secure) = (wifi.ssid.clone(), wifi.secure);
                prefs.password.clear();
                prefs.wifi = Some(ssid);
                if secure {
                    prefs.focus = Some(Field::Password);
                } else {
                    self.connect_wifi();
                }
            }
            Act::WifiConnect => self.connect_wifi(),
            Act::Device(device, up) => {
                prefs.job = Some(job(move || {
                    let error = network::set_device(&device, up).err();
                    (Loaded::Network(network::read()), error)
                }));
            }
            Act::BluetoothPower(on) => {
                prefs.job = Some(job(move || {
                    let error = network::bluetooth_power(on).err();
                    (Loaded::Bluetooth(network::bluetooth()), error)
                }));
            }
            Act::BluetoothDevice(address, connect) => {
                prefs.job = Some(job(move || {
                    let error = network::bluetooth_connect(&address, connect).err();
                    (Loaded::Bluetooth(network::bluetooth()), error)
                }));
            }
            Act::BluetoothScan => {
                prefs.notify("Searching for 10 seconds".to_string(), true);
                prefs.job = Some(job(|| {
                    let error = network::bluetooth_scan().err();
                    (Loaded::Bluetooth(network::bluetooth()), error)
                }));
            }
            Act::BluetoothPair(address) => {
                prefs.job = Some(job(move || {
                    let error = network::bluetooth_pair(&address).err();
                    (Loaded::Bluetooth(network::bluetooth()), error)
                }));
            }
            Act::BluetoothForget(address) => {
                prefs.job = Some(job(move || {
                    let error = network::bluetooth_forget(&address).err();
                    (Loaded::Bluetooth(network::bluetooth()), error)
                }));
            }
            _ => {}
        }
    }

    /// What assistants are allowed.
    fn click_assistants(&mut self, act: Act) {
        match act {
            Act::AssistantLog => {
                let mut command = self.client_command("xdg-open");
                command.arg(development::log_path());
                match command.detach() {
                    Ok(_) => self.expect_window(),
                    Err(error) => eprintln!("cannot open the log: {error}"),
                }
            }
            Act::ForgetGame(app) => {
                self.services.development.mark_game(app, false);
            }
            Act::ForgetFilter(id) => {
                if let Err(error) = filters::remove(id) {
                    eprintln!("cannot forget a filter: {error}");
                }
            }
            Act::ForgetAssistant(program) => {
                self.services.development.remember(program, false);
            }
            Act::ShowAssistants => self.toggle_flyout(Kind::Assistants, None),
            _ => {}
        }
    }

    /// Updates and what installs from the terminal.
    fn click_software(&mut self, act: Act) {
        let Some(prefs) = self.prefs() else {
            return;
        };
        match act {
            Act::CheckUpdates => self.services.updates.check(),
            Act::InstallUpdates => self.services.updates.install(updates::Kind::Zzzyra),
            Act::InstallPrograms => self.services.updates.install(updates::Kind::Programs),
            Act::UpdateNews => {
                let mut command = self.client_command("xdg-open");
                command.arg(updates::news());
                match command.detach() {
                    Ok(_) => self.expect_window(),
                    Err(error) => eprintln!("cannot open the news: {error}"),
                }
            }
            Act::Update(system) => {
                let command = if system {
                    "zzzyra-update"
                } else {
                    "sudo pacman -Syu"
                };
                self.run_in_terminal(command);
            }
            Act::IconPack(index) => {
                let Some(pack) = system::ICON_PACKS.get(index) else {
                    return;
                };
                if pack.installed() {
                    prefs.stage(settings::ICON_THEME, pack.theme);
                } else {
                    self.run_in_terminal(&format!("sudo pacman -S --needed {}", pack.package));
                }
            }
            _ => {}
        }
    }
}
