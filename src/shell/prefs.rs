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
    services::autostart,
    services::color,
    services::face,
    services::filters,
    services::global_shortcuts,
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
}

pub const PAGES: [(&str, &str); 21] = [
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
];

pub enum Loaded {
    Network(Network),
    Bluetooth(Result<Bluetooth, String>),
    Screen {
        monitors: Vec<(String, String, Vec<String>)>,
        brightness: Option<usize>,
    },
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
    Mode(usize),
    Profile(usize),
    Output,
    Input,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Field {
    Search,
    Script,
    Password,
    Dropdown,
    CustomDate,
}

#[derive(Clone, PartialEq)]
pub enum Act {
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
}

#[derive(Default)]
pub struct Prefs {
    pub page: usize,
    pub scroll: i32,
    pub overflow: i32,
    pub search: Input,
    pub script: Input,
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
            page::KEYBOARD => self.preview(),
            page::LANGUAGE => system::prefetch_lists(),
            page::APPLICATIONS => self.job = Some(job(|| (startup(None), None))),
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
            Menu::FramegenFps => choices(&settings::FRAMEGEN_FPS_KIND),
            Menu::FramegenQuality => choices(&settings::FRAMEGEN_QUALITY),
        }
    }
}

fn choices(setting: &settings::Setting) -> Vec<(String, String)> {
    let options = setting.options.iter().enumerate();
    options
        .map(|(index, label)| (i18n::tr(label).to_string(), index.to_string()))
        .collect()
}

fn programs() -> Vec<(String, String, String)> {
    apps::list()
        .iter()
        .filter(|app| !app.exec.is_empty())
        .map(|app| (app.name.clone(), app.exec.clone(), app.icon.clone()))
        .collect()
}

pub use crate::services::process::installed;

pub fn index_of(setting: &'static Setting) -> usize {
    settings::ALL
        .iter()
        .position(|other| std::ptr::eq(*other, setting))
        .unwrap_or(0)
}

/// Each setting has a single page; others may link to it.
fn page_settings(page: usize) -> Vec<&'static Setting> {
    use settings::*;
    match page {
        page::APPEARANCE => vec![&THEME, &ACCENT, &HUE, &TEXT_SCALE],
        page::DESKTOP => vec![
            &WALLPAPER,
            &DESKTOP_ICONS,
            &ICON_SIZE,
            &MENU_SIZE,
            &MENU_VIEW,
            &MENU_PLACE,
            &MENU_NEW,
            &TRAY_NETWORK,
            &TRAY_BATTERY,
            &TRAY_CLIPBOARD,
            &TRAY_NOTIFICATIONS,
            &TRAY_VOLUME,
            &TRAY_POWER,
            &TRAY_MICROPHONE,
        ],
        page::SCREEN => vec![&SCALE, &NIGHT, &WARMTH, &settings::BRIGHTNESS],
        page::KEYBOARD => vec![&REPEAT_RATE, &REPEAT_DELAY, &SWITCH],
        page::MOUSE => vec![&SCROLL, &SPEED, &ACCEL, &LEFT_HANDED, &TAP, &CURSOR_SIZE],
        page::WINDOWS => vec![
            &FOCUS,
            &TITLE_DOUBLE,
            &DESKTOPS,
            &TILING_FEATURE,
            &TILING,
            &OVERVIEW,
        ],
        page::APPLICATIONS => vec![&TERMINAL],
        page::SOUND => vec![&SOUNDS],
        page::FRAMEGEN => vec![
            &FRAMEGEN,
            &FRAMEGEN_MODE,
            &FRAMEGEN_TARGET,
            &FRAMEGEN_LIMIT,
            &FRAMEGEN_LIMITED,
            &FRAMEGEN_EARLY,
            &FRAMEGEN_TIMES,
            &FRAMEGEN_QUALITY,
            &FRAMEGEN_QUEUE,
            &FRAMEGEN_VSYNC,
            &FRAMEGEN_FPS,
            &FRAMEGEN_FPS_KIND,
        ],
        page::NOTIFICATIONS => vec![&DISTURB],
        page::UPDATES => vec![&UPDATES],
        page::DEVELOPMENT => vec![
            &DEVELOPMENT,
            &DEV_SERVER,
            &DEV_TIME,
            &DEV_INJECTION_TIME,
            &DEV_LOGS,
            &DEV_STATE,
            &DEV_SCREEN,
            &DEV_APPLICATIONS,
            &DEV_ELEMENTS,
            &DEV_INPUT,
            &DEV_FORCE_INPUT,
            &DEV_SETTINGS,
            &DEV_COMMANDS,
            &DEV_INJECTION,
            &DEV_ADMINISTRATOR,
            &DEV_ADMINISTRATOR_TIME,
        ],
        page::POWER => vec![&BLANK, &SUSPEND, &LOCK, &LOCK_SLEEP],
        page::LANGUAGE => vec![&CLOCK, &DATE],
        page::SCREENSHOT => vec![&SHOT_SAVE, &SHOT_COPY, &SHOT_DELAY, &HISTORY],
        page::EFFECTS => vec![&MOTION, &MOTION_SPEED, &ANIMATION, &BLUR, &GLASS],
        page::ACCESSIBILITY => vec![&CONTRAST],
        _ => Vec::new(),
    }
}

/// Some games only take a new pace well from the start.
const RESTART: &str = "Applied to the open game. Restarting it gives a better result.";

const FACE: &str = "face";

fn page_texts(page: usize) -> &'static [&'static str] {
    match page {
        page::APPEARANCE => &[settings::ICON_THEME, settings::GTK_THEME],
        page::MOUSE => &[settings::CURSOR_THEME],
        page::POWER => &[FACE],
        page::DESKTOP => &[settings::PICTURE],
        page::LANGUAGE => &[
            settings::LANGUAGE,
            settings::REGION,
            settings::TIMEZONE,
            settings::CUSTOM_DATE,
        ],
        _ => &[],
    }
}

fn on_page(page: usize, key: &str) -> bool {
    page_settings(page).iter().any(|setting| setting.key == key)
        || page_texts(page).contains(&key)
        || match page {
            page::SCREEN => {
                key == "primary-monitor"
                    || ["mode-", "rotation-", "profile-"]
                        .iter()
                        .any(|prefix| key.starts_with(prefix))
            }
            page::KEYBOARD => key == settings::LAYOUTS,
            page::SHORTCUTS => {
                key.starts_with("shortcut-")
                    || key.starts_with(shortcuts::APP_PREFIX)
                    || key.starts_with(shortcuts::GLOBAL_PREFIX)
            }
            _ => false,
        }
}

/// What the Apply button of a page saves. A theme, picked in Appearance, also
/// changes settings that live elsewhere.
fn applies(page: usize, key: &str) -> bool {
    on_page(page, key)
        || (page == page::APPEARANCE && themes::holds(key))
        // Its shortcut is also there.
        || (page == page::FRAMEGEN
            && shortcuts::index_of(shortcuts::Command::Framegen)
                .is_some_and(|index| key == shortcuts::key(index)))
}

fn input_only(key: &str) -> bool {
    page_settings(page::KEYBOARD)
        .iter()
        .chain(&page_settings(page::MOUSE))
        .any(|setting| setting.key == key && key != settings::CURSOR_SIZE.key)
        || key == settings::LAYOUTS
        || key.starts_with("shortcut-")
        || key.starts_with(shortcuts::APP_PREFIX)
}

pub fn resettable(page: usize) -> bool {
    !page_settings(page).is_empty()
}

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

    fn apply_theme(&mut self, index: usize) {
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
        if keys.iter().any(|key| !input_only(key)) {
            self.refresh_look();
        }
        if let Some(prefs) = self.prefs() {
            prefs.load();
        }
    }

    fn apply_pending(&mut self) {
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

    fn change_face(&mut self, source: String) {
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let _ = sender.send(face::set(&source));
            wake();
        });
        if let Some(prefs) = self.prefs() {
            prefs.face = Some(receiver);
        }
    }

    fn open_notice(&mut self, name: &str) {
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

    fn advance_face(&mut self) {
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
    fn recommend_framegen(&mut self) {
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

    fn advance_recommended(&mut self) {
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

    fn pick(&mut self, menu: Menu, value: String) {
        match menu {
            Menu::Output => return audio::set(Action::Default(Target::Speaker, value)),
            Menu::Input => return audio::set(Action::Default(Target::Microphone, value)),
            Menu::Program => return self.add_start(&value),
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
            | Menu::OfflineGame => None,
        };
        if let Some(key) = key {
            prefs.stage(&key, value);
        }
    }

    fn add_start(&mut self, command: &str) {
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
    fn open_apps(&self) -> Vec<String> {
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
            Act::Open(menu) => {
                let mut items = prefs.items(menu);
                let mut icons = match menu {
                    Menu::Program => programs().into_iter().map(|(.., icon)| icon).collect(),
                    Menu::Shortcut | Menu::Framegen | Menu::OfflineGame => {
                        apps::list().iter().map(|app| app.icon.clone()).collect()
                    }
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
                });
            }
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
            Act::ForgetRule(index) => {
                if let Some(app) = rules::apps().get(index) {
                    rules::set(app, &Default::default());
                }
            }
            Act::ForgetFramegen(app) => {
                self.framegen_mark(&app, false);
            }
            Act::Recommend => self.recommend_framegen(),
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
            Act::ClearHistory => self.clipboard.history.clear(),
            Act::ClearNotifications => self.services.notifications.clear(),
            Act::Reload => prefs.load(),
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
            Act::CheckUpdates => self.services.updates.check(),
            Act::InstallUpdates => self.services.updates.install(updates::Kind::Zzzyra),
            Act::InstallPrograms => self.services.updates.install(updates::Kind::Programs),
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
            Act::UpdateNews => {
                let mut command = self.client_command("xdg-open");
                command.arg(updates::NEWS);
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
        }
    }

    fn run_in_terminal(&mut self, command: &str) {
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

    fn connect_wifi(&mut self) {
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

    fn capabilities(&self) -> Capabilities {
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

    fn advance_picker(&mut self) {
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
                        (name, wallpaper::drawn(look.wallpaper)),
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

    fn step_slider(&mut self, index: usize, forward: bool) {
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

    fn navigate(&mut self, key: Keysym, mods: u32) -> bool {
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

    fn begin_drag(&mut self, knob: Knob, position: Point<f64, Logical>) {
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
        if let Some(dropdown) = &mut prefs.dropdown {
            let last = dropdown.matches().len().saturating_sub(1);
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

    fn field_changed(&mut self) {
        let Some(prefs) = self.prefs() else {
            return;
        };
        prefs.revision += 1;
        match prefs.focus {
            Some(Field::CustomDate) => {
                let format = prefs.custom.text().to_string();
                prefs.stage(settings::CUSTOM_DATE, format);
            }
            Some(Field::Script | Field::Password) => {}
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
