use crate::core::wake::wake;
use crate::services::settings;
use std::{fs, path::Path, process::Command, sync::LazyLock, sync::OnceLock};
use std::{sync::mpsc, thread};

use smithay::input::keyboard::xkb;

pub struct Layout {
    pub layout: String,
    pub variant: String,
    pub name: String,
}

fn output(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn layouts() -> Vec<Layout> {
    let text = fs::read_to_string("/usr/share/X11/xkb/rules/evdev.lst").unwrap_or_default();
    let mut section = "";
    let mut list = Vec::new();
    for line in text.lines() {
        if let Some(name) = line.strip_prefix('!') {
            section = name.trim();
            continue;
        }
        let Some((code, rest)) = line.trim().split_once(char::is_whitespace) else {
            continue;
        };
        let rest = rest.trim();
        match section {
            "layout" => list.push(Layout {
                layout: code.to_string(),
                variant: String::new(),
                name: rest.to_string(),
            }),
            "variant" => {
                if let Some((layout, name)) = rest.split_once(": ") {
                    list.push(Layout {
                        layout: layout.to_string(),
                        variant: code.to_string(),
                        name: name.to_string(),
                    });
                }
            }
            _ => {}
        }
    }
    list.sort_by_key(|entry| entry.name.to_lowercase());
    list
}

pub const ROWS: [&[u32]; 4] = [
    &[49, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21],
    &[24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35],
    &[38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 51],
    &[94, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 97],
];

pub fn preview(layout: &str, variant: &str) -> Vec<Vec<String>> {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let Some(keymap) = xkb::Keymap::new_from_names(
        &context,
        "",
        "",
        layout,
        variant,
        None,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    ) else {
        return Vec::new();
    };
    let state = xkb::State::new(&keymap);
    ROWS.iter()
        .map(|row| {
            row.iter()
                .map(|&code| {
                    let symbol = state.key_get_one_sym(code.into());
                    let name = xkb::keysym_get_name(symbol);
                    let text = xkb::keysym_to_utf8(symbol);
                    let text = text.trim_end_matches('\0').trim();
                    if let Some(dead) = name.strip_prefix("dead_") {
                        match dead {
                            "acute" => "´".into(),
                            "grave" => "`".into(),
                            "tilde" => "~".into(),
                            "circumflex" => "^".into(),
                            "diaeresis" => "¨".into(),
                            _ => "◌".into(),
                        }
                    } else {
                        text.to_uppercase()
                    }
                })
                .collect()
        })
        .collect()
}

pub fn prefetch_lists() {
    std::thread::spawn(|| {
        timezones();
        locales();
    });
}

pub fn timezones() -> Vec<String> {
    static LIST: OnceLock<Vec<String>> = OnceLock::new();
    LIST.get_or_init(read_timezones).clone()
}

pub fn locales() -> Vec<String> {
    static LIST: OnceLock<Vec<String>> = OnceLock::new();
    LIST.get_or_init(read_locales).clone()
}

fn read_timezones() -> Vec<String> {
    output("timedatectl", &["list-timezones"])
        .map(|text| text.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

fn read_locales() -> Vec<String> {
    output("locale", &["-a"])
        .map(|text| {
            text.lines()
                .filter(|line| line.to_lowercase().contains("utf"))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn themes(marker: &str) -> Vec<String> {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut list: Vec<String> = [
        format!("{home}/.local/share/icons"),
        format!("{home}/.icons"),
        "/usr/share/icons".to_string(),
    ]
    .iter()
    .flat_map(|directory| fs::read_dir(directory).into_iter().flatten().flatten())
    .filter(|entry| entry.path().join(marker).exists())
    .map(|entry| entry.file_name().to_string_lossy().into_owned())
    .filter(|name| name != "default" && name != "hicolor")
    .collect();
    list.sort();
    list.dedup();
    list
}

pub struct IconPack {
    pub name: &'static str,
    pub package: &'static str,
    pub theme: &'static str,
    pub detail: &'static str,
}

const fn pack(
    name: &'static str,
    package: &'static str,
    theme: &'static str,
    detail: &'static str,
) -> IconPack {
    IconPack {
        name,
        package,
        theme,
        detail,
    }
}

pub const ICON_PACKS: [IconPack; 6] = [
    pack(
        "Papirus",
        "papirus-icon-theme",
        "Papirus",
        "Flat and colorful, thousands of apps",
    ),
    pack(
        "Adwaita",
        "adwaita-icon-theme",
        "Adwaita",
        "The GNOME and GTK style",
    ),
    pack("Breeze", "breeze-icons", "breeze", "The KDE Plasma style"),
    pack(
        "Oxygen",
        "oxygen-icons",
        "oxygen",
        "The classic glossy KDE style",
    ),
    pack(
        "elementary",
        "elementary-icon-theme",
        "elementary",
        "The elementary OS style",
    ),
    pack("MATE", "mate-icon-theme", "mate", "Classic desktop style"),
];

impl IconPack {
    pub fn installed(&self) -> bool {
        Path::new("/usr/share/icons")
            .join(self.theme)
            .join("index.theme")
            .exists()
    }
}

pub fn icon_themes() -> Vec<String> {
    let mut list = themes("index.theme");
    let cursors = themes("cursors");
    list.retain(|name| !cursors.contains(name) || name == "Adwaita");
    list
}

pub fn cursor_themes() -> Vec<String> {
    themes("cursors")
}

pub fn gtk_themes() -> Vec<String> {
    let mut list: Vec<String> = fs::read_dir("/usr/share/themes")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry.path().join("gtk-3.0").exists() || entry.path().join("gtk-4.0").exists()
        })
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    list.extend(["Adwaita".to_string(), "Adwaita:dark".to_string()]);
    list.sort();
    list.dedup();
    list
}

pub fn brightness() -> Option<(String, u32, u32)> {
    let entry = fs::read_dir("/sys/class/backlight")
        .ok()?
        .flatten()
        .next()?;
    let read = |file: &str| {
        fs::read_to_string(entry.path().join(file))
            .ok()?
            .trim()
            .parse::<u32>()
            .ok()
    };
    Some((
        entry.file_name().to_string_lossy().into_owned(),
        read("brightness")?,
        read("max_brightness")?.max(1),
    ))
}

/// How much the picture itself is dimmed to: a backlight does that better
/// where there is one.
pub fn picture_brightness() -> usize {
    static BACKLIGHT: LazyLock<bool> = LazyLock::new(|| brightness().is_some());
    if *BACKLIGHT {
        100
    } else {
        settings::BRIGHTNESS.get()
    }
}

/// One press of a brightness key, in percent.
const BRIGHTNESS_STEP: i32 = 10;

/// Moves the brightness without waiting for logind on the caller's thread.
pub fn step_brightness(up: bool) {
    thread::spawn(move || {
        let Some((_, value, max)) = brightness() else {
            return;
        };
        let percent = (value as u64 * 100 / max as u64) as i32;
        let step = if up {
            BRIGHTNESS_STEP
        } else {
            -BRIGHTNESS_STEP
        };
        if let Err(error) = set_brightness((percent + step).clamp(1, 100) as usize) {
            eprintln!("brightness: {error}");
        }
    });
}

pub fn set_brightness(percent: usize) -> Result<(), String> {
    let (device, _, max) = brightness().ok_or("no brightness control")?;
    let value = (max as usize * percent.clamp(1, 100) / 100).to_string();
    let status = Command::new("busctl")
        .args([
            "call",
            "org.freedesktop.login1",
            "/org/freedesktop/login1/session/auto",
            "org.freedesktop.login1.Session",
            "SetBrightness",
            "ssu",
            "backlight",
            &device,
            &value,
        ])
        .status()
        .map_err(|error| error.to_string())?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| "the system refused to change the brightness".to_string())
}

pub struct Brightness {
    values: mpsc::Sender<usize>,
    errors: mpsc::Receiver<String>,
}

impl Brightness {
    pub fn new() -> Self {
        let (values, wanted) = mpsc::channel::<usize>();
        let (failed, errors) = mpsc::channel();
        thread::spawn(move || {
            while let Ok(value) = wanted.recv() {
                let latest = wanted.try_iter().last().unwrap_or(value);
                if let Err(error) = set_brightness(latest) {
                    let _ = failed.send(error);
                    wake();
                }
            }
        });
        Self { values, errors }
    }

    pub fn set(&self, percent: usize) {
        let _ = self.values.send(percent);
    }

    pub fn error(&self) -> Option<String> {
        self.errors.try_recv().ok()
    }
}

pub fn monitors() -> Vec<(String, String, Vec<String>)> {
    let mut list: Vec<_> = fs::read_dir("/sys/class/drm")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            fs::read_to_string(entry.path().join("status"))
                .is_ok_and(|status| status.trim() == "connected")
        })
        .map(|entry| {
            let path = entry.path();
            let full = entry.file_name().to_string_lossy().into_owned();
            let connector = full
                .split_once('-')
                .map_or(full.clone(), |p| p.1.to_string());
            let mut modes: Vec<String> = fs::read_to_string(path.join("modes"))
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect();
            modes.dedup();
            (connector, monitor_name(&path), modes)
        })
        .collect();
    list.sort();
    list
}

fn monitor_name(path: &Path) -> String {
    let data = fs::read(path.join("edid")).unwrap_or_default();
    (0..4)
        .filter_map(|index| data.get(54 + index * 18..72 + index * 18))
        .find(|block| block.starts_with(&[0, 0, 0, 0xfc]))
        .map(|block| {
            String::from_utf8_lossy(&block[5..])
                .trim_end_matches(['\n', ' ', '\0'])
                .to_string()
        })
        .unwrap_or_else(|| "Monitor".into())
}

fn field(path: &str, key: &str) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    let line = content.lines().find(|line| line.starts_with(key))?;
    let value = line[key.len()..].trim_start_matches([' ', '\t', ':', '=']);
    Some(value.trim_matches('"').to_string())
}

fn read(path: &str) -> String {
    fs::read_to_string(path)
        .map(|text| text.trim().to_string())
        .unwrap_or_default()
}

pub fn facts() -> Vec<(&'static str, String)> {
    let mut facts = vec![
        ("Lume", env!("CARGO_PKG_VERSION").to_string()),
        (
            "Distribution",
            field("/etc/os-release", "PRETTY_NAME").unwrap_or_default(),
        ),
        ("Kernel", read("/proc/sys/kernel/osrelease")),
        ("Computer", read("/proc/sys/kernel/hostname")),
        ("Graphical session", "Wayland".to_string()),
        (
            "Processor",
            field("/proc/cpuinfo", "model name").unwrap_or_default(),
        ),
    ];
    if let Some(devices) = output("lspci", &["-k"]) {
        let mut graphics = false;
        for line in devices.lines() {
            if !line.starts_with('\t') {
                graphics = line.contains("VGA") || line.contains("3D controller");
                if graphics {
                    let name = line.split_once(": ").map_or(line, |p| p.1);
                    facts.push(("Graphics card", name.to_string()));
                }
            } else if graphics
                && let Some(driver) = line.trim().strip_prefix("Kernel driver in use: ")
            {
                facts.push(("Video driver", driver.to_string()));
            }
        }
    }
    let total = field("/proc/meminfo", "MemTotal")
        .and_then(|value| value.split_whitespace().next()?.parse::<u64>().ok())
        .unwrap_or(0);
    facts.push((
        "Memory",
        crate::i18n::decimal(&format!("{:.1} GB", total as f64 * 1024.0 / 1e9)),
    ));
    if let Some(disks) = output(
        "df",
        &[
            "-B1",
            "--output=target,used,size",
            "-x",
            "tmpfs",
            "-x",
            "devtmpfs",
            "-x",
            "efivarfs",
        ],
    ) {
        for line in disks.lines().skip(1) {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if let [target, used, size] = parts[..] {
                let gigabytes = |v: &str| v.parse::<f64>().unwrap_or(0.0) / 1e9;
                let whole = |v: &str| format!("{:.0}", gigabytes(v));
                facts.push((
                    "Storage",
                    crate::i18n::fill("{}: {} of {} GB", &[target, &whole(used), &whole(size)]),
                ));
            }
        }
    }
    let uptime = read("/proc/uptime")
        .split('.')
        .next()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    facts.push((
        "Uptime",
        format!("{} h {} min", uptime / 3600, uptime % 3600 / 60),
    ));
    facts
}

pub fn devices() -> Vec<String> {
    let mut list: Vec<String> = output("lsusb", &[])
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.contains("root hub"))
        .filter_map(|line| line.splitn(7, ' ').nth(6).map(str::to_string))
        .filter(|name| !name.trim().is_empty())
        .collect();
    list.sort();
    list.dedup();
    list
}
