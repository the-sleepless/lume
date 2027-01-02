use crate::services::development;
use crate::services::sync::lock;
use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
    },
};

pub struct Setting {
    pub key: &'static str,
    value: AtomicUsize,
    default: usize,
    pub min: usize,
    pub max: usize,
    pub step: usize,
    pub options: &'static [&'static str],
}

impl Setting {
    const fn choice(key: &'static str, default: usize, options: &'static [&'static str]) -> Self {
        Self {
            key,
            value: AtomicUsize::new(default),
            default,
            min: 0,
            max: options.len() - 1,
            step: 1,
            options,
        }
    }

    const fn range(key: &'static str, default: usize, min: usize, max: usize, step: usize) -> Self {
        Self {
            key,
            value: AtomicUsize::new(default),
            default,
            min,
            max,
            step,
            options: &[],
        }
    }

    pub fn get(&self) -> usize {
        self.value.load(Ordering::Relaxed)
    }

    pub fn set(&self, value: usize) {
        self.value
            .store(value.clamp(self.min, self.max), Ordering::Relaxed);
    }

    pub fn default_value(&self) -> usize {
        self.default
    }
}

const THEMES: &[&str] = &["Dark", "Light", "Automatic"];
const STYLES: &[&str] = &["Beacon", "Graphite"];
const ACCENT_NAMES: &[&str] = &[
    "Blue-purple",
    "Purple",
    "Blue",
    "Green",
    "Pink",
    "Custom",
    "White",
];
/// The accent the default look is drawn with.
pub const WHITE_ACCENT: usize = 6;
const WALLPAPERS: &[&str] = &["Night", "Dawn", "Gradient"];
const CLOCKS: &[&str] = &["24-hour", "12-hour", "Automatic"];
const DATES: &[&str] = &[
    "Words",
    "Day/month/year",
    "Year-month-day",
    "Month/day/year",
    "Automatic",
    "Custom",
];

pub static THEME: Setting = Setting::choice("theme", 0, THEMES);
pub static STYLE: Setting = Setting::choice("style", 0, STYLES);
pub static ACCENT: Setting = Setting::choice("accent", WHITE_ACCENT, ACCENT_NAMES);
pub static HUE: Setting = Setting::range("hue", 250, 0, 359, 1);
pub static WALLPAPER: Setting = Setting::choice("wallpaper", 0, WALLPAPERS);
pub static CLOCK: Setting = Setting::choice("clock", 2, CLOCKS);
pub static DATE: Setting = Setting::choice("date", 4, DATES);
pub static MOTION: Setting = Setting::choice("animations", 1, &["Off", "On"]);
pub static MOTION_SPEED: Setting = Setting::range("animation-speed", 100, 50, 200, 10);
pub static GLASS: Setting = Setting::range("opacity", 80, 40, 98, 2);
pub static SCALE: Setting = Setting::range("scale", 100, 100, 200, 5);
pub static TEXT_SCALE: Setting = Setting::range("text-scale", 100, 80, 200, 5);
pub static NIGHT: Setting = Setting::choice("night-light", 0, &["Off", "On", "From 19:00 to 7:00"]);
/// For monitors without a backlight, dimmed in the picture itself.
pub static BRIGHTNESS: Setting = Setting::range("brightness", 75, 25, 100, 5);
pub static WARMTH: Setting = Setting::range("temperature", 4000, 2000, 6000, 100);
pub static BLUR: Setting = Setting::range("blur", 50, 0, 100, 10);
pub static ANIMATION: Setting = Setting::choice("animation", 0, &["Zoom", "Slide", "Fade"]);
pub static DESKTOP_ICONS: Setting = Setting::choice("desktop-icons", 0, &["No", "Yes"]);
pub static ICON_SIZE: Setting =
    Setting::choice("desktop-icon-size", 1, &["Small", "Medium", "Large"]);
pub static DESKTOPS: Setting = Setting::range("desktops", 4, 1, 6, 1);
pub static TILING: Setting = Setting::choice("tiling", 0, &["Off", "On"]);
pub static TILING_FEATURE: Setting = Setting::choice("tiling-feature", 1, &["Off", "On"]);
pub static OVERVIEW: Setting = Setting::choice("overview", 1, &["Off", "On"]);
pub static REPEAT_RATE: Setting = Setting::range("repeat-rate", 25, 5, 60, 1);
pub static REPEAT_DELAY: Setting = Setting::range("repeat-delay", 300, 150, 1000, 50);
pub static SWITCH: Setting = Setting::choice(
    "switch-layout",
    0,
    &["Alt+Shift", "Super+Space", "Caps Lock"],
);
pub static SCROLL: Setting = Setting::choice("scrolling", 0, &["Normal", "Inverted"]);
pub static SPEED: Setting = Setting::range("speed", 50, 0, 100, 5);
pub static ACCEL: Setting = Setting::choice("acceleration", 0, &["Adaptive", "Flat"]);
pub static LEFT_HANDED: Setting = Setting::choice("left-handed", 0, &["No", "Yes"]);
pub static TAP: Setting = Setting::choice("tap", 1, &["No", "Yes"]);
pub static CURSOR_SIZE: Setting = Setting::range("cursor-size", 24, 16, 64, 8);
pub static FOCUS: Setting = Setting::choice("focus", 0, &["On click", "Follows the mouse"]);
pub static TITLE_DOUBLE: Setting =
    Setting::choice("double-click", 0, &["Maximize", "Minimize", "Nothing"]);
pub static BLANK: Setting = Setting::choice(
    "screen-off",
    0,
    &["Never", "1 minute", "5 minutes", "10 minutes", "30 minutes"],
);
pub static SUSPEND: Setting = Setting::choice(
    "suspend-after",
    0,
    &["Never", "15 minutes", "30 minutes", "1 hour", "2 hours"],
);

pub static LOCK: Setting = Setting::choice(
    "lock-after",
    0,
    &["Never", "1 minute", "5 minutes", "10 minutes", "30 minutes"],
);
pub static LOCK_SLEEP: Setting = Setting::choice("lock-on-suspend", 1, &["No", "Yes"]);
pub static HISTORY: Setting = Setting::choice("clipboard-history", 1, &["No", "Yes"]);
pub static SOUNDS: Setting = Setting::choice("sounds", 1, &["No", "Yes"]);
pub static DISTURB: Setting = Setting::choice("do-not-disturb", 0, &["No", "Yes"]);
/// Which Electron and Chromium applications open ready for assistants to read.
pub static ACCESSIBLE: Setting =
    Setting::choice("assistant-reading", 0, &["Off", "All apps", "Chosen apps"]);
pub static DISTURB_FOR: Setting = Setting::choice(
    "disturb-for",
    0,
    &[
        "Until turned off",
        "30 minutes",
        "1 hour",
        "4 hours",
        "8 hours",
    ],
);
pub static DISTURB_IN: Setting =
    Setting::choice("disturb-in", 0, &["Off", "30 minutes", "1 hour", "4 hours"]);
pub static DISTURB_SCHEDULE: Setting = Setting::choice("disturb-schedule", 0, &["No", "Yes"]);
/// Times of the day in quarters of an hour.
pub static DISTURB_FROM: Setting = Setting::range("disturb-from", 88, 0, 95, 1);
pub static DISTURB_TO: Setting = Setting::range("disturb-to", 28, 0, 95, 1);
pub static SHADOWS: Setting = Setting::choice("shadows", 1, &["No", "Yes"]);
pub static CONTRAST: Setting = Setting::choice("contrast", 0, &["Normal", "High"]);
pub static SHOT_SAVE: Setting = Setting::choice("screenshot-save", 1, &["No", "Yes"]);
pub static SHOT_COPY: Setting = Setting::choice("screenshot-copy", 1, &["No", "Yes"]);
pub static SHOT_DELAY: Setting = Setting::choice(
    "screenshot-delay",
    0,
    &["No delay", "1 s", "3 s", "5 s", "10 s"],
);
pub const SHOT_DELAY_SECONDS: [u64; 5] = [0, 1, 3, 5, 10];

pub static SHOT_EDIT: Setting = Setting::choice("shot-edit", 0, &["No", "Yes"]);
pub static FRAMEGEN: Setting = Setting::choice("framegen", 0, &["Off", "On"]);
pub static FRAMEGEN_MODE: Setting =
    Setting::choice("framegen-mode", 0, &["Fixed rate", "Adaptive rate"]);
pub static FRAMEGEN_TARGET: Setting = Setting::range("framegen-target", 120, 60, 240, 5);
/// The most frames per second the game itself may draw.
pub static FRAMEGEN_LIMIT: Setting = Setting::range("framegen-limit", 60, 30, 120, 5);
/// Off, only the game's own limit counts.
pub static FRAMEGEN_LIMITED: Setting = Setting::choice("framegen-limited", 1, &["Off", "On"]);
/// Frames shown for each one of the game, with a fixed rate.
pub static FRAMEGEN_TIMES: Setting = Setting::choice("framegen-times", 0, &["2x", "3x", "4x"]);
/// How much work the search of the motion is.
pub static FRAMEGEN_QUALITY: Setting = Setting::choice(
    "framegen-quality",
    1,
    &["Performance", "Balanced", "Quality"],
);
/// Shown frames that everything waits for besides, to absorb a late one.
pub static FRAMEGEN_QUEUE: Setting = Setting::choice("framegen-queue", 0, &["0", "1", "2", "3"]);
/// Off, frames are shown at once, even in the middle of a refresh.
pub static FRAMEGEN_VSYNC: Setting = Setting::choice("framegen-vsync", 1, &["Off", "On"]);
/// The game is held before it draws a frame, not after.
pub static FRAMEGEN_EARLY: Setting = Setting::choice("framegen-early", 0, &["Off", "On"]);
pub static FRAMEGEN_FPS: Setting = Setting::choice("framegen-fps", 1, &["Off", "On"]);
pub static FRAMEGEN_FPS_KIND: Setting = Setting::choice(
    "framegen-fps-kind",
    0,
    &["Real | Generated", "Real", "Generated"],
);
const LEVELS: &[&str] = &["Off", "Ask", "Allow"];
const TIMES: &[&str] = &[
    "Never",
    "30 minutes",
    "1 hour",
    "4 hours",
    "With the session",
];

// These come from a file of the administrator's: see `services::development`.
pub static DEVELOPMENT: Setting = Setting::choice("development", 0, &["Off", "On"]);
pub static DEV_SERVER: Setting = Setting::choice("development-server", 0, &["Off", "On"]);
pub static DEV_TIME: Setting = Setting::choice("development-time", 0, TIMES);
pub static DEV_INJECTION_TIME: Setting = Setting::choice("development-injection-time", 0, TIMES);
pub static DEV_LOGS: Setting = Setting::choice("development-logs", 0, LEVELS);
pub static DEV_STATE: Setting = Setting::choice("development-state", 0, LEVELS);
pub static DEV_SCREEN: Setting = Setting::choice("development-screen", 0, LEVELS);
pub static DEV_APPLICATIONS: Setting = Setting::choice("development-applications", 0, LEVELS);
pub static DEV_ELEMENTS: Setting = Setting::choice("development-elements", 0, LEVELS);
pub static DEV_INPUT: Setting = Setting::choice("development-input", 0, LEVELS);
pub static DEV_FORCE_INPUT: Setting = Setting::choice("development-force-input", 0, LEVELS);
pub static DEV_SETTINGS: Setting = Setting::choice("development-settings", 0, LEVELS);
pub static DEV_COMMANDS: Setting = Setting::choice("development-commands", 0, LEVELS);
pub static DEV_INJECTION: Setting = Setting::choice("development-injection", 0, LEVELS);
pub static DEV_ADMINISTRATOR: Setting = Setting::choice("development-administrator", 0, LEVELS);
/// Allow for the administrator goes back to Ask. Until the session ends, unless
/// the user wants more.
pub static DEV_ADMINISTRATOR_TIME: Setting =
    Setting::choice("development-administrator-time", 4, TIMES);

/// What is done about new versions of the system.
pub static UPDATES: Setting =
    Setting::choice("updates", 0, &["When I check", "Remind me", "Automatic"]);
pub static TRAY_NETWORK: Setting = Setting::choice("tray-network", 1, &["No", "Yes"]);
pub static TRAY_BATTERY: Setting = Setting::choice("tray-battery", 1, &["No", "Yes"]);
pub static TRAY_CLIPBOARD: Setting = Setting::choice("tray-clipboard", 1, &["No", "Yes"]);
pub static TRAY_NOTIFICATIONS: Setting = Setting::choice("tray-notifications", 1, &["No", "Yes"]);
pub static TRAY_VOLUME: Setting = Setting::choice("tray-volume", 1, &["No", "Yes"]);
pub static TRAY_MICROPHONE: Setting = Setting::choice("tray-microphone", 1, &["No", "Yes"]);
pub static TRAY_POWER: Setting = Setting::choice("tray-power", 1, &["No", "Yes"]);

pub const BLANK_MINUTES: [u64; 5] = [0, 1, 5, 10, 30];
pub const SUSPEND_MINUTES: [u64; 5] = [0, 15, 30, 60, 120];

pub static MENU_SIZE: Setting = Setting::choice("menu-size", 1, &["Small", "Medium", "Large"]);
pub static MENU_VIEW: Setting = Setting::choice("menu-view", 0, &["List", "Grid"]);
pub static MENU_PLACE: Setting = Setting::choice("menu-place", 0, &["At the button", "Centered"]);
pub static MENU_NEW: Setting = Setting::choice("menu-new-apps", 1, &["No", "Yes"]);

pub const ALL: [&Setting; 94] = [
    &UPDATES,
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
    &FRAMEGEN_QUALITY,
    &FRAMEGEN_VSYNC,
    &FRAMEGEN,
    &FRAMEGEN_MODE,
    &FRAMEGEN_TARGET,
    &FRAMEGEN_LIMIT,
    &FRAMEGEN_LIMITED,
    &FRAMEGEN_EARLY,
    &FRAMEGEN_TIMES,
    &FRAMEGEN_QUEUE,
    &FRAMEGEN_FPS,
    &FRAMEGEN_FPS_KIND,
    &MENU_SIZE,
    &MENU_VIEW,
    &MENU_PLACE,
    &MENU_NEW,
    &TILING_FEATURE,
    &OVERVIEW,
    &TILING,
    &DESKTOPS,
    &BLUR,
    &ANIMATION,
    &DESKTOP_ICONS,
    &ICON_SIZE,
    &LOCK,
    &LOCK_SLEEP,
    &HISTORY,
    &SOUNDS,
    &DISTURB,
    &DISTURB_FOR,
    &DISTURB_IN,
    &DISTURB_SCHEDULE,
    &DISTURB_FROM,
    &DISTURB_TO,
    &SHADOWS,
    &ACCESSIBLE,
    &CONTRAST,
    &STYLE,
    &THEME,
    &ACCENT,
    &HUE,
    &WALLPAPER,
    &CLOCK,
    &DATE,
    &MOTION,
    &MOTION_SPEED,
    &GLASS,
    &SCALE,
    &TEXT_SCALE,
    &NIGHT,
    &WARMTH,
    &BRIGHTNESS,
    &REPEAT_RATE,
    &REPEAT_DELAY,
    &SWITCH,
    &SCROLL,
    &SPEED,
    &ACCEL,
    &LEFT_HANDED,
    &TAP,
    &CURSOR_SIZE,
    &FOCUS,
    &TITLE_DOUBLE,
    &BLANK,
    &SUSPEND,
    &TERMINAL,
    &SHOT_SAVE,
    &SHOT_COPY,
    &SHOT_DELAY,
    &SHOT_EDIT,
    &TRAY_NETWORK,
    &TRAY_BATTERY,
    &TRAY_CLIPBOARD,
    &TRAY_NOTIFICATIONS,
    &TRAY_VOLUME,
    &TRAY_POWER,
    &TRAY_MICROPHONE,
];

pub static TERMINAL: Setting =
    Setting::choice("terminal", 0, &["Konsole", "Foot", "Alacritty", "Kitty"]);

pub const LAYOUTS: &str = "layouts";
pub const PICTURE: &str = "wallpaper-image";
pub const ICON_THEME: &str = "icon-theme";
pub const CURSOR_THEME: &str = "cursor-theme";
pub const GTK_THEME: &str = "gtk-theme";
pub const LANGUAGE: &str = "language";
pub const TIMEZONE: &str = "timezone";
pub const REGION: &str = "region";
pub const CUSTOM_DATE: &str = "custom-date";

fn setting_for(key: &str) -> Option<&'static Setting> {
    ALL.iter().copied().find(|setting| setting.key == key)
}

pub fn read(key: &str) -> String {
    setting_for(key).map_or_else(|| text(key), |setting| setting.get().to_string())
}

/// The settings whose keys have `filter`, by the names of their values. A
/// single one also tells what it can be.
pub fn told(filter: &str) -> serde_json::Value {
    let found: Vec<_> = ALL
        .iter()
        .filter(|setting| !development::guarded(setting.key) && setting.key.contains(filter))
        .collect();
    let value = |setting: &Setting| match setting.options.get(setting.get()) {
        Some(name) => serde_json::Value::from(*name),
        None => setting.get().into(),
    };
    if let [setting] = found.as_slice() {
        let can_be = if setting.options.is_empty() {
            serde_json::json!([setting.min, setting.max])
        } else {
            serde_json::json!(setting.options)
        };
        return serde_json::json!({ "key": setting.key, "value": value(setting), "can_be": can_be });
    }
    found
        .iter()
        .map(|setting| (setting.key.to_string(), value(setting)))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

/// The number of a value given by its name or number, and the one there is now.
pub fn choice_for(key: &str, value: &serde_json::Value) -> Result<(usize, usize), String> {
    let setting = setting_for(key)
        // Changing how the system updates asks for a password of its own.
        // What applications are opened with is the user's own choice.
        .filter(|setting| {
            !development::guarded(key)
                && !std::ptr::eq(*setting, &UPDATES)
                && !std::ptr::eq(*setting, &ACCESSIBLE)
        })
        .ok_or("there is no such setting: call state about settings")?;
    let number = match value {
        serde_json::Value::String(name) => setting
            .options
            .iter()
            .position(|option| option.eq_ignore_ascii_case(name))
            .or_else(|| name.parse().ok()),
        value => value.as_u64().and_then(|number| number.try_into().ok()),
    };
    number
        .filter(|number| (setting.min..=setting.max).contains(number))
        .map(|number| (number, setting.get()))
        .ok_or_else(|| {
            if setting.options.is_empty() {
                format!("the value goes from {} to {}", setting.min, setting.max)
            } else {
                format!("the value is one of: {}", setting.options.join(", "))
            }
        })
}

pub fn write(key: &str, value: &str) {
    if development::guarded(key) {
        return;
    }
    if key == WALLPAPER.key {
        set_text(WALLPAPER_PICKED, "yes");
    }
    match setting_for(key) {
        Some(setting) => {
            if let Ok(value) = value.parse() {
                setting.set(value);
            }
        }
        None => set_text(key, value),
    }
}

static TEXTS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

fn texts() -> MutexGuard<'static, Option<HashMap<String, String>>> {
    lock(&TEXTS)
}

pub fn text(key: &str) -> String {
    texts()
        .as_ref()
        .and_then(|map| map.get(key).cloned())
        .unwrap_or_default()
}

pub fn set_text(key: &str, value: &str) {
    let map = texts();
    let mut map = map;
    let map = map.get_or_insert_with(HashMap::new);
    if value.is_empty() {
        map.remove(key);
    } else {
        map.insert(key.to_string(), value.replace('\n', " "));
    }
}

pub fn hour() -> u32 {
    minute_of_day() / 60
}

/// Minutes since midnight, in the user's time zone.
pub fn minute_of_day() -> u32 {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs() as i64);
    ((seconds + OFFSET.load(Ordering::Relaxed) as i64 - 86_400).rem_euclid(86_400) / 60) as u32
}

pub static OFFSET: AtomicUsize = AtomicUsize::new(86_400);

fn night_hours() -> bool {
    !(7..19).contains(&hour())
}

/// Set once a wallpaper is picked, so that the light theme stops choosing.
const WALLPAPER_PICKED: &str = "wallpaper-picked";

/// The drawn wallpaper to show: the light theme brings the dawn to whoever has
/// not picked one.
pub fn wallpaper_style() -> usize {
    let chosen = WALLPAPER.get();
    if chosen == 0 && light() && text(WALLPAPER_PICKED).is_empty() {
        1
    } else {
        chosen
    }
}

pub fn light() -> bool {
    match THEME.get() {
        1 => true,
        2 => !night_hours(),
        _ => false,
    }
}

/// The default look: black, greys and white with square corners.
pub fn beacon() -> bool {
    STYLE.get() == 0
}

pub fn night() -> bool {
    match NIGHT.get() {
        1 => true,
        2 => night_hours(),
        _ => false,
    }
}

pub fn motion() -> Option<f32> {
    (MOTION.get() == 1).then(|| 100.0 / MOTION_SPEED.get() as f32)
}

pub fn directory() -> PathBuf {
    crate::services::dirs::config().join("lume")
}

pub fn parse_layouts(value: &str) -> Vec<(String, String)> {
    value
        .split(',')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let (layout, variant) = part.split_once(':').unwrap_or((part, ""));
            (layout.to_string(), variant.to_string())
        })
        .collect()
}

pub fn layouts() -> Vec<(String, String)> {
    parse_layouts(&text(LAYOUTS))
}

pub fn join_layouts(layouts: &[(String, String)]) -> String {
    layouts
        .iter()
        .map(|(layout, variant)| format!("{layout}:{variant}"))
        .collect::<Vec<_>>()
        .join(",")
}

pub fn xkb() -> (String, String, String) {
    let layouts = layouts();
    let join = |pick: fn(&(String, String)) -> &str| {
        layouts.iter().map(pick).collect::<Vec<_>>().join(",")
    };
    let toggle = [
        "grp:alt_shift_toggle",
        "grp:win_space_toggle",
        "grp:caps_toggle",
    ][SWITCH.get()];
    (
        join(|entry| &entry.0),
        join(|entry| &entry.1),
        toggle.to_string(),
    )
}

pub fn load() {
    let content = fs::read_to_string(directory().join("settings")).unwrap_or_default();
    let mut legacy_keyboard = None;
    let mut legacy_search = [None; 2];
    let mut quality = false;
    for line in content.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        // Any program can write to this file.
        if development::guarded(key) {
            continue;
        }
        if let Some(setting) = ALL.iter().find(|setting| setting.key == key) {
            if let Ok(value) = value.parse() {
                setting.set(value);
                quality |= key == FRAMEGEN_QUALITY.key;
            }
        } else if key == "keyboard" {
            legacy_keyboard = value.parse::<usize>().ok();
        } else if let Some(old) = LEGACY_SEARCH.iter().position(|old| *old == key) {
            legacy_search[old] = value.parse::<usize>().ok();
        } else {
            set_text(key, value);
        }
    }
    if !quality && let Some(quality) = quality_of(legacy_search) {
        FRAMEGEN_QUALITY.set(quality);
    }
    if layouts().is_empty() {
        let fallback = match legacy_keyboard {
            Some(1) => "us:".to_string(),
            Some(2) => "us:intl".to_string(),
            Some(_) => "br:".to_string(),
            None => system_layouts(),
        };
        set_text(LAYOUTS, &fallback);
    }
}

/// What came before `FRAMEGEN_QUALITY`: the scale, and whether the search was the
/// lighter one.
const LEGACY_SEARCH: [&str; 2] = ["framegen-scale", "framegen-light"];

/// The mode nearest to what the older settings asked for, if there were any.
fn quality_of([scale, light]: [Option<usize>; 2]) -> Option<usize> {
    if light == Some(1) {
        return Some(0);
    }
    Some(match scale? {
        ..50 => 0,
        // About as good as 50.
        50..=75 => 1,
        _ => 2,
    })
}

fn system_layouts() -> String {
    let variable = |name: &str| std::env::var(name).unwrap_or_default();
    let read = |path: &str| fs::read_to_string(path).unwrap_or_default();
    default_layouts(
        &variable("XKB_DEFAULT_LAYOUT"),
        &variable("XKB_DEFAULT_VARIANT"),
        &read("/etc/vconsole.conf"),
        &read("/usr/share/systemd/kbd-model-map"),
    )
}

fn default_layouts(layout: &str, variant: &str, console: &str, models: &str) -> String {
    let value = |name: &str| {
        console
            .lines()
            .filter_map(|line| line.trim().split_once('='))
            .find(|(key, _)| *key == name)
            .map_or("", |(_, value)| value.trim().trim_matches(['"', '\'']))
    };
    let mapped = |keymap: &str| {
        models.lines().find_map(|line| {
            let mut columns = line.split_whitespace();
            (columns.next()? == keymap).then(|| {
                let layout = columns.next().unwrap_or_default();
                let variant = columns.nth(1).unwrap_or_default();
                (layout, variant)
            })
        })
    };
    let (layout, variant) = if !layout.is_empty() {
        (layout, variant)
    } else if !value("XKBLAYOUT").is_empty() {
        (value("XKBLAYOUT"), value("XKBVARIANT"))
    } else {
        mapped(value("KEYMAP")).unwrap_or(("us", ""))
    };
    let mut variants = variant.split(',');
    let pairs: Vec<(String, String)> = layout
        .split(',')
        .map(|layout| {
            let variant = variants.next().filter(|v| *v != "-").unwrap_or_default();
            (layout.to_string(), variant.to_string())
        })
        .collect();
    join_layouts(&pairs)
}

pub fn save() -> std::io::Result<()> {
    /// More than one thread saves, through the same temporary file.
    static SAVING: Mutex<()> = Mutex::new(());
    let _saving = lock(&SAVING);
    let directory = directory();
    fs::create_dir_all(&directory)?;
    let mut content: String = ALL
        .iter()
        .filter(|setting| !development::guarded(setting.key))
        .map(|setting| format!("{}={}\n", setting.key, setting.get()))
        .collect();
    let mut texts: Vec<(String, String)> = texts()
        .iter()
        .flatten()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    texts.sort();
    for (key, value) in texts {
        content.push_str(&format!("{key}={value}\n"));
    }
    let temporary = directory.join("settings.new");
    fs::write(&temporary, content)?;
    fs::rename(temporary, directory.join("settings"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_searches_become_the_nearest_mode() {
        for (old, mode) in [
            ([None, None], None),
            ([Some(50), Some(0)], Some(1)),
            ([Some(25), Some(0)], Some(0)),
            ([Some(75), Some(0)], Some(1)),
            ([Some(150), None], Some(2)),
            ([Some(100), Some(1)], Some(0)),
        ] {
            assert_eq!(quality_of(old), mode, "{old:?}");
        }
    }

    #[test]
    fn the_default_keyboard_follows_the_system() {
        let models = "# console x model variant\nbr-abnt2 br abnt2 - terminate\nus us pc105 - terminate\nus-acentos us pc105 intl terminate\n";
        let from = |layout, console| default_layouts(layout, "", console, models);
        assert_eq!(from("", "KEYMAP=br-abnt2\nFONT=x"), "br:");
        assert_eq!(from("", "KEYMAP=us"), "us:");
        assert_eq!(from("", "KEYMAP=\"us-acentos\""), "us:intl");
        assert_eq!(from("", ""), "us:");
        assert_eq!(from("", "KEYMAP=unknown"), "us:");
        assert_eq!(
            from("", "KEYMAP=us\nXKBLAYOUT=br,us\nXKBVARIANT=,intl"),
            "br:,us:intl"
        );
        assert_eq!(from("de", "XKBLAYOUT=br"), "de:");
    }
}
