use std::{collections::BTreeSet, fs, path::PathBuf, process::Command};

use crate::services::process::installed;
use crate::services::settings;

pub struct Entry {
    pub id: String,
    pub name: String,
    pub command: String,
    pub icon: String,
    /// Installed by the system, not by the user.
    pub system: bool,
    pub enabled: bool,
    pub added: bool,
}

pub struct Service {
    pub unit: String,
    pub description: String,
    pub essential: bool,
}

const OFF: &str = "off:";

const ESSENTIAL: [&str; 11] = [
    "dbus",
    "systemd",
    "pipewire",
    "wireplumber",
    "xdg-",
    "dconf",
    "at-spi",
    "gvfs",
    "plasma-",
    "seatd",
    "init.scope",
];

fn enabled_path() -> PathBuf {
    settings::directory().join("startup")
}

fn enabled() -> BTreeSet<String> {
    fs::read_to_string(enabled_path())
        .map(|text| {
            text.lines()
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The user's own files run unless turned off, as other desktops do, since an
/// application writes one when asked to start with the session. The system's
/// run only once turned on.
fn starts(chosen: &BTreeSet<String>, id: &str, system: bool) -> bool {
    chosen.contains(id) || !system && !chosen.contains(&format!("{OFF}{id}"))
}

fn choose(chosen: &mut BTreeSet<String>, id: &str, value: bool) {
    let off = format!("{OFF}{id}");
    if value {
        chosen.remove(&off);
        chosen.insert(id.to_string());
    } else {
        chosen.remove(id);
        // An added command is only listed while on.
        if id.starts_with("xdg:") {
            chosen.insert(off);
        }
    }
}

fn store(entries: &BTreeSet<String>) -> std::io::Result<()> {
    fs::create_dir_all(settings::directory())?;
    let content: Vec<&str> = entries.iter().map(String::as_str).collect();
    fs::write(enabled_path(), content.join("\n"))
}

/// The name and command of an entry meant to run in this desktop.
fn desktop_entry(
    text: &str,
    desktop: &str,
    installed: impl Fn(&str) -> bool,
) -> Option<(String, String, String)> {
    let (mut name, mut exec, mut icon) = (None, None, String::new());
    let mut inside = false;
    for line in text.lines() {
        if line.starts_with('[') {
            inside = line == "[Desktop Entry]";
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if !inside {
            continue;
        }
        let value = value.trim();
        let listed = || value.split(';').any(|item| item == desktop);
        match key.trim() {
            "Name" => name = Some(value.to_string()),
            "Exec" => exec = Some(value.to_string()),
            "Icon" => icon = value.to_string(),
            "Hidden" if value == "true" => return None,
            "OnlyShowIn" if !listed() => return None,
            "NotShowIn" if listed() => return None,
            "TryExec" if !installed(value) => return None,
            _ => {}
        }
    }
    let exec = exec?
        .split_whitespace()
        .filter(|part| !part.starts_with('%'))
        .collect::<Vec<_>>()
        .join(" ");
    Some((name?, exec, icon))
}

pub fn entries() -> Vec<Entry> {
    let enabled = enabled();
    let home = std::env::var("HOME").unwrap_or_default();
    let mut entries: Vec<Entry> = Vec::new();
    // A user's file replaces the system's even when it says not to run.
    let mut seen = BTreeSet::new();
    let directories = [
        (format!("{home}/.config/autostart"), false),
        ("/etc/xdg/autostart".to_string(), true),
    ];
    for (directory, system) in directories {
        for file in fs::read_dir(&directory).into_iter().flatten().flatten() {
            let file_name = file.file_name().to_string_lossy().into_owned();
            let id = format!("xdg:{file_name}");
            if !file_name.ends_with(".desktop") || !seen.insert(id.clone()) {
                continue;
            }
            let Some((name, command, icon)) = fs::read_to_string(file.path())
                .ok()
                .and_then(|text| desktop_entry(&text, crate::core::windows::DESKTOP, installed))
            else {
                continue;
            };
            entries.push(Entry {
                enabled: starts(&enabled, &id, system),
                id,
                name,
                command,
                icon,
                system,
                added: false,
            });
        }
    }
    entries.sort_by_key(|entry| entry.name.to_lowercase());
    for id in &enabled {
        if let Some(command) = id.strip_prefix("cmd:") {
            entries.insert(
                0,
                Entry {
                    id: id.clone(),
                    name: command
                        .split_whitespace()
                        .next()
                        .unwrap_or(command)
                        .to_string(),
                    command: command.to_string(),
                    icon: String::new(),
                    system: false,
                    enabled: true,
                    added: true,
                },
            );
        }
    }
    entries
}

pub fn set_enabled(id: &str, value: bool) -> std::io::Result<()> {
    let mut entries = enabled();
    choose(&mut entries, id, value);
    store(&entries)
}

pub fn services() -> Result<Vec<Service>, String> {
    let output = Command::new("systemctl")
        .args([
            "--user",
            "list-units",
            "--type=service",
            "--state=running",
            "--plain",
            "--no-legend",
            "--no-pager",
        ])
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let unit = parts.next()?.to_string();
            let description = parts.skip(3).collect::<Vec<_>>().join(" ");
            let essential = ESSENTIAL.iter().any(|prefix| unit.starts_with(prefix));
            Some(Service {
                unit,
                description,
                essential,
            })
        })
        .collect())
}

pub fn stop_service(unit: &str) -> Result<(), String> {
    let output = Command::new("systemctl")
        .args(["--user", "stop", unit])
        .output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_users_entries_run_until_turned_off() {
        let mut chosen = BTreeSet::new();
        assert!(starts(&chosen, "xdg:a.desktop", false));
        assert!(!starts(&chosen, "xdg:a.desktop", true));
        choose(&mut chosen, "xdg:a.desktop", false);
        assert!(!starts(&chosen, "xdg:a.desktop", false));
        choose(&mut chosen, "xdg:a.desktop", true);
        assert!(starts(&chosen, "xdg:a.desktop", true));
        choose(&mut chosen, "cmd:b", true);
        choose(&mut chosen, "cmd:b", false);
        assert!(!chosen.iter().any(|line| line.contains("cmd:b")));
    }

    #[test]
    fn entries_for_other_desktops_are_left_alone() {
        let entry = |extra: &str| {
            let text = format!("[Desktop Entry]\nName=A\nExec=a %u\n{extra}");
            desktop_entry(&text, "Lume", |program| program == "a")
        };
        assert_eq!(entry("Icon=b"), Some(("A".into(), "a".into(), "b".into())));
        assert_eq!(entry("OnlyShowIn=KDE;"), None);
        assert!(entry("OnlyShowIn=KDE;Lume;").is_some());
        assert_eq!(entry("NotShowIn=Lume;"), None);
        assert_eq!(entry("Hidden=true"), None);
        assert_eq!(entry("TryExec=missing"), None);
        assert!(entry("TryExec=a").is_some());
    }
}
