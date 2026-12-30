use crate::i18n;
use crate::services::settings;
use std::{
    collections::HashSet,
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use crate::core::wake::wake;

pub struct App {
    pub id: String,
    pub name: String,
    pub description: String,
    /// Generic name and keywords, for the search.
    pub tags: Vec<String>,
    pub exec: String,
    pub terminal: bool,
    pub icon: String,
    pub wm_class: String,
    /// Default shortcuts in KDE's notation, such as `Meta+E`.
    pub shortcuts: Vec<String>,
    pub actions: Vec<Action>,
    pub category: usize,
}

/// Something else an application does, such as a new private window, with the
/// shortcuts it declares for it.
#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub name: String,
    pub exec: String,
    pub shortcuts: Vec<String>,
}

pub const CATEGORIES: [(&str, &[&str]); 8] = [
    ("Games", &["Game"]),
    ("Internet", &["Network"]),
    ("Multimedia", &["AudioVideo", "Audio", "Video"]),
    ("Graphics", &["Graphics"]),
    ("Office", &["Office"]),
    ("Development", &["Development"]),
    ("System", &["System", "Settings"]),
    ("Utilities", &["Utility"]),
];

/// Where the applications of the system are, without the user's own folder.
pub fn system_data_dirs() -> Vec<PathBuf> {
    let listed = env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    with_flatpak(&crate::services::dirs::data(), &listed)
}

/// Flatpak adds its folders to the variable only at login, too late for the
/// session in which it is installed.
fn with_flatpak(data_home: &Path, listed: &str) -> Vec<PathBuf> {
    let listed: Vec<_> = listed
        .split(':')
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .collect();
    let mut dirs = vec![
        data_home.join("flatpak/exports/share"),
        PathBuf::from("/var/lib/flatpak/exports/share"),
    ];
    dirs.retain(|dir| !listed.contains(dir));
    dirs.extend(listed);
    dirs
}

pub fn data_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![crate::services::dirs::data()];
    dirs.extend(system_data_dirs());
    dirs
}

fn stamp(dirs: &[PathBuf]) -> u64 {
    let mut hasher = DefaultHasher::new();
    let mut touch = |path: PathBuf| {
        if let Ok(modified) = fs::metadata(&path).and_then(|data| data.modified()) {
            (path, modified).hash(&mut hasher);
        }
    };
    for dir in dirs {
        for name in ["applications", "pixmaps", "icons"] {
            touch(dir.join(name));
        }
        let sizes = fs::read_dir(dir.join("icons/hicolor"))
            .into_iter()
            .flatten()
            .flatten();
        for size in sizes {
            touch(size.path().join("apps"));
        }
    }
    hasher.finish()
}

const CHECK: Duration = Duration::from_secs(2);

pub struct Installed {
    checked: Instant,
    loaded: u64,
    seen: u64,
}

impl Installed {
    pub fn new() -> Self {
        let now = stamp(&data_dirs());
        Self {
            checked: Instant::now(),
            loaded: now,
            seen: now,
        }
    }

    pub fn changed(&mut self) -> bool {
        if self.checked.elapsed() < CHECK {
            return false;
        }
        self.checked = Instant::now();
        let now = stamp(&data_dirs());
        let settled = now == self.seen;
        self.seen = now;
        if !settled || now == self.loaded {
            return false;
        }
        self.loaded = now;
        true
    }
}

pub const SETTINGS_APP: &str = "lume-settings.desktop";
pub const SCREENSHOT_APP: &str = "lume-screenshot.desktop";

/// Whether it is one of Lume's own, which have no desktop file.
pub fn own(id: &str) -> bool {
    [SETTINGS_APP, SCREENSHOT_APP].contains(&id)
}

fn settings_app() -> App {
    App {
        id: SETTINGS_APP.to_string(),
        name: "Settings".to_string(),
        description: "Lume appearance, devices and system".to_string(),
        tags: Vec::new(),
        exec: String::new(),
        terminal: false,
        icon: "preferences-system".to_string(),
        wm_class: crate::core::appwindow::APP_ID.to_string(),
        shortcuts: Vec::new(),
        actions: Vec::new(),
        category: CATEGORIES.len() - 2,
    }
}

fn screenshot_app() -> App {
    App {
        id: SCREENSHOT_APP.to_string(),
        name: "Screenshot".to_string(),
        description: "Capture an area, a window or the screen".to_string(),
        tags: Vec::new(),
        exec: String::new(),
        terminal: false,
        icon: "applets-screenshooter".to_string(),
        wm_class: String::new(),
        shortcuts: Vec::new(),
        actions: Vec::new(),
        category: CATEGORIES.len() - 1,
    }
}

static LIST: Mutex<Option<Arc<Vec<App>>>> = Mutex::new(None);
static REFRESHED: AtomicBool = AtomicBool::new(false);

fn keep(apps: Vec<App>) -> Arc<Vec<App>> {
    let apps = Arc::new(apps);
    if let Ok(mut list) = LIST.lock() {
        *list = Some(apps.clone());
    }
    apps
}

/// What to call the application that goes by `id`, which may be its desktop
/// file, its window class or whatever it chose to tell.
pub fn name(id: &str) -> String {
    pretty(&list(), id)
}

/// Like `name`, for the file name of a running program.
pub fn program_name(program: &str) -> String {
    /// Run many applications, so naming one of them would mislead.
    const SHARED: [&str; 7] = [
        "sh", "bash", "env", "python", "python3", "electron", "flatpak",
    ];
    let apps = list();
    let owner = apps.iter().find(|app| {
        app.exec
            .split_whitespace()
            .next()
            .and_then(|command| command.rsplit('/').next())
            == Some(program)
    });
    match owner {
        Some(app) if !SHARED.contains(&program) => i18n::tr(&app.name).to_string(),
        _ => pretty(&apps, program),
    }
}

fn pretty(apps: &[App], id: &str) -> String {
    let bare = id.strip_suffix(".desktop").unwrap_or(id);
    // No name must not match the applications that declare no window class.
    if bare.is_empty() {
        return String::new();
    }
    let known = apps.iter().find(|app| {
        app.id
            .strip_suffix(".desktop")
            .unwrap_or(&app.id)
            .eq_ignore_ascii_case(bare)
            || app.wm_class.eq_ignore_ascii_case(bare)
    });
    if let Some(app) = known {
        return i18n::tr(&app.name).to_string();
    }
    // `org.example.Thing` is at least a Thing.
    let reverse_domain = bare.matches('.').count() >= 2 && !bare.contains([' ', '/']);
    match bare.rsplit('.').next() {
        Some(last) if reverse_domain && !last.is_empty() => {
            let mut letters = last.chars();
            let first = letters.next().map(|c| c.to_uppercase().to_string());
            first.unwrap_or_default() + letters.as_str()
        }
        _ => id.to_string(),
    }
}

pub fn list() -> Arc<Vec<App>> {
    let cached = LIST.lock().ok().and_then(|list| list.clone());
    cached.unwrap_or_else(reload)
}

pub fn reload() -> Arc<Vec<App>> {
    keep(load())
}

pub fn refresh() {
    thread::spawn(|| {
        let apps = keep(load());
        REFRESHED.store(true, Ordering::Release);
        wake();
        // The copies follow what is installed.
        if let Err(error) = crate::services::launching::publish(&apps) {
            eprintln!("other programs open applications without your arguments: {error}");
        }
    });
}

pub fn refreshed() -> bool {
    REFRESHED.swap(false, Ordering::Acquire)
}

fn load() -> Vec<App> {
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for dir in data_dirs() {
        let Ok(entries) = fs::read_dir(dir.join("applications")) else {
            continue;
        };
        for entry in entries.flatten() {
            let id = entry.file_name().to_string_lossy().into_owned();
            if !id.ends_with(".desktop") || !seen.insert(id.clone()) {
                continue;
            }
            if unwanted(&id) && dir.starts_with("/usr") {
                continue;
            }
            if let Ok(text) = fs::read_to_string(entry.path())
                && let Some(mut app) = parse(id, &text)
            {
                if dir.starts_with("/usr")
                    && let Some(name) = friendly(&app.id)
                {
                    app.name = name.to_string();
                }
                apps.push(app);
            }
        }
    }
    apps.push(settings_app());
    apps.push(screenshot_app());
    apps.sort_by_key(|app| fold(i18n::tr(&app.name)));
    apps
}

/// Tools that come with a library Lume needs, of no use as applications.
pub fn unwanted(id: &str) -> bool {
    matches!(id, "qv4l2.desktop" | "qvidcap.desktop")
}

fn friendly(id: &str) -> Option<&'static str> {
    Some(match id.strip_suffix(".desktop")? {
        "org.kde.konsole" => "Terminal",
        "org.kde.dolphin" => "Files",
        "avahi-discover" => "Network Services",
        "bssh" => "Remote Shell Finder",
        "bvnc" => "Remote Desktop Finder",
        _ => return None,
    })
}

/// Applications with a shortcut: id, name, modifiers and key.
pub fn shortcuts<'a>(
    apps: &'a [App],
    read: &dyn Fn(&str) -> String,
) -> Vec<(&'a str, &'a str, u32, u32)> {
    let declared = apps
        .iter()
        .map(|app| (app.id.as_str(), app.shortcuts.as_slice()));
    crate::services::shortcuts::app_bindings(declared, read)
        .into_iter()
        .filter_map(|binding| {
            let app = apps.iter().find(|app| app.id == binding.app)?;
            Some((binding.app, app.name.as_str(), binding.mods, binding.sym))
        })
        .collect()
}

pub fn read(path: &Path) -> Option<App> {
    let mut text = fs::read_to_string(path).ok()?;
    if !text.lines().any(|line| line.starts_with("Type=")) {
        text = text.replacen("[Desktop Entry]", "[Desktop Entry]\nType=Application", 1);
    }
    parse(String::new(), &text)
}

/// How well `app` answers a folded `query`; lower is better.
pub fn rank(app: &App, query: &str) -> Option<u8> {
    let starts_word = |text: &str| {
        fold(text)
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| word.starts_with(query))
    };
    let shown = i18n::tr(&app.name);
    let name = fold(shown);
    if name.starts_with(query) {
        Some(0)
    } else if starts_word(shown) {
        Some(1)
    } else if name.contains(query) {
        Some(2)
    } else if app.tags.iter().any(|tag| starts_word(tag)) {
        Some(3)
    } else {
        let loose =
            fold(&app.id).contains(query) || app.tags.iter().any(|tag| fold(tag).contains(query));
        loose.then_some(4)
    }
}

/// Whether `key` is `field` in the current language, with or without a country.
fn localized(key: &str, field: &str) -> bool {
    key.strip_prefix(field)
        .and_then(|rest| rest.strip_prefix('[')?.strip_suffix(']'))
        .is_some_and(|locale| locale.split(['_', '@']).next() == Some(i18n::code()))
}

/// The actions of an entry that have both a command and a shortcut.
fn actions(text: &str) -> Vec<Action> {
    let mut found = Vec::new();
    for part in text.split("\n[Desktop Action ").skip(1) {
        let part = part.split("\n[").next().unwrap_or_default();
        let value = |wanted: &str| {
            part.lines().find_map(|line| {
                let (key, value) = line.split_once('=')?;
                (key.trim() == wanted).then(|| value.trim())
            })
        };
        let translated = part.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            localized(key.trim(), "Name").then(|| value.trim())
        });
        if let (Some(exec), Some(name)) = (value("Exec"), translated.or(value("Name"))) {
            let keys = value("X-KDE-Shortcuts").unwrap_or_default();
            found.push(Action {
                name: name.to_string(),
                exec: crate::services::launchers::command_line(exec),
                shortcuts: keys
                    .split(',')
                    .filter(|key| !key.is_empty())
                    .map(str::to_string)
                    .collect(),
            });
        }
    }
    found
}

fn parse(id: String, text: &str) -> Option<App> {
    let (mut name, mut exec) = (None, None);
    let mut categories = "";
    let (mut icon, mut wm_class) = (String::new(), String::new());
    let mut description = String::new();
    let (mut translated_name, mut translated_description) = (None, None);
    let mut tags = Vec::new();
    let mut shortcuts = Vec::new();
    let (mut terminal, mut application, mut inside) = (false, false, false);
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
        match (key.trim(), value.trim()) {
            ("Name", value) => name = Some(value.to_string()),
            ("Comment", value) => description = value.to_string(),
            (key, value) if localized(key, "Name") => translated_name = Some(value.to_string()),
            (key, value) if localized(key, "Comment") => {
                translated_description = Some(value.to_string())
            }
            ("GenericName" | "Keywords", value) => {
                tags.extend(
                    value
                        .split(';')
                        .filter(|tag| !tag.is_empty())
                        .map(str::to_string),
                );
            }
            ("X-KDE-Shortcuts", value) => {
                shortcuts = value.split(',').map(str::to_string).collect()
            }
            ("Exec", value) => exec = Some(value.to_string()),
            ("Icon", value) => icon = value.to_string(),
            ("StartupWMClass", value) => wm_class = value.to_string(),
            ("Categories", value) => categories = value,
            ("Terminal", value) => terminal = value == "true",
            ("Type", value) => application = value == "Application",
            ("NoDisplay" | "Hidden", "true") | ("OnlyShowIn", _) => return None,
            _ => {}
        }
    }
    let exec = crate::services::launchers::command_line(&exec?);
    let name = translated_name.or(name);
    let description = translated_description.unwrap_or(description);
    application.then_some(App {
        id,
        name: name?,
        description,
        tags,
        exec,
        terminal,
        icon,
        wm_class,
        shortcuts,
        actions: actions(text),
        category: category(categories),
    })
}

fn category(list: &str) -> usize {
    CATEGORIES
        .iter()
        .position(|(_, keys)| list.split(';').any(|item| keys.contains(&item)))
        .unwrap_or(CATEGORIES.len() - 1)
}

pub fn fold(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            other => other,
        })
        .collect()
}

fn favorites_path() -> PathBuf {
    settings::directory().join("favorites")
}

fn seen_path() -> PathBuf {
    settings::directory().join("seen-apps")
}

/// Applications that are no longer new. `None` before the first list is kept.
pub fn load_seen() -> Option<HashSet<String>> {
    let text = fs::read_to_string(seen_path()).ok()?;
    Some(text.lines().map(str::to_string).collect())
}

pub fn save_seen(seen: &HashSet<String>) -> std::io::Result<()> {
    fs::create_dir_all(settings::directory())?;
    let mut lines: Vec<&str> = seen.iter().map(String::as_str).collect();
    lines.sort_unstable();
    fs::write(seen_path(), lines.join("\n"))
}

pub fn load_favorites() -> HashSet<String> {
    fs::read_to_string(favorites_path())
        .map(|text| text.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

pub fn save_favorites(favorites: &HashSet<String>) -> std::io::Result<()> {
    let path = favorites_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut lines: Vec<&str> = favorites.iter().map(String::as_str).collect();
    lines.sort_unstable();
    fs::write(path, lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flatpak_folders_are_searched_even_when_not_listed() {
        let user = "/home/ana/.local/share/flatpak/exports/share";
        let system = "/var/lib/flatpak/exports/share";
        let dirs = |listed| with_flatpak(Path::new("/home/ana/.local/share"), listed);
        let paths = |list: &[&str]| list.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(dirs("/usr/share"), paths(&[user, system, "/usr/share"]));
        assert_eq!(
            dirs("/usr/share:/var/lib/flatpak/exports/share/"),
            paths(&[user, "/usr/share", system])
        );
    }

    #[test]
    fn actions_with_shortcuts_are_kept() {
        let entry = "[Desktop Entry]\nType=Application\nName=A\nExec=a\nActions=one;two;\n\
                     X-KDE-Shortcuts=Meta+A\n\n[Desktop Action one]\nName=One\nExec=a --one %u\n\
                     X-KDE-Shortcuts=Meta+Shift+A,Meta+B\n[Desktop Action two]\nExec=a --two\n";
        let app = parse("a.desktop".into(), entry).unwrap();
        assert_eq!(app.exec, "a");
        assert_eq!(app.shortcuts, ["Meta+A"]);
        let expected = Action {
            name: "One".into(),
            exec: "a --one".into(),
            shortcuts: vec!["Meta+Shift+A".into(), "Meta+B".into()],
        };
        assert_eq!(app.actions, [expected]);
    }

    #[test]
    fn raw_ids_are_shown_by_name() {
        let apps = [settings_app()];
        assert_eq!(pretty(&apps, "lume-settings"), "Settings");
        assert_eq!(pretty(&apps, "org.kde.batata"), "Batata");
        assert_eq!(pretty(&apps, "vesktop"), "vesktop");
        assert_eq!(pretty(&apps, "My App 1.2.3"), "My App 1.2.3");
        assert_eq!(pretty(&[screenshot_app()], ""), "");
    }
}
