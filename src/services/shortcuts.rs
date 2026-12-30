use crate::i18n;
use smithay::input::keyboard::{Keysym, ModifiersState, xkb};

use crate::services::settings;

#[derive(Clone, Copy, PartialEq)]
pub enum Command {
    Terminal,
    Cycle,
    SnapLeft,
    SnapRight,
    Maximize,
    CloseWindow,
    Menu,
    Files,
    Settings,
    Leave,
    NextDesktop,
    PreviousDesktop,
    SendNext,
    SendPrevious,
    Overview,
    Tiling,
    Screenshot,
    ShowDesktop,
    Framegen,
    Disconnect,
}

pub const CTRL: u32 = 1;
pub const ALT: u32 = 2;
pub const SHIFT: u32 = 4;
pub const SUPER: u32 = 8;

/// The settings keep a changed shortcut by its position here: add new ones at the end.
pub const LIST: [(Command, &str, u32, u32); 20] = [
    (Command::Terminal, "Open the terminal", CTRL | ALT, 0xff0d),
    (Command::Cycle, "Switch windows", ALT, 0xff09),
    (
        Command::SnapLeft,
        "Window to the left half",
        CTRL | ALT,
        0xff51,
    ),
    (
        Command::SnapRight,
        "Window to the right half",
        CTRL | ALT,
        0xff53,
    ),
    (Command::Maximize, "Maximize the window", CTRL | ALT, 0xff52),
    (Command::CloseWindow, "Close the window", ALT, 0xffc1),
    (Command::Menu, "Application menu", SUPER, 0x61),
    (Command::Files, "Open files", SUPER, 0x65),
    (Command::Settings, "Open settings", SUPER, 0x69),
    (Command::Leave, "Leave to the login screen", SUPER, 0x6c),
    (Command::NextDesktop, "Next desktop", CTRL | SUPER, 0xff53),
    (
        Command::PreviousDesktop,
        "Previous desktop",
        CTRL | SUPER,
        0xff51,
    ),
    (
        Command::SendNext,
        "Window to the next desktop",
        CTRL | SUPER | SHIFT,
        0xff53,
    ),
    (
        Command::SendPrevious,
        "Window to the previous desktop",
        CTRL | SUPER | SHIFT,
        0xff51,
    ),
    (Command::Overview, "Overview", SUPER, 0x77),
    (Command::Tiling, "Automatic tiling on or off", SUPER, 0x74),
    (Command::Screenshot, "Take a screenshot", 0, 0xff61),
    (Command::ShowDesktop, "Show the desktop", SUPER, 0x64),
    (
        Command::Framegen,
        "Frame generation on or off",
        CTRL | ALT,
        0x67,
    ),
    (
        Command::Disconnect,
        "Disconnect assistants",
        CTRL | ALT,
        0xff1b,
    ),
];

pub fn mask(modifiers: &ModifiersState) -> u32 {
    [
        (modifiers.ctrl, CTRL),
        (modifiers.alt, ALT),
        (modifiers.shift, SHIFT),
        (modifiers.logo, SUPER),
    ]
    .into_iter()
    .filter_map(|(on, bit)| on.then_some(bit))
    .sum()
}

pub fn key(index: usize) -> String {
    format!("shortcut-{index}")
}

pub fn decode(stored: &str) -> Option<(u32, u32)> {
    let (mods, sym) = stored.split_once(':')?;
    Some((mods.parse().ok()?, sym.parse().ok()?))
}

fn parse(index: usize, stored: &str) -> (u32, u32) {
    decode(stored).unwrap_or((LIST[index].2, LIST[index].3))
}

pub fn binding(index: usize) -> (u32, u32) {
    parse(index, &settings::text(&key(index)))
}

pub fn find(mods: u32, sym: u32) -> Option<Command> {
    (0..LIST.len())
        .find(|&index| binding(index) == (mods, sym))
        .map(|index| LIST[index].0)
}

pub const GROUPS: [(&str, &[Command]); 4] = [
    (
        "Windows",
        &[
            Command::Cycle,
            Command::SnapLeft,
            Command::SnapRight,
            Command::Maximize,
            Command::CloseWindow,
            Command::Tiling,
            Command::ShowDesktop,
        ],
    ),
    (
        "Desktops",
        &[
            Command::Overview,
            Command::NextDesktop,
            Command::PreviousDesktop,
            Command::SendNext,
            Command::SendPrevious,
        ],
    ),
    (
        "Applications",
        &[
            Command::Menu,
            Command::Terminal,
            Command::Files,
            Command::Settings,
        ],
    ),
    (
        "System",
        &[
            Command::Leave,
            Command::Screenshot,
            Command::Framegen,
            Command::Disconnect,
        ],
    ),
];

pub fn index_of(command: Command) -> Option<usize> {
    LIST.iter().position(|entry| entry.0 == command)
}

fn owner(index: usize, combination: (u32, u32), read: &dyn Fn(&str) -> String) -> Option<usize> {
    (0..LIST.len()).find(|&other| other != index && parse(other, &read(&key(other))) == combination)
}

/// Whether a combination may be taken from the focused window.
pub fn usable(mods: u32, sym: u32) -> bool {
    let function_key = (0xffbe..=0xffc9).contains(&sym);
    mods & (CTRL | ALT | SUPER) != 0 || function_key || sym == 0xff61
}

fn from_kde(text: &str) -> Option<(u32, u32)> {
    let mut parts: Vec<&str> = text.trim().split('+').collect();
    let key = parts.pop()?;
    let mut mods = 0;
    for part in parts {
        mods |= match part {
            "Meta" => SUPER,
            "Ctrl" => CTRL,
            "Alt" => ALT,
            "Shift" => SHIFT,
            _ => return None,
        };
    }
    let name = match key {
        "Esc" => "Escape",
        "Del" => "Delete",
        "Ins" => "Insert",
        "PgUp" => "Prior",
        "PgDown" => "Next",
        "Space" => "space",
        "." => "period",
        "," => "comma",
        other => other,
    };
    let sym = xkb::keysym_from_name(name, xkb::KEYSYM_CASE_INSENSITIVE).raw();
    (sym != 0 && usable(mods, sym)).then_some((mods, sym))
}

/// The keys an application suggests, in the notation of the portal, such as
/// `CTRL+ALT+space`.
pub fn from_portal(text: &str) -> Option<(u32, u32)> {
    let mut parts: Vec<&str> = text.trim().split('+').collect();
    let key = parts.pop()?;
    let mut mods = 0;
    for part in parts {
        mods |= match part.to_uppercase().as_str() {
            "LOGO" | "SUPER" | "META" => SUPER,
            "CTRL" => CTRL,
            "ALT" => ALT,
            "SHIFT" => SHIFT,
            _ => return None,
        };
    }
    let sym = xkb::keysym_from_name(key, xkb::KEYSYM_CASE_INSENSITIVE).raw();
    (sym != 0 && usable(mods, sym)).then_some((mods, sym))
}

/// Whether a shortcut in KDE's notation is this one.
pub fn declares(text: &str, mods: u32, sym: u32) -> bool {
    from_kde(text) == Some((mods, sym))
}

pub fn app_key(app: &str) -> String {
    format!("{APP_PREFIX}{app}")
}

/// The stored value of an application whose shortcut was removed.
pub const NONE: &str = "none";
pub const APP_PREFIX: &str = "app-shortcut-";
pub const GLOBAL_PREFIX: &str = "global-shortcut-";

pub struct AppBinding<'a> {
    pub app: &'a str,
    pub mods: u32,
    pub sym: u32,
}

/// The shortcut of each application that has one. Lume's own come first, then
/// the ones the user chose, then the defaults the applications declare.
pub fn app_bindings<'a>(
    apps: impl Iterator<Item = (&'a str, &'a [String])>,
    read: &dyn Fn(&str) -> String,
) -> Vec<AppBinding<'a>> {
    let mut taken: Vec<(u32, u32)> = (0..LIST.len())
        .map(|index| parse(index, &read(&key(index))))
        .collect();
    let mut list = Vec::new();
    let mut defaults = Vec::new();
    for (app, declared) in apps {
        let stored = read(&app_key(app));
        if stored.is_empty() {
            defaults.push((app, declared));
        } else if let Some((mods, sym)) = decode(&stored)
            && !taken.contains(&(mods, sym))
        {
            taken.push((mods, sym));
            list.push(AppBinding { app, mods, sym });
        }
    }
    for (app, declared) in defaults {
        if let Some((mods, sym)) = declared
            .iter()
            .filter_map(|text| from_kde(text))
            .find(|combination| !taken.contains(combination))
        {
            taken.push((mods, sym));
            list.push(AppBinding { app, mods, sym });
        }
    }
    list
}

/// Like `propose`, for an application. `others` are the other applications'
/// shortcuts with their names.
pub fn propose_app(
    app: &str,
    mods: u32,
    sym: u32,
    others: &[(&str, &str, u32, u32)],
    read: &dyn Fn(&str) -> String,
) -> Result<(String, String), String> {
    if !usable(mods, sym) {
        return Err("Use Ctrl, Alt or Super with the key".into());
    }
    let command = owner(LIST.len(), (mods, sym), read).map(|other| i18n::tr(LIST[other].1));
    let other = others
        .iter()
        .find(|other| other.0 != app && (other.2, other.3) == (mods, sym))
        // A declared default gives way to the user's choice.
        .filter(|other| !read(&app_key(other.0)).is_empty())
        .map(|other| i18n::tr(other.1));
    if let Some(name) = command.or(other) {
        return Err(i18n::fill("Already used by \"{}\"", &[name]));
    }
    Ok((app_key(app), format!("{mods}:{sym}")))
}

/// Keys for an action an application runs in the background. Lume's own and
/// the applications' launch shortcuts come first, and so do other actions.
pub fn propose_global(
    mods: u32,
    sym: u32,
    launchers: &[(&str, &str, u32, u32)],
    others: &[(String, (u32, u32))],
    read: &dyn Fn(&str) -> String,
) -> Result<String, String> {
    if !usable(mods, sym) {
        return Err("Use Ctrl, Alt or Super with the key".into());
    }
    let command = owner(LIST.len(), (mods, sym), read).map(|other| i18n::tr(LIST[other].1));
    let launcher = launchers
        .iter()
        .find(|entry| (entry.2, entry.3) == (mods, sym))
        .map(|entry| i18n::tr(entry.1));
    let action = others
        .iter()
        .find(|other| other.1 == (mods, sym))
        .map(|other| other.0.as_str());
    if let Some(name) = command.or(launcher).or(action) {
        return Err(i18n::fill("Already used by \"{}\"", &[name]));
    }
    Ok(format!("{mods}:{sym}"))
}

/// The change that removes an application's shortcut, or brings its default
/// back when the user had replaced or removed it.
pub fn clear_app(app: &str, declared: bool, read: &dyn Fn(&str) -> String) -> (String, String) {
    let key = app_key(app);
    let value = if declared && read(&key).is_empty() {
        NONE
    } else {
        ""
    };
    (key, value.into())
}

pub fn propose(
    index: usize,
    mods: u32,
    sym: u32,
    read: &dyn Fn(&str) -> String,
) -> Result<(String, String), String> {
    if !usable(mods, sym) {
        return Err("Use Ctrl, Alt or Super with the key".into());
    }
    if let Some(other) = owner(index, (mods, sym), read) {
        return Err(i18n::fill(
            "Already used by \"{}\"",
            &[i18n::tr(LIST[other].1)],
        ));
    }
    Ok((key(index), format!("{mods}:{sym}")))
}

pub fn changed(index: usize, read: &dyn Fn(&str) -> String) -> bool {
    parse(index, &read(&key(index))) != (LIST[index].2, LIST[index].3)
}

pub fn restore(index: usize, read: &dyn Fn(&str) -> String) -> Result<(String, String), String> {
    if let Some(other) = owner(index, (LIST[index].2, LIST[index].3), read) {
        return Err(i18n::fill(
            "The original is now used by \"{}\"",
            &[i18n::tr(LIST[other].1)],
        ));
    }
    Ok((key(index), String::new()))
}

pub fn all_keys() -> impl Iterator<Item = String> {
    (0..LIST.len()).map(key)
}

pub fn keys(index: usize, read: &dyn Fn(&str) -> String) -> Vec<String> {
    let (mods, sym) = parse(index, &read(&key(index)));
    names(mods, sym)
}

pub fn names(mods: u32, sym: u32) -> Vec<String> {
    let mut parts: Vec<String> = [
        (CTRL, "Ctrl"),
        (ALT, "Alt"),
        (SHIFT, "Shift"),
        (SUPER, "Super"),
    ]
    .into_iter()
    .filter(|(bit, _)| mods & bit != 0)
    .map(|(_, name)| name.to_string())
    .collect();
    let name = xkb::keysym_get_name(Keysym::new(sym));
    parts.push(match name.as_str() {
        "Return" => "Enter".into(),
        "Escape" => "Esc".into(),
        "period" => ".".into(),
        other if other.chars().count() == 1 => other.to_uppercase(),
        other => {
            let mut letters = other.chars();
            let first = letters.next().map(|c| c.to_uppercase().to_string());
            first.unwrap_or_default() + letters.as_str()
        }
    });
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_is_listed_in_one_group() {
        let grouped: Vec<Command> = GROUPS
            .iter()
            .flat_map(|(_, list)| list.iter().copied())
            .collect();
        assert_eq!(grouped.len(), LIST.len());
        for (command, ..) in LIST {
            assert!(grouped.iter().filter(|other| **other == command).count() == 1);
        }
    }

    #[test]
    fn a_combination_has_a_single_owner() {
        let leave = index_of(Command::Leave).unwrap();
        let files = index_of(Command::Files).unwrap();
        let (mods, sym) = binding(files);
        let read = |key: &str| settings::text(key);
        assert!(
            propose(leave, mods, sym, &read)
                .unwrap_err()
                .contains("Open files")
        );
        assert!(!changed(leave, &read));
    }

    #[test]
    fn suggested_keys_are_read_but_never_plain_ones() {
        assert_eq!(from_portal("CTRL+ALT+space"), Some((CTRL | ALT, 0x20)));
        assert_eq!(from_portal("LOGO+a"), Some((SUPER, 0x61)));
        assert_eq!(from_portal("a"), None);
        assert_eq!(from_portal("SHIFT+a"), None);
    }

    #[test]
    fn kde_notation_is_read() {
        assert_eq!(from_kde("Meta+E"), Some((SUPER, 0x65)));
        assert_eq!(from_kde("Ctrl+Alt+T"), Some((CTRL | ALT, 0x74)));
        assert_eq!(from_kde("Meta+Esc"), Some((SUPER, 0xff1b)));
        assert_eq!(from_kde("Print"), Some((0, 0xff61)));
        assert_eq!(from_kde("Tools"), None);
    }

    #[test]
    fn applications_never_take_a_used_combination() {
        let dolphin = ["Meta+E".to_string()];
        let monitor = ["Meta+Esc".to_string()];
        let chosen = format!("{CTRL}:{}", 0xff1b);
        let read = |key: &str| match key {
            "app-shortcut-monitor" => chosen.clone(),
            _ => String::new(),
        };
        let apps = [("dolphin", &dolphin[..]), ("monitor", &monitor[..])];
        let list = app_bindings(apps.into_iter(), &read);
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].app, list[0].mods), ("monitor", CTRL));
    }
}
