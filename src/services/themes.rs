use std::{fs, path::PathBuf};

use crate::services::settings;

pub const BUILTIN: [(&str, &str); 4] = [
    (
        "Beacon",
        "style=0\ntheme=0\naccent=6\nwallpaper=0\nwallpaper-image=",
    ),
    (
        "Night",
        "style=1\ntheme=0\naccent=0\nwallpaper=0\nwallpaper-image=",
    ),
    (
        "Daybreak",
        "style=1\ntheme=1\naccent=4\nwallpaper=1\nwallpaper-image=",
    ),
    (
        "Deep",
        "style=1\ntheme=0\naccent=1\nwallpaper=2\nwallpaper-image=",
    ),
];

const KEYS: [&str; 10] = [
    "style",
    "theme",
    "accent",
    "hue",
    "wallpaper",
    "opacity",
    "blur",
    "motion",
    "animation",
    "contrast",
];
const TEXT_KEYS: [&str; 3] = [
    settings::PICTURE,
    settings::ICON_THEME,
    settings::CURSOR_THEME,
];
const LIMIT: usize = 12;

/// Whether themes carry this setting.
pub fn holds(key: &str) -> bool {
    KEYS.contains(&key) || TEXT_KEYS.contains(&key)
}

fn directory() -> PathBuf {
    settings::directory().join("themes")
}

pub fn saved() -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            name.strip_suffix(".theme").map(str::to_string)
        })
        .collect();
    names.sort();
    names.truncate(LIMIT);
    names
}

pub fn read(name: &str) -> std::io::Result<String> {
    fs::read_to_string(directory().join(format!("{name}.theme")))
}

pub fn save() -> std::io::Result<String> {
    let used = saved();
    let name = (1..=LIMIT)
        .map(|number| format!("My theme {number}"))
        .find(|name| !used.contains(name))
        .ok_or_else(|| std::io::Error::other("too many saved themes"))?;
    let mut content = String::new();
    for setting in settings::ALL {
        if KEYS.contains(&setting.key) {
            content.push_str(&format!("{}={}\n", setting.key, setting.get()));
        }
    }
    for key in TEXT_KEYS {
        content.push_str(&format!("{key}={}\n", settings::text(key)));
    }
    fs::create_dir_all(directory())?;
    fs::write(directory().join(format!("{name}.theme")), content)?;
    Ok(name)
}

pub fn delete(name: &str) -> std::io::Result<()> {
    fs::remove_file(directory().join(format!("{name}.theme")))
}

pub struct Look {
    pub beacon: bool,
    pub light: bool,
    pub accent: usize,
    pub hue: i32,
    pub wallpaper: usize,
    pub picture: String,
}

pub fn look(content: &str) -> Look {
    let value = |wanted: &str| {
        content
            .lines()
            .filter_map(|line| line.split_once('='))
            .find(|(key, _)| *key == wanted)
            .map(|(_, value)| value)
    };
    let number = |key: &str| value(key).and_then(|value| value.parse::<i32>().ok());
    Look {
        // Themes saved before there were styles were made for Graphite.
        beacon: number("style") == Some(0),
        light: match number("theme") {
            Some(2) => settings::light(),
            theme => theme == Some(1),
        },
        accent: number("accent").unwrap_or(0).max(0) as usize,
        hue: number("hue").unwrap_or_else(|| settings::HUE.get() as i32),
        wallpaper: number("wallpaper").unwrap_or(0).clamp(0, 2) as usize,
        picture: value(settings::PICTURE).unwrap_or_default().to_string(),
    }
}

pub fn contents() -> Vec<(String, String, bool)> {
    let builtin = BUILTIN
        .iter()
        .map(|(name, content)| (name.to_string(), content.to_string(), false));
    let own = saved().into_iter().map(|name| {
        let content = read(&name).unwrap_or_default();
        (name, content, true)
    });
    builtin.chain(own).collect()
}

fn value_of(key: &str) -> Option<String> {
    if TEXT_KEYS.contains(&key) {
        return Some(settings::text(key));
    }
    settings::ALL
        .iter()
        .find(|setting| setting.key == key)
        .map(|setting| setting.get().to_string())
}

pub fn current(contents: &[(String, String, bool)]) -> Option<usize> {
    contents
        .iter()
        .enumerate()
        .filter(|(_, (_, content, _))| {
            content
                .lines()
                .filter_map(|line| line.split_once('='))
                .all(|(key, value)| value_of(key).is_some_and(|now| now == value))
        })
        .rev()
        .max_by_key(|(_, (_, content, _))| content.lines().count())
        .map(|(index, _)| index)
}

pub fn entries(content: &str) -> Vec<(String, String)> {
    // Themes saved before there were styles were made for Graphite.
    let older = !content.lines().any(|line| line.starts_with("style="));
    older
        .then_some("style=1")
        .into_iter()
        .chain(content.lines())
        .filter_map(|line| line.split_once('='))
        .filter(|(key, value)| {
            TEXT_KEYS.contains(key) || (KEYS.contains(key) && value.parse::<usize>().is_ok())
        })
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}
