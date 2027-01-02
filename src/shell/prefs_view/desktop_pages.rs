use super::*;
use crate::services::{apps, launching};

pub(super) fn icon_pack_rows(prefs: &Prefs, list: &mut Vec<Row>) {
    let chosen = prefs.read(settings::ICON_THEME);
    list.push(heading("Icon packs"));
    for (index, pack) in system::ICON_PACKS.iter().enumerate() {
        let current = chosen == pack.theme || (chosen.is_empty() && pack.theme == "Papirus");
        list.push(match (pack.installed(), current) {
            (true, true) => row(pack.name, pack.detail, Control::Value("In use".to_string())),
            (true, false) => action(pack.name, pack.detail, "Use", Act::IconPack(index)),
            (false, _) => action(pack.name, pack.detail, "Install", Act::IconPack(index)),
        });
    }
    list.push(note(
        "Install opens pacman in the terminal. If it fails, update the system first.",
    ));
}

pub(super) fn theme_rows(list: &mut Vec<Row>) {
    list.push(heading("Themes"));
    list.push(row("", "", Control::Themes));
    list.push(action(
        "Current look",
        "Colors, wallpaper, effects and icon themes",
        "Save as theme",
        Act::SaveTheme,
    ));
}

pub(super) fn desktop_rows(prefs: &Prefs) -> Vec<Row> {
    use settings::*;
    vec![
        heading("Wallpaper"),
        row(
            "Drawn by Lume",
            WALLPAPER.options[prefs.value(&WALLPAPER)],
            Control::Wallpapers(&WALLPAPER),
        ),
        picture("Picture", "Replaces the drawn wallpaper", PICTURE, prefs),
        heading("Icons"),
        switch(
            prefs,
            "Desktop icons",
            "Files and shortcuts from the Desktop folder",
            &DESKTOP_ICONS,
        ),
        segments("Icon size", "", &ICON_SIZE),
        heading("Application menu"),
        action(
            "Application menu",
            "Size, view, position and sections",
            "Configure",
            Act::MenuOptions,
        ),
        heading("Panels"),
        note("Right-click a panel to edit panels."),
        action(
            "Panels and docks",
            "Add, move, resize and choose items",
            "Edit panels",
            Act::EditPanels,
        ),
        heading("System tray"),
        switch(prefs, "Network", "", &TRAY_NETWORK),
        switch(prefs, "Battery", "", &TRAY_BATTERY),
        switch(prefs, "Clipboard history", "", &TRAY_CLIPBOARD),
        switch(prefs, "Notifications", "", &TRAY_NOTIFICATIONS),
        switch(prefs, "Volume", "", &TRAY_VOLUME),
        switch(prefs, "Power", "", &TRAY_POWER),
        switch(prefs, "Microphone in use", "", &TRAY_MICROPHONE),
        note("Running apps always show."),
    ]
}

pub(super) fn accessibility_rows() -> Vec<Row> {
    use settings::*;
    vec![
        heading("Vision"),
        segments(
            "Contrast",
            "High makes panels solid and text strong",
            &CONTRAST,
        ),
        link("Interface scale", page::SCREEN),
        link("Application font size", page::APPEARANCE),
        link("Cursor size", page::MOUSE),
        heading("Motion"),
        link("Animations", page::EFFECTS),
        heading("Keyboard"),
        note("In settings: Tab and Shift+Tab move focus, Enter or Space activate."),
        note("Left and right arrows adjust sliders."),
    ]
}

pub(super) fn screenshot_rows(prefs: &Prefs) -> Vec<Row> {
    use settings::*;
    let save = prefs.value(&SHOT_SAVE) == 1;
    vec![
        heading("After capturing"),
        switch(
            prefs,
            "Save automatically",
            "In the pictures folder",
            &SHOT_SAVE,
        ),
        // With nothing saved, the clipboard is the only copy.
        if save {
            switch(prefs, "Copy to clipboard", "", &SHOT_COPY)
        } else {
            row(
                "Copy to clipboard",
                "Always on while not saving",
                Control::Value("On".into()),
            )
        },
        heading("Before capturing"),
        segments("Delay", "Time to open a menu first", &SHOT_DELAY),
        heading("Clipboard"),
        switch(
            prefs,
            "Clipboard history",
            "Text only, erased on exit",
            &HISTORY,
        ),
        action(
            "Stored items",
            i18n::fill("{} texts", &[&prefs.cache.history.to_string()]),
            "Clear",
            Act::ClearHistory,
        ),
    ]
}

pub(super) fn effects_rows(prefs: &Prefs) -> Vec<Row> {
    use settings::*;
    let mut list = vec![
        heading("Shadows"),
        switch(
            prefs,
            "Shadows",
            "Around windows, menus and popups",
            &SHADOWS,
        ),
        heading("Animations"),
        switch(
            prefs,
            "Animations",
            "Turning off avoids movement on screen",
            &MOTION,
        ),
    ];
    if prefs.value(&MOTION) == 1 {
        list.push(slider(
            "Animation speed",
            "",
            &MOTION_SPEED,
            percent(prefs, &MOTION_SPEED),
        ));
        list.push(segments(
            "Window animation",
            "How windows appear and close",
            &ANIMATION,
        ));
    }
    list.extend([
        heading("Effects"),
        gate(
            slider(
                "Blur",
                "Strength behind panels and menus",
                &BLUR,
                percent(prefs, &BLUR),
            ),
            !crate::core::render::software(),
            "Off: this computer draws without graphics acceleration",
        ),
        slider(
            "Panel opacity",
            "Lower shows more of the wallpaper",
            &GLASS,
            percent(prefs, &GLASS),
        ),
    ]);
    list
}

pub(super) fn appearance_rows(prefs: &Prefs) -> Vec<Row> {
    use settings::*;
    let mut list = vec![
        heading("Colors"),
        segments("Style", "Beacon is the Lume default", &STYLE),
        segments("Mode", "Automatic uses light from 7:00 to 19:00", &THEME),
        row(
            "Accent color",
            "Selections and active buttons",
            Control::Accents(&ACCENT, &HUE),
        ),
    ];
    if prefs.value(&ACCENT) == 5 {
        list.push(slider(
            "Custom color hue",
            "",
            &HUE,
            format!("{}°", prefs.value(&HUE)),
        ));
    }
    list.extend([
        heading("Themes and fonts"),
        select(
            prefs,
            "Icons",
            "Used in the bar, dock and menu",
            ICON_THEME,
            Menu::Icons,
        ),
        select(
            prefs,
            "GTK application theme",
            "KDE apps follow the KDE theme",
            GTK_THEME,
            Menu::Gtk,
        ),
        slider(
            "Application font size",
            "Applies to apps opened from now on",
            &TEXT_SCALE,
            percent(prefs, &TEXT_SCALE),
        ),
    ]);
    icon_pack_rows(prefs, &mut list);
    theme_rows(&mut list);
    list
}

pub(super) fn shortcuts_rows(prefs: &Prefs) -> Vec<Row> {
    let mut list = vec![note(
        "Click a combination and press the new keys. Esc cancels.",
    )];
    for (group, commands) in shortcuts::GROUPS {
        list.push(heading(group));
        for index in commands
            .iter()
            .filter_map(|&command| shortcuts::index_of(command))
        {
            let recording = prefs.recording == Some(index);
            let keys = shortcuts::keys(index, &|key| prefs.read(key)).join(" + ");
            list.push(row(
                shortcuts::LIST[index].1,
                "",
                Control::Shortcut(index, recording),
            ));
            if let Some(item) = list.last_mut() {
                item.detail = keys;
            }
        }
    }
    list.push(heading("Application shortcuts"));
    let apps = apps::list();
    let mut bound: Vec<(&str, &str, Vec<String>)> = apps::shortcuts(&apps, &|key| prefs.read(key))
        .into_iter()
        .map(|(id, name, mods, sym)| (id, name, shortcuts::names(mods, sym)))
        .collect();
    if let Some(app) = apps
        .iter()
        .find(|app| prefs.recording_app.as_ref() == Some(&app.id))
        && !bound.iter().any(|entry| entry.0 == app.id)
    {
        bound.push((&app.id, &app.name, Vec::new()));
    }
    bound.sort_by_key(|entry| apps::fold(entry.1));
    for (id, name, keys) in bound {
        let recording = prefs.recording_app.as_deref() == Some(id);
        let detail = keys.join(" + ");
        let mut item = app_row(
            id,
            name,
            "",
            Control::AppShortcut(id.to_string(), keys, recording),
        );
        item.detail = detail;
        list.push(item);
    }
    list.push(row(
        "Add a shortcut for an application",
        "",
        Control::Buttons(vec![("Add".into(), Act::Open(Menu::Shortcut))]),
    ));
    let actions = global_shortcuts::actions();
    if !actions.is_empty() {
        list.push(heading("Shortcuts of running applications"));
    }
    for wanted in actions {
        let key = wanted.key();
        let recording = prefs.recording_global.as_ref() == Some(&key);
        let detail = shortcuts::decode(&prefs.read(&key))
            .map(|(mods, sym)| shortcuts::names(mods, sym).join(" + "))
            .unwrap_or_default();
        let suggested = wanted
            .suggested
            .filter(|_| detail.is_empty() && !recording)
            .map(|keys| {
                let names = shortcuts::names(keys.0, keys.1);
                let names: Vec<&str> = names.iter().map(|name| i18n::tr(name)).collect();
                (names.join(" + "), keys)
            });
        let mut item = app_row(
            &wanted.app,
            format!("{}: {}", apps::name(&wanted.app), wanted.description),
            "",
            Control::GlobalShortcut(key.clone(), recording),
        );
        item.detail = detail;
        list.push(item);
        if let Some((names, keys)) = suggested {
            list.push(action(
                i18n::fill("Suggested: {}", &[&names]),
                "",
                "Accept",
                Act::AcceptGlobal(key, keys),
            ));
        }
    }
    list.push(heading("Defaults"));
    list.push(row(
        "Restore all original shortcuts",
        "",
        Control::Buttons(vec![("Restore".into(), Act::ResetShortcuts)]),
    ));
    list
}

pub(super) fn windows_rows(prefs: &Prefs) -> Vec<Row> {
    use settings::*;
    let mut list = vec![
        heading("Windows"),
        segments("Focus", "Which window receives the keyboard", &FOCUS),
        segments("Title bar double-click", "", &TITLE_DOUBLE),
        heading("Desktops and tiling"),
        slider(
            "Virtual desktops",
            "Off keeps a single desktop",
            &DESKTOPS,
            match prefs.value(&DESKTOPS) {
                1 => "Off".to_string(),
                count => count.to_string(),
            },
        ),
        switch(
            prefs,
            "Overview",
            "Super+W shows desktops and windows",
            &OVERVIEW,
        ),
        switch(
            prefs,
            "Tiling",
            "Lets windows share the screen",
            &TILING_FEATURE,
        ),
    ];
    if prefs.value(&TILING_FEATURE) == 1 {
        list.push(switch(
            prefs,
            "Automatic tiling",
            "Super+T turns it on and off",
            &TILING,
        ));
    }
    list.push(heading("Rules by application"));
    let apps = rules::apps();
    if apps.is_empty() {
        list.push(note("Right-click a window's title bar to add one."));
    }
    for (index, app) in apps.iter().enumerate() {
        let detail = rules::get(app).describe();
        list.push(app_row(
            app,
            apps::name(app),
            detail,
            Control::Buttons(vec![("Remove".into(), Act::ForgetRule(index))]),
        ));
    }
    list
}

pub(super) fn applications_rows(prefs: &Prefs) -> Vec<Row> {
    use settings::*;
    let mut list = vec![
        heading("Default applications"),
        segments(
            "Default terminal",
            "Used by the terminal launcher and the shortcut",
            &TERMINAL,
        ),
        heading("Open with Lume"),
        note("Nothing opens by itself: only what you turn on here."),
        row(
            "Add application",
            "",
            Control::Select("Choose".into(), Menu::Program),
        ),
        row(
            "Add command or script",
            "",
            Control::Field(
                prefs.script.clone(),
                "e.g. ~/scripts/startup.sh",
                Field::Script,
                Some(("Add", Act::AddScript)),
            ),
        ),
    ];
    // What is already on stays in sight, whoever installed it.
    let (hidden, shown): (Vec<_>, Vec<_>) = prefs
        .cache
        .entries
        .iter()
        .partition(|entry| entry.system && !entry.enabled);
    list.extend(shown.into_iter().map(startup_row));
    list.push(heading("Advanced"));
    list.push(row(
        "Show system items",
        "Optional services installed with the system",
        Control::Switch(prefs.advanced, Act::Advanced),
    ));
    if !prefs.advanced {
        return list;
    }
    list.extend(hidden.into_iter().map(startup_row));
    list.push(heading("Running user services"));
    if let Some(error) = &prefs.cache.services_error {
        list.push(note(i18n::fill(
            "Could not list services: {}",
            &[&error.to_string()],
        )));
    }
    for service in &prefs.cache.services {
        let control = if service.essential {
            Control::Value("Essential".into())
        } else {
            Control::Buttons(vec![("Stop".into(), Act::Stop(service.unit.clone()))])
        };
        list.push(row(
            service.description.clone(),
            service.unit.clone(),
            control,
        ));
    }
    list
}

pub(super) fn launching_rows(prefs: &Prefs) -> Vec<Row> {
    let apps = apps::list();
    let field = |title: &str, input: &Input, hint, field, act| {
        row(
            title,
            "",
            Control::Field(input.clone(), hint, field, Some(("Save", act))),
        )
    };
    let shown = |app: &apps::App, detail: String, control| Row {
        icon: Some(app.icon.clone()),
        ..row(i18n::tr(&app.name), detail, control)
    };
    let mut list = vec![
        note("Added to apps opened from now on, wherever they are opened from."),
        heading("Every application"),
        field(
            "Arguments",
            &prefs.arguments,
            "e.g. --disable-gpu",
            Field::Arguments,
            Act::SaveArguments,
        ),
        heading("One application"),
    ];
    for app in apps.iter() {
        let arguments = settings::text(&launching::key(&app.id));
        match &prefs.launching {
            Some((id, input)) if *id == app.id => {
                let mut editing = field(
                    "",
                    input,
                    "e.g. --incognito",
                    Field::AppArguments,
                    Act::SaveAppArguments,
                );
                editing.title = i18n::tr(&app.name).to_string();
                editing.icon = Some(app.icon.clone());
                list.push(editing);
            }
            _ if !arguments.is_empty() => {
                let buttons = vec![
                    ("Edit".into(), Act::EditArguments(app.id.clone())),
                    ("Remove".into(), Act::RemoveArguments(app.id.clone())),
                ];
                list.push(shown(app, arguments, Control::Buttons(buttons)));
            }
            _ => {}
        }
    }
    list.push(row(
        "Add application",
        "",
        Control::Select("Choose".into(), Menu::Arguments),
    ));

    list.push(heading("Assistants"));
    list.push(segments(
        "Let assistants read apps",
        "Electron and Chromium apps, at a small cost",
        &settings::ACCESSIBLE,
    ));
    let mode = prefs.value(&settings::ACCESSIBLE);
    if mode == 0 {
        return list;
    }
    let chosen = prefs.read(launching::ASSISTED);
    let chosen: Vec<&str> = chosen.split(';').collect();
    for app in apps.iter().filter(|app| launching::chromium(&app.exec)) {
        let control = if mode == launching::EVERY_APP {
            Control::Value("Included".into())
        } else {
            let on = chosen.contains(&app.id.as_str());
            Control::Switch(on, Act::Assisted(app.id.clone(), !on))
        };
        list.push(shown(app, String::new(), control));
    }
    list
}
