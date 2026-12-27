use std::{
    env, fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

const MARK: &str = "X-Lume=true";
const REPLACED: [&str; 7] = [
    "Name",
    "Comment",
    "Exec",
    "Icon",
    "Terminal",
    "TryExec",
    "DBusActivatable",
];

#[derive(Default, Clone, Debug, PartialEq)]
pub struct Launcher {
    pub name: String,
    pub description: String,
    pub command: String,
    pub arguments: String,
    pub icon: String,
    pub terminal: bool,
}

pub fn user_directory() -> PathBuf {
    env::var_os("XDG_DATA_HOME")
        .map_or_else(
            || PathBuf::from(env::var("HOME").unwrap_or_default()).join(".local/share"),
            PathBuf::from,
        )
        .join("applications")
}

fn system_copy(id: &str) -> Option<PathBuf> {
    env::var("XDG_DATA_DIRS")
        .unwrap_or_else(|_| "/usr/local/share:/usr/share".into())
        .split(':')
        .map(|dir| Path::new(dir).join("applications").join(id))
        .find(|path| path.is_file())
}

fn backup(directory: &Path, id: &str) -> PathBuf {
    directory.join(format!("{id}.bak"))
}

fn marked(path: &Path) -> bool {
    fs::read_to_string(path).is_ok_and(|text| text.lines().any(|line| line == MARK))
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Origin {
    Untouched,
    Changed,
    Created,
}

pub fn origin(id: &str) -> Origin {
    let directory = user_directory();
    if !marked(&directory.join(id)) {
        Origin::Untouched
    } else if backup(&directory, id).is_file() || system_copy(id).is_some() {
        Origin::Changed
    } else {
        Origin::Created
    }
}

pub fn command_line(exec: &str) -> String {
    exec.split_whitespace()
        .filter(|part| {
            !(part.len() == 2 && part.starts_with('%') && *part != "%%") && !part.starts_with("@@")
        })
        .collect::<Vec<_>>()
        .join(" ")
        .replace("%%", "%")
}

pub fn split(exec: &str) -> (String, String) {
    let mut quoted = false;
    let mut escaped = false;
    for (at, c) in exec.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            ' ' if !quoted => return (exec[..at].to_string(), exec[at + 1..].trim().to_string()),
            _ => {}
        }
    }
    (exec.to_string(), String::new())
}

pub fn quote(path: &str) -> String {
    let safe = |c: char| c.is_alphanumeric() || "/._-+".contains(c);
    if path.chars().all(safe) {
        return path.to_string();
    }
    let mut quoted = String::from("\"");
    for c in path.chars() {
        if matches!(c, '"' | '\\' | '$' | '`') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted.push('"');
    quoted
}

fn clean(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_string()
}

fn compose(original: &str, launcher: &Launcher) -> String {
    let exec = clean(&format!(
        "{} {}",
        launcher.command.trim(),
        launcher.arguments.trim()
    ));
    let mut entry = vec![
        "[Desktop Entry]".to_string(),
        "Type=Application".to_string(),
        format!("Name={}", clean(&launcher.name)),
        format!("Comment={}", clean(&launcher.description)),
        format!("Exec={}", exec.replace('%', "%%")),
        format!("Icon={}", clean(&launcher.icon)),
        format!("Terminal={}", launcher.terminal),
        MARK.to_string(),
    ];
    let mut others = Vec::new();
    let mut group = "";
    for line in original.lines() {
        if line.starts_with('[') {
            group = line;
        }
        if group == "[Desktop Entry]" {
            let Some((key, _)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim().split('[').next().unwrap_or_default();
            if key != "Type" && key != "X-Lume" && !REPLACED.contains(&key) {
                entry.push(line.to_string());
            }
        } else if !group.is_empty() {
            others.push(line.to_string());
        }
    }
    entry.extend(others);
    entry.join("\n") + "\n"
}

fn slug(name: &str) -> String {
    super::apps::fold(name)
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(40)
        .collect()
}

fn new_id(directory: &Path, name: &str) -> String {
    let slug = slug(name);
    (1..)
        .map(|number| match number {
            1 => format!("lume-{slug}.desktop"),
            _ => format!("lume-{slug}-{number}.desktop"),
        })
        .find(|id| !directory.join(id).exists() && system_copy(id).is_none())
        .unwrap_or_default()
}

fn check(launcher: &Launcher) -> io::Result<()> {
    if clean(&launcher.name).is_empty() {
        return Err(io::Error::other("Give the launcher a name"));
    }
    if clean(&launcher.command).is_empty() {
        return Err(io::Error::other("Give the launcher a command"));
    }
    Ok(())
}

fn hidden_backup(path: &Path) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(".{name}.bak"))
}

pub fn file_origin(path: &Path) -> Origin {
    if !marked(path) {
        Origin::Untouched
    } else if hidden_backup(path).is_file() {
        Origin::Changed
    } else {
        Origin::Created
    }
}

pub fn save_file(directory: &Path, path: Option<&Path>, launcher: &Launcher) -> io::Result<()> {
    check(launcher)?;
    fs::create_dir_all(directory)?;
    let target = path.map_or_else(
        || {
            let slug = slug(&launcher.name);
            (1..)
                .map(|number| match number {
                    1 => directory.join(format!("{slug}.desktop")),
                    _ => directory.join(format!("{slug}-{number}.desktop")),
                })
                .find(|path| !path.exists() && !path.is_symlink())
                .unwrap_or_default()
        },
        Path::to_path_buf,
    );
    if target.is_file() && !marked(&target) {
        fs::copy(&target, hidden_backup(&target))?;
    }
    let original = fs::read_to_string(&target).unwrap_or_default();
    fs::write(&target, compose(&original, launcher))?;
    fs::set_permissions(&target, fs::Permissions::from_mode(0o755))
}

pub fn restore_file(path: &Path) -> io::Result<()> {
    if !marked(path) {
        return Ok(());
    }
    let saved = hidden_backup(path);
    if saved.is_file() {
        fs::rename(saved, path)
    } else {
        fs::remove_file(path)
    }
}

pub fn save(id: Option<&str>, launcher: &Launcher) -> io::Result<String> {
    check(launcher)?;
    let directory = user_directory();
    fs::create_dir_all(&directory)?;
    let id = id.map_or_else(|| new_id(&directory, &launcher.name), str::to_string);
    let target = directory.join(&id);
    if target.is_file() && !marked(&target) {
        fs::copy(&target, backup(&directory, &id))?;
    }
    let original = fs::read_to_string(&target)
        .ok()
        .or_else(|| system_copy(&id).and_then(|path| fs::read_to_string(path).ok()))
        .unwrap_or_default();
    fs::write(&target, compose(&original, launcher))?;
    Ok(id)
}

pub fn restore(id: &str) -> io::Result<()> {
    let directory = user_directory();
    let target = directory.join(id);
    if !marked(&target) {
        return Ok(());
    }
    let saved = backup(&directory, id);
    if saved.is_file() {
        fs::rename(saved, target)
    } else {
        fs::remove_file(target)
    }
}

pub fn from_file(path: &Path) -> io::Result<String> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| io::Error::other("unreadable file name"))?;
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() {
        return Err(io::Error::other("only launchers and programs can be added"));
    }
    if name.ends_with(".desktop") {
        let directory = user_directory();
        if directory.join(name).exists() || system_copy(name).is_some() {
            return Ok(name.to_string());
        }
        let text = fs::read_to_string(path)?;
        if !text.lines().any(|line| line.trim() == "Type=Application") {
            return Err(io::Error::other("not an application launcher"));
        }
        fs::create_dir_all(&directory)?;
        let marked = text.replacen("[Desktop Entry]", &format!("[Desktop Entry]\n{MARK}"), 1);
        fs::write(directory.join(name), marked)?;
        return Ok(name.to_string());
    }
    if metadata.permissions().mode() & 0o111 == 0 {
        return Err(io::Error::other("only launchers and programs can be added"));
    }
    let command = quote(&path.to_string_lossy());
    let directory = user_directory();
    let existing = fs::read_dir(&directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".desktop"))
        .find(|entry| {
            fs::read_to_string(entry.path()).is_ok_and(|text| {
                text.lines()
                    .any(|line| line == format!("Exec={}", command.replace('%', "%%")))
            })
        });
    if let Some(entry) = existing {
        return Ok(entry.file_name().to_string_lossy().into_owned());
    }
    save(
        None,
        &Launcher {
            name: name.to_string(),
            command,
            icon: "application-x-executable".to_string(),
            ..Default::default()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composed_entries_keep_unrelated_keys() {
        let original = "[Desktop Entry]\nName=Old\nName[pt]=Velho\nCategories=Utility;\nExec=old %U\n\n[Desktop Action new]\nName=New";
        let launcher = Launcher {
            name: "New\nExec=evil".into(),
            command: "tool".into(),
            arguments: "--level 50%".into(),
            ..Default::default()
        };
        let text = compose(original, &launcher);
        assert!(text.contains("Name=NewExec=evil\n"));
        assert!(text.contains("Exec=tool --level 50%%\n"));
        assert!(text.contains("Categories=Utility;"));
        assert!(text.contains("[Desktop Action new]\nName=New"));
        assert!(!text.contains("Velho"));
        assert_eq!(text.matches("\nExec=").count(), 1);
    }

    #[test]
    fn desktop_launchers_can_be_reset_or_deleted() {
        let directory = env::temp_dir().join(format!("lume-test-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let launcher = Launcher {
            name: "My Tool".into(),
            command: "tool".into(),
            ..Default::default()
        };
        save_file(&directory, None, &launcher).unwrap();
        let created = directory.join("my-tool.desktop");
        assert_eq!(file_origin(&created), Origin::Created);
        restore_file(&created).unwrap();
        assert!(!created.exists());

        let own = directory.join("own.desktop");
        fs::write(&own, "[Desktop Entry]\nName=Own\nExec=own\n").unwrap();
        restore_file(&own).unwrap();
        assert!(own.exists());
        save_file(&directory, Some(&own), &launcher).unwrap();
        assert_eq!(file_origin(&own), Origin::Changed);
        restore_file(&own).unwrap();
        assert!(fs::read_to_string(&own).unwrap().contains("Name=Own\n"));
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn command_lines_drop_field_codes() {
        assert_eq!(command_line("tool %U --level 50%% @@u"), "tool --level 50%");
    }

    #[test]
    fn quoted_commands_split_from_arguments() {
        let command = quote("/home/a/my \"tool\"");
        let (first, rest) = split(&format!("{command} -v x"));
        assert_eq!((first, rest), (command, "-v x".to_string()));
    }
}
