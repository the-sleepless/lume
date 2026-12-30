use crate::services::userdirs;
use std::os::unix::fs::PermissionsExt;
use std::{
    fs,
    path::{Path, PathBuf},
};

const LIMIT: usize = 60;

#[derive(Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub icon: String,
    pub exec: Option<String>,
    pub terminal: bool,
}

pub fn directory() -> PathBuf {
    userdirs::path("DESKTOP", "Desktop")
}

pub fn icon_for(path: &Path) -> &'static str {
    if path.is_dir() {
        return "folder";
    }
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "svg" | "gif" => "image-x-generic",
        "mp3" | "ogg" | "flac" | "wav" => "audio-x-generic",
        "mp4" | "mkv" | "webm" => "video-x-generic",
        "pdf" => "application-pdf",
        "zip" | "tar" | "gz" | "zst" | "xz" => "package-x-generic",
        _ => "text-x-generic",
    }
}

fn shortcut(path: &PathBuf) -> Option<(String, String, String, bool)> {
    let content = fs::read_to_string(path).ok()?;
    let mut inside = false;
    let (mut name, mut icon, mut exec) = (None, String::new(), None);
    let mut terminal = false;
    for line in content.lines() {
        if line.starts_with('[') {
            inside = line == "[Desktop Entry]";
        } else if inside && let Some((key, value)) = line.split_once('=') {
            match key.trim() {
                "Name" => name = Some(value.trim().to_string()),
                "Icon" => icon = value.trim().to_string(),
                "Exec" => exec = Some(value.trim().to_string()),
                "Terminal" => terminal = value.trim() == "true",
                _ => {}
            }
        }
    }
    let exec = crate::services::launchers::command_line(&exec?);
    Some((name?, icon, exec, terminal))
}

fn runnable(path: &PathBuf) -> bool {
    fs::metadata(path).is_ok_and(|data| data.is_file() && data.permissions().mode() & 0o111 != 0)
}

pub fn list() -> Vec<Entry> {
    let mut entries: Vec<Entry> = fs::read_dir(directory())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|file| {
            let name = file.file_name().into_string().ok()?;
            if name.starts_with('.') {
                return None;
            }
            let path = file.path();
            let launcher = (name.ends_with(".desktop") && runnable(&path))
                .then(|| shortcut(&path))
                .flatten();
            Some(match launcher {
                Some((name, icon, exec, terminal)) => Entry {
                    name,
                    path,
                    icon,
                    exec: Some(exec),
                    terminal,
                },
                None => Entry {
                    name,
                    icon: icon_for(&path).to_string(),
                    path,
                    exec: None,
                    terminal: false,
                },
            })
        })
        .collect();
    entries.sort_by_key(|entry| (!entry.path.is_dir(), entry.name.to_lowercase()));
    entries.truncate(LIMIT);
    entries
}
