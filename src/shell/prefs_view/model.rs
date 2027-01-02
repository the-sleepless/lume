use super::*;

pub(super) type Area = (i32, i32, i32, i32);

/// The size of a row of choices, then each one's place in it and its width.
pub(super) type Choices = ((i32, i32), Vec<(i32, i32, i32)>);

pub(super) enum Control {
    Heading,
    Note,
    Switch(bool, Act),
    Segments(&'static Setting),
    Select(String, Menu),
    Slider(&'static Setting, String),
    Buttons(Vec<(String, Act)>),
    Toggle(bool, Act, Option<Act>),
    Value(String),
    /// How far something is, from 0 to 100, if that is known.
    Progress(Option<u32>),
    Field(Input, &'static str, Field, Option<(&'static str, Act)>),
    Accents(&'static Setting, &'static Setting),
    Wallpapers(&'static Setting),
    Picture(&'static str, String),
    Blocked,
    /// Whether the library loads, and what removes it.
    Library(bool, Act),
    /// The two tabs of "Auto inject"; true shows the second.
    Tabs(bool),
    /// A library of the system, which nothing changes: whether it loads.
    Shipped(bool),
    Themes,
    Keyboard(Vec<Vec<String>>),
    Level(Target, Level),
    Shortcut(usize, bool),
    /// Application, its keys and whether it is being recorded.
    AppShortcut(String, Vec<String>, bool),
    /// The settings key of a running application's action, and whether it is
    /// being recorded.
    GlobalShortcut(String, bool),
}

pub(super) struct Row {
    pub(super) title: String,
    pub(super) detail: String,
    pub(super) control: Control,
    pub(super) icon: Option<String>,
}

pub(super) fn row(title: impl Into<String>, detail: impl Into<String>, control: Control) -> Row {
    Row {
        title: title.into(),
        detail: detail.into(),
        control,
        icon: None,
    }
}

pub(super) fn startup_row(entry: &crate::services::autostart::Entry) -> Row {
    let remove = entry.added.then(|| Act::RemoveStart(entry.id.clone()));
    let act = Act::Start(entry.id.clone(), !entry.enabled);
    let icon = match entry.icon.as_str() {
        "" if !entry.added => "application-x-executable".into(),
        icon => icon.to_string(),
    };
    Row {
        icon: Some(icon),
        ..row(
            entry.name.clone(),
            entry.command.clone(),
            Control::Toggle(entry.enabled, act, remove),
        )
    }
}

/// A row about an application, with its icon. `known` is its desktop file, its
/// window class or the name frame generation keeps it by.
pub(super) fn app_row(
    known: &str,
    title: impl Into<String>,
    detail: impl Into<String>,
    control: Control,
) -> Row {
    let bare = known.strip_suffix(".desktop").unwrap_or(known);
    let icon = crate::services::apps::list()
        .iter()
        .find(|app| {
            let id = app.id.strip_suffix(".desktop").unwrap_or(&app.id);
            id.eq_ignore_ascii_case(bare)
                || app.wm_class.eq_ignore_ascii_case(bare)
                || crate::core::framegen::key_of(app) == known
        })
        .map_or_else(
            || "application-x-executable".to_string(),
            |app| app.icon.clone(),
        );
    Row {
        icon: Some(icon),
        ..row(title, detail, control)
    }
}

pub(super) fn heading(title: &str) -> Row {
    row(title, "", Control::Heading)
}

pub(super) fn note(title: impl Into<String>) -> Row {
    row(title, "", Control::Note)
}

pub(super) fn segments(title: &str, detail: &str, setting: &'static Setting) -> Row {
    row(title, detail, Control::Segments(setting))
}

pub(super) fn slider(title: &str, detail: &str, setting: &'static Setting, value: String) -> Row {
    row(title, detail, Control::Slider(setting, value))
}

pub(super) fn gate(item: Row, supported: bool, reason: &str) -> Row {
    if supported {
        item
    } else {
        row(item.title, reason, Control::Blocked)
    }
}

pub(super) fn picture(title: &str, detail: &str, key: &'static str, prefs: &Prefs) -> Row {
    let name = prefs.read(key);
    let name = name.rsplit('/').next().unwrap_or_default().to_string();
    row(title, detail, Control::Picture(key, name))
}

pub(super) fn switch(prefs: &Prefs, title: &str, detail: &str, setting: &'static Setting) -> Row {
    let on = prefs.value(setting) == 1;
    let act = Act::Set(index_of(setting), usize::from(!on));
    row(title, detail, Control::Switch(on, act))
}

pub(super) fn select(prefs: &Prefs, title: &str, detail: &str, key: &str, menu: Menu) -> Row {
    let value = prefs.read(key);
    let value = if value.is_empty() {
        "System default".to_string()
    } else {
        value
    };
    row(title, detail, Control::Select(value, menu))
}

/// A row for a setting that lives in another page.
pub(super) fn link(title: &str, page: usize) -> Row {
    action(title, i18n::tr(PAGES[page].0), "Open", Act::Page(page))
}

pub(super) fn percent(prefs: &Prefs, setting: &'static Setting) -> String {
    format!("{}%", prefs.value(setting))
}

pub(super) fn action(
    title: impl Into<String>,
    detail: impl Into<String>,
    label: &str,
    act: Act,
) -> Row {
    row(title, detail, Control::Buttons(vec![(label.into(), act)]))
}

/// The choices to show: of the terminals, only the installed ones.
pub(super) fn offered(setting: &Setting) -> Vec<(usize, &'static str)> {
    let terminal = std::ptr::eq(setting, &settings::TERMINAL);
    setting
        .options
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, name)| !terminal || installed(&name.to_lowercase()))
        .collect()
}
