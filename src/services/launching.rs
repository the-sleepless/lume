//! How applications are opened: the arguments the user adds to all of them or
//! to one, and the switch that lets assistants read Electron and Chromium ones.
//!
//! Lume adds them to what it starts. For what other programs open, such as a
//! file opened in Dolphin, it writes copies of the desktop files into a folder
//! of its own that goes first in `XDG_DATA_DIRS`: nothing of the system or of
//! the user is touched. A file in the user's own folder still comes before them.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
};

use crate::services::{
    apps::{self, App},
    autoinject, dirs, launchers,
    process::find,
    settings,
    sync::lock,
};

pub const GLOBAL: &str = "launch-args";
/// The applications that get the accessibility switch when only some do.
pub const ASSISTED: &str = "assistant-apps";
const APP: &str = "launch-args-";
const ACCESSIBLE: &str = "--force-renderer-accessibility";

/// The values of `settings::ACCESSIBLE`.
pub const EVERY_APP: usize = 1;
pub const CHOSEN_APPS: usize = 2;

pub fn key(id: &str) -> String {
    format!("{APP}{id}")
}

pub fn assisted() -> Vec<String> {
    settings::text(ASSISTED)
        .split(';')
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn assisted_list(mut apps: Vec<String>, id: &str, chosen: bool) -> String {
    apps.retain(|other| other != id);
    if chosen {
        apps.push(id.to_string());
    }
    apps.join(";")
}

/// What to add when opening the application with this desktop file.
pub fn arguments(id: &str, exec: &str) -> String {
    let mut all = vec![settings::text(GLOBAL), settings::text(&key(id))];
    let wanted = match settings::ACCESSIBLE.get() {
        EVERY_APP => true,
        CHOSEN_APPS => assisted().iter().any(|other| other == id),
        _ => false,
    };
    if wanted && !exec.contains(ACCESSIBLE) && chromium(exec) {
        all.push(ACCESSIBLE.to_string());
    }
    all.retain(|part| !part.trim().is_empty());
    all.join(" ")
}

/// The arguments go before the files and addresses that `exec` is given, and
/// before the marks around them that sandboxes use.
fn inserted(exec: &str, arguments: &str) -> String {
    if arguments.is_empty() {
        return exec.to_string();
    }
    let given = |part: &str| (part.len() == 2 && part.starts_with('%')) || part.starts_with("@@");
    let at = exec
        .split(' ')
        .scan(0, |start, part| {
            let here = *start;
            *start += part.len() + 1;
            Some((here, part))
        })
        .find(|(_, part)| given(part))
        .map_or(exec.len(), |(at, _)| at);
    let (before, after) = exec.split_at(at);
    format!("{} {arguments} {after}", before.trim_end())
        .trim_end()
        .to_string()
}

/// The command that opens the application, with what the user adds to it.
pub fn command(id: &str, exec: &str) -> String {
    autoinject::preloaded(id, with_arguments(id, exec))
}

/// The command with the user's arguments, and no library.
pub fn with_arguments(id: &str, exec: &str) -> String {
    inserted(exec, &arguments(id, exec))
}

/// Whether the command starts an Electron or Chromium application. Reading the
/// program is slow enough to keep the answer.
pub fn chromium(exec: &str) -> bool {
    static KNOWN: Mutex<Option<HashMap<String, bool>>> = Mutex::new(None);
    if let Some(&known) = lock(&KNOWN).get_or_insert_default().get(exec) {
        return known;
    }
    let found = program(exec).is_some_and(|program| match program {
        Program::Flatpak(id) => flatpak_folders(&id)
            .iter()
            .any(|folder| packed_within(folder, 3)),
        Program::File(path) => uses_chromium(&path),
    });
    lock(&KNOWN)
        .get_or_insert_default()
        .insert(exec.to_string(), found);
    found
}

#[derive(PartialEq)]
enum Program {
    File(PathBuf),
    Flatpak(String),
}

fn program(exec: &str) -> Option<Program> {
    let mut words = exec.split_whitespace().map(|word| word.trim_matches('"'));
    let mut first = words.next()?;
    if first.ends_with("env") {
        first = words.find(|word| !word.contains('=') && !word.starts_with('-'))?;
    }
    if first.ends_with("flatpak") {
        let id = words.find(|word| !word.starts_with('-') && word.matches('.').count() >= 2)?;
        return Some(Program::Flatpak(id.to_string()));
    }
    let path = if first.contains('/') {
        PathBuf::from(first)
    } else {
        find(first)?
    };
    Some(Program::File(fs::canonicalize(path).ok()?))
}

/// Whether a command typed by hand opens the application of `exec`: the same
/// program, with everything the application's own command gives it.
pub fn same_application(command: &str, exec: &str) -> bool {
    let given: Vec<&str> = command.split_whitespace().collect();
    let needed = exec
        .split_whitespace()
        .skip(1)
        .filter(|word| !word.starts_with(['-', '%', '@']) && !word.contains('='));
    program(command).is_some_and(|found| program(exec) == Some(found))
        && needed.into_iter().all(|word| given.contains(&word))
}

fn flatpak_folders(id: &str) -> [PathBuf; 2] {
    let inside = format!("app/{id}/current/active/files");
    [
        Path::new("/var/lib/flatpak").join(&inside),
        dirs::data().join("flatpak").join(inside),
    ]
}

/// Chromium, and what embeds it, keeps these beside its program.
fn packed(folder: &Path) -> bool {
    ["chrome_100_percent.pak", "resources/app.asar"]
        .iter()
        .any(|name| folder.join(name).is_file())
}

fn packed_within(folder: &Path, depth: usize) -> bool {
    packed(folder)
        || depth > 0
            && fs::read_dir(folder).is_ok_and(|entries| {
                entries
                    .flatten()
                    .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                    .any(|entry| packed_within(&entry.path(), depth - 1))
            })
}

fn uses_chromium(path: &Path) -> bool {
    if path.parent().is_some_and(packed) {
        return true;
    }
    // Many are started by a script, which names the program or runs Electron.
    let Ok(script) = fs::File::open(path) else {
        return false;
    };
    let mut text = String::new();
    if io::Read::read_to_string(&mut io::Read::take(script, 64 * 1024), &mut text).is_err()
        || !text.starts_with("#!")
    {
        return false;
    }
    text.lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .flat_map(str::split_whitespace)
        .map(|word| word.trim_matches(['"', '\'']))
        .any(|word| {
            let name = word.rsplit('/').next().unwrap_or(word);
            name.strip_prefix("electron")
                .is_some_and(|version| version.chars().all(|c| c.is_ascii_digit()))
                || word.ends_with(".asar")
                || word.starts_with('/') && Path::new(word).parent().is_some_and(packed)
        })
}

/// Where the copies for other programs are, to go first in `XDG_DATA_DIRS`.
pub fn folder() -> PathBuf {
    dirs::data().join("lume/launch")
}

fn copy_of(text: &str, id: &str, hidden: bool) -> String {
    let mut out = String::new();
    for line in text.lines() {
        match line.split_once('=') {
            Some(("Exec", exec)) => {
                out.push_str(&format!("Exec={}\n", command(id, exec.trim())));
            }
            // It would be started over D-Bus, without the command.
            Some(("DBusActivatable" | "NoDisplay", _)) => {}
            _ => {
                out.push_str(line);
                out.push('\n');
                if line == "[Desktop Entry]" && hidden {
                    out.push_str("NoDisplay=true\n");
                }
            }
        }
    }
    out
}

/// Writes the copies anew for the applications of the system that need one.
pub fn publish(installed: &[App]) -> io::Result<()> {
    let target = folder().join("applications");
    fs::create_dir_all(&target)?;
    let mut kept = Vec::new();
    for dir in apps::system_data_dirs() {
        let Ok(entries) = fs::read_dir(dir.join("applications")) else {
            continue;
        };
        for entry in entries.flatten() {
            let id = entry.file_name().to_string_lossy().into_owned();
            if !id.ends_with(".desktop") || kept.contains(&id) {
                continue;
            }
            let hidden = apps::unwanted(&id);
            let changed = installed
                .iter()
                .find(|app| app.id == id)
                .is_some_and(|app| {
                    let exec = launchers::command_line(&app.exec);
                    command(&id, &exec) != exec
                });
            if !hidden && !changed {
                continue;
            }
            let copy = copy_of(&fs::read_to_string(entry.path())?, &id, hidden);
            let path = target.join(&id);
            if fs::read_to_string(&path).ok().as_deref() != Some(&copy) {
                fs::write(path, copy)?;
            }
            kept.push(id);
        }
    }
    for entry in fs::read_dir(&target)?.flatten() {
        if !kept
            .iter()
            .any(|id| *id == entry.file_name().to_string_lossy())
        {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_command_is_matched_to_its_application() {
        assert!(same_application("/usr/bin/true", "true %U"));
        assert!(same_application("true --hidden", "/usr/bin/true"));
        assert!(!same_application("false", "true"));
        assert!(same_application(
            "env A=1 true app.asar",
            "true app.asar %u"
        ));
        assert!(!same_application("true other.asar", "true app.asar"));
    }

    #[test]
    fn arguments_go_before_what_the_application_is_given() {
        assert_eq!(inserted("app", "--a"), "app --a");
        assert_eq!(inserted("app --b %U", "--a"), "app --b --a %U");
        assert_eq!(
            inserted("flatpak run org.a.B @@u %U @@", "--a"),
            "flatpak run org.a.B --a @@u %U @@"
        );
        assert_eq!(inserted("app %f", ""), "app %f");
    }

    #[test]
    fn electron_scripts_are_told_from_others() {
        let folder = std::env::temp_dir().join(format!("lume-chromium-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let script = folder.join("app");
        fs::write(
            &script,
            "#!/bin/sh\nexec electron37 /usr/lib/app/app.asar \"$@\"\n",
        )
        .unwrap();
        assert!(uses_chromium(&script));
        fs::write(&script, "#!/bin/sh\n# not electron\nexec /usr/bin/true\n").unwrap();
        assert!(!uses_chromium(&script));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_copy_of_an_entry_changes_only_how_it_starts() {
        let copy = copy_of(
            "[Desktop Entry]\nName=A\nExec=a %U\nDBusActivatable=true\n",
            "a.desktop",
            true,
        );
        assert_eq!(copy, "[Desktop Entry]\nNoDisplay=true\nName=A\nExec=a %U\n");
    }

    #[test]
    fn chosen_applications_are_listed_once() {
        let list = assisted_list(vec!["a".into(), "b".into()], "a", true);
        assert_eq!(list, "b;a");
        assert_eq!(assisted_list(vec!["a".into()], "a", false), "");
    }
}
