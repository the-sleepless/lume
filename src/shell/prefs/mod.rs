use crate::core::framegen;
use crate::core::wake::wake;
use crate::i18n;
use crate::services::development;
use crate::services::process::Detach;
use crate::services::updates;
use crate::shell::flyout::Kind;
use std::{collections::BTreeMap, process::Command, sync::mpsc, thread, time::Instant};

use smithay::{
    input::keyboard::{Keysym, XkbConfig},
    output::Scale,
    utils::{Logical, Point},
};

use crate::{
    services::apps,
    services::audio::{self, Action, Target},
    services::autoinject,
    services::autostart,
    services::color,
    services::face,
    services::filters,
    services::global_shortcuts,
    services::launching,
    services::network::{self, Bluetooth, Network},
    services::notify,
    services::picker,
    services::rules,
    services::settings,
    services::settings::Setting,
    services::shortcuts,
    services::system,
    services::themes,
    shell::confirm::risky,
    shell::decor::title_and_app,
    shell::input::{Edit, Input, Style},
    shell::wallpaper,
    state::Lume,
};

mod act;
mod apply;
mod catalog;
mod inject;
mod keys;

use catalog::*;
pub use catalog::{index_of, resettable};

pub use inject::Dialog;

pub mod page {
    pub const APPEARANCE: usize = 0;
    pub const DESKTOP: usize = 1;
    pub const SCREEN: usize = 2;
    pub const KEYBOARD: usize = 3;
    pub const MOUSE: usize = 4;
    pub const SHORTCUTS: usize = 5;
    pub const WINDOWS: usize = 6;
    pub const NOTIFICATIONS: usize = 7;
    pub const NETWORK: usize = 8;
    pub const BLUETOOTH: usize = 9;
    pub const SOUND: usize = 10;
    pub const POWER: usize = 11;
    pub const APPLICATIONS: usize = 12;
    pub const LANGUAGE: usize = 13;
    pub const ACCESSIBILITY: usize = 14;
    pub const ABOUT: usize = 15;
    pub const EFFECTS: usize = 16;
    pub const SCREENSHOT: usize = 17;
    pub const FRAMEGEN: usize = 18;
    pub const UPDATES: usize = 19;
    pub const DEVELOPMENT: usize = 20;
    pub const LAUNCHING: usize = 21;
    pub const INJECTION: usize = 22;
}

pub const PAGES: [(&str, &str); 23] = [
    ("Appearance", "contrast"),
    ("Desktop", "desktop"),
    ("Display", "display"),
    ("Keyboard", "keyboard"),
    ("Mouse and touchpad", "mouse"),
    ("Shortcuts", "key"),
    ("Windows", "window"),
    ("Notifications", "bell"),
    ("Network", "network"),
    ("Bluetooth", "bluetooth"),
    ("Sound", "volume"),
    ("Account and power", "bolt"),
    ("Applications", "flag"),
    ("Language and region", "globe"),
    ("Accessibility", "access"),
    ("About", "info"),
    ("Effects & Animations", "sparkle"),
    ("Screenshot and clipboard", "capture"),
    ("Frame generation", "frames"),
    ("Updates", "update"),
    ("Developer", "assistant"),
    ("Opening apps", "open"),
    ("Auto inject", "code"),
];

pub enum Loaded {
    Network(Network),
    Bluetooth(Result<Bluetooth, String>),
    Screen {
        monitors: Vec<(String, String, Vec<String>)>,
        brightness: Option<usize>,
    },
    Injection(Vec<String>),
    Startup {
        entries: Vec<autostart::Entry>,
        services: Result<Vec<autostart::Service>, String>,
        stopped: Option<String>,
    },
    About {
        facts: Vec<(&'static str, String)>,
        devices: Vec<String>,
    },
}

pub type Job = mpsc::Receiver<(Loaded, Option<String>)>;

fn startup(stopped: Option<String>) -> Loaded {
    Loaded::Startup {
        entries: autostart::entries(),
        services: autostart::services(),
        stopped,
    }
}

fn job(work: impl FnOnce() -> (Loaded, Option<String>) + Send + 'static) -> Job {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let _ = sender.send(work());
        wake();
    });
    receiver
}

#[derive(Clone, Copy, PartialEq)]
pub enum Menu {
    Icons,
    Cursors,
    Gtk,
    Language,
    Region,
    Timezone,
    Layout,
    Program,
    Shortcut,
    /// An application to generate frames for.
    Framegen,
    FramegenFps,
    FramegenQuality,
    /// An application to mark as an offline game.
    OfflineGame,
    /// An application to add arguments to.
    Arguments,
    /// An application to load a library into.
    Injection,
    Mode(usize),
    Profile(usize),
    Output,
    Input,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Field {
    Search,
    Script,
    /// Arguments for every application and for the one being edited.
    Arguments,
    AppArguments,
    Password,
    Dropdown,
    CustomDate,
}

#[derive(Clone, PartialEq)]
pub enum Act {
    /// Opens the window of the application menu.
    MenuOptions,
    /// Saves the arguments of every application.
    SaveArguments,
    /// Edits, saves and removes those of one.
    EditArguments(String),
    SaveAppArguments,
    RemoveArguments(String),
    /// Whether assistants read this application, when only some are chosen.
    Assisted(String, bool),
    Apply,
    Discard,
    PickFile(&'static str),
    Legal(&'static str),
    Choose(&'static str, String),
    Page(usize),
    Set(usize, usize),
    Slide(Knob),
    Open(Menu),
    Pick(usize),
    Dismiss,
    Focus(Field),
    AddScript,
    Advanced,
    Start(String, bool),
    RemoveStart(String),
    Stop(String),
    Mute(Target),
    Brightness(i32),
    Record(usize),
    ResetShortcuts,
    RestoreShortcut(usize),
    RecordApp(String),
    /// The settings key of an action of a running application.
    RecordGlobal(String),
    ClearGlobal(String),
    /// Gives an action the keys its application suggested.
    AcceptGlobal(String, (u32, u32)),
    ClearApp(String),
    ForgetRule(usize),
    /// Stops generating frames for an application.
    ForgetFramegen(String),
    /// Measures the card and picks the options of frame generation for it.
    Recommend,
    PrimaryLayout(usize),
    RemoveLayout(usize),
    ResetPage(usize),
    Power(usize),
    EditPanels,
    SaveTheme,
    ApplyTheme(usize),
    DeleteTheme(usize),
    TestSound,
    ClearHistory,
    ClearNotifications,
    Reload,
    WifiPower(bool),
    Wifi(usize),
    WifiConnect,
    Device(String, bool),
    BluetoothPower(bool),
    BluetoothDevice(String, bool),
    BluetoothScan,
    BluetoothPair(String),
    BluetoothForget(String),
    /// Updates programs in the terminal, or the system on older versions.
    Update(bool),
    CheckUpdates,
    InstallUpdates,
    InstallPrograms,
    UpdateNews,
    AssistantLog,
    ShowAssistants,
    /// A program asks again before it connects.
    ForgetAssistant(String),
    ForgetFilter(u32),
    ForgetGame(String),
    IconPack(usize),
    /// Shows the system's libraries, or the user's.
    InjectTab(bool),
    InjectSwitch(bool),
    InjectRemove(String),
    InjectChoose,
    InjectCancel,
    InjectApply,
    Rotate(usize, usize),
    Primary(usize),
}

impl Act {
    fn dangerous(&self) -> bool {
        matches!(
            self,
            Act::Stop(_) | Act::RemoveStart(_) | Act::ResetPage(_) | Act::Power(_)
        )
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Knob {
    Setting(usize),
    Level(Target),
}

type Recommended = Result<Vec<(&'static Setting, usize)>, String>;

pub struct Dropdown {
    pub menu: Menu,
    pub items: Vec<(String, String)>,
    pub icons: Vec<String>,
    pub query: Input,
    pub first: usize,
    /// How many entries it shows, as last painted.
    pub rows: usize,
}

impl Dropdown {
    pub fn matches(&self) -> Vec<usize> {
        let query = apps::fold(self.query.text());
        (0..self.items.len())
            .filter(|&i| {
                apps::fold(i18n::tr(&self.items[i].0)).contains(&query)
                    || apps::fold(&self.items[i].1).contains(&query)
            })
            .collect()
    }
}

#[derive(Default, Clone, PartialEq)]
pub struct Capabilities {
    pub hardware: bool,
    pub pointer_speed: bool,
    pub left_handed: bool,
    pub tap: bool,
    pub max_scale: usize,
}

#[derive(Default)]
pub struct Cache {
    pub capabilities: Capabilities,
    pub entries: Vec<autostart::Entry>,
    pub services: Vec<autostart::Service>,
    pub services_error: Option<String>,
    pub facts: Vec<(&'static str, String)>,
    pub devices: Vec<String>,
    pub monitors: Vec<(String, String, Vec<String>)>,
    pub layouts: Vec<system::Layout>,
    pub preview: Vec<Vec<String>>,
    pub brightness: Option<usize>,
    pub network: Option<Network>,
    pub bluetooth: Option<Result<Bluetooth, String>>,
    pub history: usize,
    pub notifications: usize,
    pub unavailable: bool,
    pub displays: Vec<(String, Vec<String>, String)>,
    /// The account has a picture.
    pub face: bool,
    /// Applications whose library can no longer be loaded, and those that
    /// may not have one any more.
    pub broken: Vec<String>,
    pub refused: Vec<String>,
}

#[derive(Default)]
pub struct Prefs {
    pub inject: Option<Dialog>,
    pub inject_job: Option<mpsc::Receiver<bool>>,
    /// The "Advanced" tab of "Auto inject" is shown.
    pub inject_system: bool,
    pub page: usize,
    pub scroll: i32,
    pub overflow: i32,
    pub search: Input,
    pub script: Input,
    pub arguments: Input,
    /// The application whose arguments are being edited, and them.
    pub launching: Option<(String, Input)>,
    /// The system's own startup entries and services are being shown.
    pub advanced: bool,
    pub focus: Option<Field>,
    pub dropdown: Option<Dropdown>,
    pub face: Option<mpsc::Receiver<Result<(), String>>>,
    pub staged: BTreeMap<String, String>,
    /// The connections and the log of assistants, when they last changed.
    pub assistants: (usize, Vec<development::Entry>, u64),
    pub update: (updates::State, updates::State, u64),
    /// The options for this card, while it is measured.
    pub recommending: Option<mpsc::Receiver<Recommended>>,
    pub picking: Option<(&'static str, picker::Choice)>,
    pub custom: Input,
    pub thumbnails: std::collections::HashMap<String, Vec<u8>>,
    loading: Option<mpsc::Receiver<(String, Vec<u8>)>>,
    checked: Option<u64>,
    pub recording: Option<usize>,
    pub recording_app: Option<String>,
    pub recording_global: Option<String>,
    pub confirm: Option<Act>,
    pub trash: (usize, f32),
    pub drag: Option<(Knob, i32, i32)>,
    pub toast: Option<(String, bool, Instant)>,
    pub cache: Cache,
    pub revision: u64,
    pub cursor: Option<Act>,
    pub order: Vec<Act>,
    pub follow: bool,
    pub job: Option<Job>,
    pub brightness: Option<system::Brightness>,
    pub wifi: Option<String>,
    pub password: Input,
}

impl Prefs {
    fn focused_input(&mut self) -> &mut Input {
        match self.focus {
            Some(Field::Script) => &mut self.script,
            Some(Field::Arguments) => &mut self.arguments,
            Some(Field::AppArguments) => match &mut self.launching {
                Some((_, field)) => field,
                None => &mut self.arguments,
            },
            Some(Field::Password) => &mut self.password,
            Some(Field::CustomDate) => &mut self.custom,
            _ => &mut self.search,
        }
    }

    pub fn value(&self, setting: &'static Setting) -> usize {
        self.staged
            .get(setting.key)
            .and_then(|value| value.parse().ok())
            .unwrap_or_else(|| setting.get())
    }

    pub fn read(&self, key: &str) -> String {
        self.staged
            .get(key)
            .cloned()
            .unwrap_or_else(|| self.saved(key))
    }

    /// The profile picture is kept by the account service, which does not say
    /// which file it came from.
    fn saved(&self, key: &str) -> String {
        match key {
            FACE if self.cache.face => i18n::tr("Chosen").to_string(),
            FACE => String::new(),
            _ => settings::read(key),
        }
    }

    pub fn stage(&mut self, key: &str, value: impl Into<String>) {
        let value = value.into();
        if self.saved(key) == value {
            self.staged.remove(key);
        } else {
            self.staged.insert(key.to_string(), value);
        }
        self.revision += 1;
    }

    pub fn largest(&self, setting: &'static Setting) -> usize {
        if std::ptr::eq(setting, &settings::SCALE) {
            self.cache.capabilities.max_scale.max(setting.min)
        } else {
            setting.max
        }
    }

    pub fn stage_value(&mut self, setting: &'static Setting, value: usize) {
        self.stage(setting.key, value.to_string());
    }

    pub fn pending(&self) -> usize {
        let searching = !self.search.is_empty();
        self.staged
            .keys()
            .filter(|key| searching || applies(self.page, key))
            .count()
    }

    pub fn layouts(&self) -> Vec<(String, String)> {
        settings::parse_layouts(&self.read(settings::LAYOUTS))
    }

    pub fn fade_trash(&mut self, hover: Option<&Act>) {
        match hover {
            Some(&Act::DeleteTheme(index)) => {
                if self.trash.0 != index {
                    self.trash = (index, 0.0);
                }
                self.trash.1 = (self.trash.1 + 0.12).min(1.0);
            }
            _ => self.trash.1 = (self.trash.1 - 0.12).max(0.0),
        }
    }

    fn load_thumbnails(&mut self, items: &[(String, String)]) {
        let paths: Vec<String> = items
            .iter()
            .map(|(_, path)| path.clone())
            .filter(|path| !path.is_empty() && !self.thumbnails.contains_key(path))
            .collect();
        if paths.is_empty() || self.loading.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            for path in paths {
                let pixels = wallpaper::thumbnail(&path).unwrap_or_default();
                if sender.send((path, pixels)).is_err() {
                    break;
                }
                wake();
            }
        });
        self.loading = Some(receiver);
    }

    pub fn new(page: usize) -> Self {
        let mut prefs = Prefs::default();
        prefs.cache.layouts = system::layouts();
        prefs.cache.face = face::stored();
        prefs.open(page);
        prefs
    }

    pub fn open(&mut self, page: usize) {
        self.page = page;
        self.custom = Input::new(self.read(settings::CUSTOM_DATE));
        self.scroll = 0;
        self.search.clear();
        self.focus = None;
        self.dropdown = None;
        self.recording = None;
        self.recording_app = None;
        self.recording_global = None;
        self.confirm = None;
        self.cursor = None;
        self.wifi = None;
        self.password.clear();
        self.inject = None;
        self.inject_system = false;
        self.load();
    }

    pub fn load(&mut self) {
        match self.page {
            page::NETWORK => {
                self.job = Some(job(|| (Loaded::Network(network::read()), None)));
            }
            page::BLUETOOTH => {
                self.job = Some(job(|| (Loaded::Bluetooth(network::bluetooth()), None)));
            }
            page::SCREEN => {
                self.job = Some(job(|| {
                    let screen = Loaded::Screen {
                        monitors: system::monitors(),
                        brightness: system::brightness()
                            .map(|(_, value, max)| (value as usize * 100) / max as usize),
                    };
                    (screen, None)
                }));
            }
            page::INJECTION => {
                self.job = Some(job(|| {
                    // An update of the package may have changed the system's.
                    autoinject::read();
                    (Loaded::Injection(autoinject::broken()), None)
                }));
            }
            page::KEYBOARD => self.preview(),
            page::LANGUAGE => system::prefetch_lists(),
            page::APPLICATIONS => self.job = Some(job(|| (startup(None), None))),
            page::LAUNCHING => {
                self.arguments = Input::new(settings::text(launching::GLOBAL));
                self.launching = None;
            }
            page::ABOUT => {
                self.job = Some(job(|| {
                    let about = Loaded::About {
                        facts: system::facts(),
                        devices: system::devices(),
                    };
                    (about, None)
                }));
            }
            _ => {}
        }
        self.revision += 1;
    }

    fn preview(&mut self) {
        let (layout, variant) = self
            .layouts()
            .first()
            .cloned()
            .unwrap_or_else(|| ("us".into(), String::new()));
        self.cache.preview = system::preview(&layout, &variant);
    }

    pub fn notify(&mut self, message: impl Into<String>, ok: bool) {
        self.toast = Some((message.into(), ok, Instant::now()));
        self.revision += 1;
    }

    pub fn recording_shortcut(&self) -> bool {
        self.recording.is_some() || self.recording_app.is_some() || self.recording_global.is_some()
    }

    fn record_app(&mut self, app: &str, mods: u32, sym: u32) {
        let apps = apps::list();
        let others = apps::shortcuts(&apps, &|key| self.read(key));
        match shortcuts::propose_app(app, mods, sym, &others, &|key| self.read(key)) {
            Ok((key, value)) => self.stage(&key, value),
            Err(error) => self.notify(error, false),
        }
    }

    fn record_global(&mut self, key: String, mods: u32, sym: u32) {
        let apps = apps::list();
        let launchers = apps::shortcuts(&apps, &|key| self.read(key));
        let others: Vec<(String, (u32, u32))> = global_shortcuts::actions()
            .into_iter()
            .filter(|action| action.key() != key)
            .filter_map(|action| {
                let binding = shortcuts::decode(&self.read(&action.key()))?;
                Some((action.description, binding))
            })
            .collect();
        match shortcuts::propose_global(mods, sym, &launchers, &others, &|key| self.read(key)) {
            Ok(value) => self.stage(&key, value),
            Err(error) => self.notify(error, false),
        }
    }

    fn items(&self, menu: Menu) -> Vec<(String, String)> {
        let system_default = ("System default".to_string(), String::new());
        let named = |list: Vec<String>| {
            std::iter::once(system_default.clone())
                .chain(list.into_iter().map(|name| (name.clone(), name)))
                .collect()
        };
        match menu {
            Menu::Icons => named(system::icon_themes()),
            Menu::Cursors => named(system::cursor_themes()),
            Menu::Gtk => named(system::gtk_themes()),
            Menu::Language | Menu::Region => named(system::locales()),
            Menu::Timezone => named(system::timezones()),
            Menu::Output => audio::read()
                .0
                .outputs
                .iter()
                .map(|d| (d.description.clone(), d.name.clone()))
                .collect(),
            Menu::Input => audio::read()
                .0
                .inputs
                .iter()
                .map(|d| (d.description.clone(), d.name.clone()))
                .collect(),
            Menu::Layout => self
                .cache
                .layouts
                .iter()
                .map(|l| (l.name.clone(), format!("{}:{}", l.layout, l.variant)))
                .collect(),
            Menu::Mode(index) => self
                .cache
                .displays
                .get(index)
                .map(|(_, modes, _)| modes.iter().map(|m| (m.clone(), m.clone())).collect())
                .unwrap_or_default(),
            Menu::Profile(_) => std::iter::once(("None".to_string(), String::new()))
                .chain(color::profiles().into_iter().map(|path| {
                    let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                    (name, path)
                }))
                .collect(),
            Menu::Program => programs()
                .into_iter()
                .map(|(name, exec, _)| (name, exec))
                .collect(),
            Menu::Shortcut => apps::list()
                .iter()
                .map(|app| (app.name.clone(), app.id.clone()))
                .collect(),
            Menu::Framegen | Menu::OfflineGame => apps::list()
                .iter()
                .map(|app| (app.name.clone(), framegen::key_of(app)))
                .collect(),
            Menu::Arguments | Menu::Injection => apps::list()
                .iter()
                .filter(|app| !apps::own(&app.id))
                .map(|app| (app.name.clone(), app.id.clone()))
                .collect(),
            Menu::FramegenFps => choices(&settings::FRAMEGEN_FPS_KIND),
            Menu::FramegenQuality => choices(&settings::FRAMEGEN_QUALITY),
        }
    }
}

pub use crate::services::process::installed;

fn prefs_error(state: &mut Lume, message: String) {
    if let Some(prefs) = state.prefs() {
        prefs.notify(message, false);
    }
}

impl Lume {
    pub fn prefs(&mut self) -> Option<&mut Prefs> {
        self.shell.settings.as_mut().map(|window| &mut window.prefs)
    }

    pub fn persist(&mut self) {
        if let Err(error) = settings::save() {
            prefs_error(
                self,
                i18n::fill("Could not save: {}", &[&error.to_string()]),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_has_one_page() {
        let shown = |key: &str| (0..PAGES.len()).filter(|&page| on_page(page, key)).count();
        for setting in settings::ALL {
            // Chosen in the screenshot tool itself.
            let expected = usize::from(setting.key != settings::SHOT_EDIT.key);
            assert_eq!(shown(setting.key), expected, "{}", setting.key);
        }
        for key in (0..PAGES.len()).flat_map(page_texts) {
            assert_eq!(shown(key), 1, "{key}");
        }
    }

    #[test]
    fn a_theme_applies_whole_from_its_page() {
        for key in [settings::WALLPAPER.key, settings::CURSOR_THEME] {
            assert!(applies(page::APPEARANCE, key), "{key}");
            assert!(!applies(page::KEYBOARD, key), "{key}");
        }
    }

    #[test]
    fn only_keyboard_and_pointer_settings_keep_the_painted_art() {
        for key in [
            settings::LAYOUTS,
            settings::REPEAT_RATE.key,
            settings::SPEED.key,
            "shortcut-terminal",
        ] {
            assert!(input_only(key), "{key}");
        }
        for key in [
            settings::THEME.key,
            settings::ACCENT.key,
            settings::ICON_THEME,
            settings::CURSOR_SIZE.key,
            settings::PICTURE,
        ] {
            assert!(!input_only(key), "{key}");
        }
    }
}
