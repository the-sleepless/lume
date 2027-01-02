use std::{
    fs, io,
    path::Path,
    process::Command,
    sync::atomic::{AtomicU8, Ordering},
};

use crate::services::process::Detach;

const SCHEMES: &str = "/usr/share/color-schemes";
const BACKUP: &str = "lume-backup";
const GTK: [&str; 2] = ["gtk-3.0", "gtk-4.0"];
const DIALOG: &str = "KFileDialog Settings";
const INTERFACE: &str = "org.gnome.desktop.interface";
const WINDOWS: &str = "org.gnome.desktop.wm.preferences";
/// Applications that draw their own title bar show the buttons named here,
/// which by default is only the one that closes.
const BUTTONS: &str = ":minimize,maximize,close";
/// The GNOME preferences Lume sets, and where each previous value is kept.
const PREFERENCES: [(&str, &str, &str); 2] = [
    (INTERFACE, "color-scheme", "color-scheme"),
    (WINDOWS, "button-layout", "button-layout"),
];

static APPLIED: AtomicU8 = AtomicU8::new(0);

pub fn sync(beacon: bool, light: bool) {
    let wanted = 1 + u8::from(light) + 2 * u8::from(beacon);
    if APPLIED.swap(wanted, Ordering::Relaxed) == wanted {
        return;
    }
    let Some(config) = Some(crate::services::dirs::config()) else {
        return;
    };
    if let Err(error) = kde(&config, beacon, light) {
        eprintln!("KDE colors are unchanged: {error}");
    }
    for version in GTK {
        let path = config.join(version).join("settings.ini");
        let value = if light { "0" } else { "1" };
        let current = fs::read_to_string(&path).unwrap_or_default();
        let next = set_key(
            &current,
            "Settings",
            "gtk-application-prefer-dark-theme",
            value,
        );
        if let Err(error) = replace(&path, &current, &next) {
            eprintln!("GTK preference is unchanged: {error}");
        }
    }
    let scheme = if light { "default" } else { "prefer-dark" };
    for (schema, key, value) in [
        (INTERFACE, "color-scheme", scheme),
        (WINDOWS, "button-layout", BUTTONS),
    ] {
        let mut command = Command::new("gsettings");
        command.args(["set", schema, key, value]);
        if let Err(error) = command.detach() {
            eprintln!("gsettings is unavailable: {error}");
        }
    }
}

/// Keeps what Lume is about to overwrite, so that leaving gives the other
/// desktops their look back. These files are shared by all of them.
pub fn remember() {
    let Some(config) = Some(crate::services::dirs::config()) else {
        return;
    };
    if let Err(error) = save(&config) {
        eprintln!("the colors will not be restored: {error}");
        return;
    }
    for (schema, key, file) in PREFERENCES {
        let kept = config.join("lume/before").join(file);
        if !kept.exists()
            && let Ok(output) = Command::new("gsettings")
                .args(["get", schema, key])
                .output()
            && output.status.success()
            && let Err(error) = fs::write(kept, output.stdout)
        {
            eprintln!("the {key} preference will not be restored: {error}");
        }
    }
}

pub fn restore() {
    let Some(config) = Some(crate::services::dirs::config()) else {
        return;
    };
    let saved = config.join("lume/before");
    let preferences = PREFERENCES
        .map(|(schema, key, file)| (schema, key, fs::read_to_string(saved.join(file)).ok()));
    match load(&config) {
        Ok(false) => return,
        Ok(true) => {}
        Err(error) => {
            eprintln!("the colors were not restored: {error}");
            return;
        }
    }
    for (schema, key, value) in preferences {
        let Some(value) = value else {
            continue;
        };
        let value = value.trim().trim_matches('\'');
        if let Err(error) = Command::new("gsettings")
            .args(["set", schema, key, value])
            .status()
        {
            eprintln!("gsettings is unavailable: {error}");
        }
    }
}

fn save(config: &Path) -> io::Result<()> {
    let saved = config.join("lume/before");
    let current = read(&config.join("kdeglobals"))?;
    let ours = value(&current, "General", "ColorScheme").as_deref() == Some("Lume");
    // A copy left by a session that could not restore stays, unless the user
    // has chosen other colors since.
    if saved.join("kdeglobals").exists() && ours {
        return Ok(());
    }
    if saved.exists() {
        fs::remove_dir_all(&saved)?;
    }
    fs::create_dir_all(&saved)?;
    // Versions that did not restore left only their first backup.
    let original = if ours {
        read(&config.join(format!("kdeglobals.{BACKUP}")))?
    } else {
        current
    };
    fs::write(saved.join("kdeglobals"), original)?;
    for version in GTK {
        fs::write(
            saved.join(version),
            read(&config.join(version).join("settings.ini"))?,
        )?;
    }
    Ok(())
}

/// Puts back only what Lume changes, keeping what was set meanwhile. Returns
/// whether there was something to put back.
fn load(config: &Path) -> io::Result<bool> {
    let saved = config.join("lume/before");
    if !saved.join("kdeglobals").exists() {
        return Ok(false);
    }
    let path = config.join("kdeglobals");
    let next = restored(&read(&path)?, &read(&saved.join("kdeglobals"))?);
    put(&path, &next)?;
    for version in GTK {
        let path = config.join(version).join("settings.ini");
        let original = read(&saved.join(version))?;
        const KEY: &str = "gtk-application-prefer-dark-theme";
        let next = with_value(
            &read(&path)?,
            "Settings",
            KEY,
            value(&original, "Settings", KEY),
        );
        put(&path, &next)?;
    }
    fs::remove_dir_all(saved)?;
    Ok(true)
}

fn read(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        other => other,
    }
}

/// Writes the file, or removes it when nothing is left in it.
fn put(path: &Path, text: &str) -> io::Result<()> {
    if !text.is_empty() {
        return replace(path, &read(path)?, text);
    }
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn restored(current: &str, original: &str) -> String {
    let mut list = sections(current);
    list.retain(|(section, _)| !colors(section));
    list.extend(
        sections(original)
            .into_iter()
            .filter(|(section, _)| colors(section)),
    );
    let mut next = with_value(
        &join(&list),
        "General",
        "ColorScheme",
        value(original, "General", "ColorScheme"),
    );
    for key in ["Places Icons Auto-resize", "Places Icons Static Size"] {
        next = with_value(&next, DIALOG, key, value(original, DIALOG, key));
    }
    next
}

fn value(text: &str, section: &str, key: &str) -> Option<String> {
    sections(text)
        .into_iter()
        .filter(|(name, _)| name == section)
        .flat_map(|(_, lines)| lines)
        .find_map(|line| {
            line.split_once('=')
                .filter(|(k, _)| k.trim() == key)
                .map(|(_, v)| v.to_string())
        })
}

/// Sets the key, or removes it, along with a section left empty.
fn with_value(text: &str, section: &str, key: &str, value: Option<String>) -> String {
    if let Some(value) = value {
        return set_key(text, section, key, &value);
    }
    let mut list = sections(text);
    for (name, lines) in &mut list {
        if name == section {
            lines.retain(|line| line.split_once('=').is_none_or(|(k, _)| k.trim() != key));
        }
    }
    list.retain(|(name, lines)| name != section || !lines.is_empty());
    join(&list)
}

fn kde(config: &Path, beacon: bool, light: bool) -> io::Result<()> {
    let name = if light { "BreezeLight" } else { "BreezeDark" };
    let scheme = fs::read_to_string(Path::new(SCHEMES).join(format!("{name}.colors")))?;
    let path = config.join("kdeglobals");
    let current = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let next = with_dialog_defaults(&with_scheme(
        &current,
        &recolored(&scheme, beacon, light),
        "Lume",
    ));
    replace(&path, &current, &next)
}

/// The Breeze scheme with Lume's colors. Its effects and the keys not named
/// here stay, so that nothing a KDE application reads goes missing.
fn recolored(scheme: &str, beacon: bool, light: bool) -> String {
    let pick = |dark: &'static str, pale: &'static str| if light { pale } else { dark };
    // The default look in black and greys, or Graphite.
    let of = |black: &'static str, white: &'static str, dark: &'static str, pale: &'static str| {
        if beacon {
            pick(black, white)
        } else {
            pick(dark, pale)
        }
    };
    let window = of("10,10,10", "242,242,242", "26,27,30", "242,242,244");
    let view = of("0,0,0", "255,255,255", "17,18,20", "255,255,255");
    let button = of("22,22,22", "255,255,255", "44,46,51", "255,255,255");
    let selection = of("60,60,60", "200,200,200", "92,96,106", "170,175,186");
    let text = of("217,217,217", "26,26,26", "236,237,239", "30,32,36");
    let link = pick("128,196,222", "20,104,136");
    let mut list = sections(scheme);
    for (section, lines) in &mut list {
        let Some(group) = section.strip_prefix("Colors:") else {
            continue;
        };
        for line in lines {
            let Some((key, _)) = line.split_once('=') else {
                continue;
            };
            let value = match key {
                "BackgroundNormal" => match group {
                    "View" => view,
                    "Button" => button,
                    "Selection" => selection,
                    _ => window,
                },
                "BackgroundAlternate" => match group {
                    "View" => of("10,10,10", "247,247,247", "22,23,26", "244,248,249"),
                    "Selection" => of("38,38,38", "226,226,226", "62,65,72", "218,220,226"),
                    _ => button,
                },
                "DecorationFocus" => of("140,140,140", "94,94,94", "130,135,144", "90,96,108"),
                "DecorationHover" => selection,
                "ForegroundActive" if group == "Selection" => text,
                "ForegroundActive" | "ForegroundLink" => link,
                "ForegroundInactive" => of("140,140,140", "94,94,94", "162,166,173", "92,96,104"),
                "ForegroundNormal" => text,
                "ForegroundNegative" => pick("242,132,114", "185,58,39"),
                "ForegroundNeutral" => pick("240,179,91", "204,130,24"),
                "ForegroundPositive" => pick("124,199,154", "44,122,75"),
                _ => continue,
            };
            *line = format!("{key}={value}");
        }
    }
    join(&list)
}

fn with_dialog_defaults(text: &str) -> String {
    const SECTION: &str = DIALOG;
    let mut next = text.to_string();
    for (key, value) in [
        ("Places Icons Auto-resize", "false"),
        ("Places Icons Static Size", "16"),
    ] {
        let present = sections(&next).iter().any(|(section, lines)| {
            section == SECTION
                && lines
                    .iter()
                    .any(|line| line.split_once('=').is_some_and(|(k, _)| k.trim() == key))
        });
        if !present {
            next = set_key(&next, SECTION, key, value);
        }
    }
    next
}

fn replace(path: &Path, current: &str, next: &str) -> io::Result<()> {
    if current == next {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut backup = path.as_os_str().to_owned();
    backup.push(format!(".{BACKUP}"));
    if !current.is_empty() && !Path::new(&backup).exists() {
        fs::write(&backup, current)?;
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".new");
    fs::write(&temporary, next)?;
    fs::rename(temporary, path)
}

fn sections(text: &str) -> Vec<(String, Vec<String>)> {
    let mut list = vec![(String::new(), Vec::new())];
    for line in text.lines() {
        if line.starts_with('[') && line.ends_with(']') {
            list.push((line[1..line.len() - 1].to_string(), Vec::new()));
        } else if !line.trim().is_empty()
            && let Some((_, lines)) = list.last_mut()
        {
            lines.push(line.to_string());
        }
    }
    list
}

fn join(list: &[(String, Vec<String>)]) -> String {
    let mut text = String::new();
    for (name, lines) in list {
        if name.is_empty() && lines.is_empty() {
            continue;
        }
        if !text.is_empty() {
            text.push('\n');
        }
        if !name.is_empty() {
            text.push_str(&format!("[{name}]\n"));
        }
        for line in lines {
            text.push_str(line);
            text.push('\n');
        }
    }
    text
}

fn colors(name: &str) -> bool {
    name.starts_with("Colors:") || name.starts_with("ColorEffects:") || name == "WM"
}

fn with_scheme(current: &str, scheme: &str, name: &str) -> String {
    let mut list = sections(current);
    list.retain(|(section, _)| !colors(section));
    list.extend(
        sections(scheme)
            .into_iter()
            .filter(|(section, _)| colors(section)),
    );
    set_key(&join(&list), "General", "ColorScheme", name)
}

fn set_key(text: &str, section: &str, key: &str, value: &str) -> String {
    let mut list = sections(text);
    let at = list
        .iter()
        .position(|(name, _)| name == section)
        .unwrap_or_else(|| {
            list.push((section.to_string(), Vec::new()));
            list.len() - 1
        });
    let lines = &mut list[at].1;
    let entry = format!("{key}={value}");
    let found = lines
        .iter()
        .position(|line| line.split_once('=').is_some_and(|(k, _)| k.trim() == key));
    match found {
        Some(line) => lines[line] = entry,
        None => lines.push(entry),
    }
    join(&list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scheme_replaces_colors_and_keeps_the_rest() {
        let current = "[General]\nterminal=konsole\nColorScheme=BreezeLight\n\n[Colors:View]\nold=1\n\n[KDE]\nSingleClick=false\n";
        let scheme = "[General]\nName=Dark\n\n[Colors:View]\nnew=2\n";
        let next = with_scheme(current, scheme, "BreezeDark");
        assert!(next.contains("terminal=konsole"));
        assert!(next.contains("SingleClick=false"));
        assert!(next.contains("ColorScheme=BreezeDark"));
        assert!(next.contains("new=2"));
        assert!(!next.contains("old=1") && !next.contains("Name=Dark"));
        assert_eq!(
            with_scheme(&next, scheme, "BreezeDark"),
            with_scheme(&next, scheme, "BreezeDark")
        );
    }

    #[test]
    fn dialog_defaults_keep_the_choice_of_the_user() {
        let chosen = with_dialog_defaults("[KFileDialog Settings]\nPlaces Icons Static Size=32\n");
        assert!(chosen.contains("Static Size=32"));
        assert!(chosen.contains("Auto-resize=false"));
    }

    #[test]
    fn colors_change_by_group_and_unknown_keys_stay() {
        let scheme = "[Colors:View]\nBackgroundNormal=1,1,1\nForegroundVisited=2,2,2\n";
        let dark = recolored(scheme, false, false);
        assert!(dark.contains("BackgroundNormal=17,18,20"));
        assert!(dark.contains("ForegroundVisited=2,2,2"));
        assert!(recolored(scheme, false, true).contains("BackgroundNormal=255,255,255"));
    }

    #[test]
    fn leaving_gives_back_the_colors_and_keeps_other_changes() {
        let config = std::env::temp_dir().join(format!("lume-look-{}", std::process::id()));
        let _ = fs::remove_dir_all(&config);
        fs::create_dir_all(&config).unwrap();
        let path = config.join("kdeglobals");
        let before = "[General]\nColorScheme=BreezeLight\n\n[Colors:View]\nmine=1\n";
        fs::write(&path, before).unwrap();

        save(&config).unwrap();
        let scheme = "[Colors:View]\nlume=2\n";
        let applied = with_dialog_defaults(&with_scheme(before, scheme, "Lume"));
        fs::write(&path, format!("{applied}\n[KDE]\nSingleClick=false\n")).unwrap();
        // A second start without a restore must not keep Lume's own colors.
        save(&config).unwrap();
        assert!(load(&config).unwrap());

        let after = fs::read_to_string(&path).unwrap();
        assert!(after.contains("ColorScheme=BreezeLight") && after.contains("mine=1"));
        assert!(after.contains("SingleClick=false"));
        assert!(!after.contains("lume=2") && !after.contains(DIALOG));
        assert!(!config.join("gtk-3.0").exists());
        assert!(!load(&config).unwrap());
        fs::remove_dir_all(config).unwrap();
    }

    #[test]
    fn colors_left_by_an_older_version_come_from_its_backup() {
        let config = std::env::temp_dir().join(format!("lume-old-{}", std::process::id()));
        let _ = fs::remove_dir_all(&config);
        fs::create_dir_all(&config).unwrap();
        fs::write(config.join("kdeglobals"), "[General]\nColorScheme=Lume\n").unwrap();
        fs::write(
            config.join("kdeglobals.lume-backup"),
            "[General]\nColorScheme=Mine\n",
        )
        .unwrap();
        save(&config).unwrap();
        assert!(load(&config).unwrap());
        let after = fs::read_to_string(config.join("kdeglobals")).unwrap();
        assert!(after.contains("ColorScheme=Mine"));
        fs::remove_dir_all(config).unwrap();
    }

    #[test]
    fn a_key_is_added_once() {
        let once = set_key("", "Settings", "dark", "1");
        assert_eq!(set_key(&once, "Settings", "dark", "1"), once);
        assert_eq!(once, "[Settings]\ndark=1\n");
    }
}
