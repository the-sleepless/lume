use super::*;

pub(super) fn notification_rows(prefs: &Prefs) -> Vec<Row> {
    use settings::*;
    let mut list = vec![heading("Alerts")];
    if prefs.cache.unavailable {
        list.push(note(
            "Another program already receives notifications in this session (normal when windowed in KDE).",
        ));
    }
    list.extend([
        switch(
            prefs,
            "Do not disturb",
            "Keeps notifications without showing them",
            &DISTURB,
        ),
        segments(
            "Turn it off after",
            "Counts from when it is turned on",
            &DISTURB_FOR,
        ),
        segments("Turn it on in", "", &DISTURB_IN),
        switch(
            prefs,
            "Turn on and off at set times",
            "Every day",
            &DISTURB_SCHEDULE,
        ),
    ]);
    if prefs.value(&DISTURB_SCHEDULE) == 1 {
        let time = |setting| {
            let quarter = prefs.value(setting);
            format!("{:02}:{:02}", quarter / 4, quarter % 4 * 15)
        };
        list.extend([
            slider("From", "", &DISTURB_FROM, time(&DISTURB_FROM)),
            slider("Until", "", &DISTURB_TO, time(&DISTURB_TO)),
        ]);
    }
    list.extend([action(
        "Notification history",
        i18n::fill("{} stored", &[&prefs.cache.notifications.to_string()]),
        "Clear",
        Act::ClearNotifications,
    )]);
    list
}

pub(super) fn development_rows(prefs: &Prefs) -> Vec<Row> {
    use settings::*;
    let mut list = vec![heading("Developer")];
    if !development::supported() {
        list.push(note("This page needs Lume installed as a package."));
        return list;
    }
    list.push(note(
        "Lets an assistant, such as Claude, see and use this computer.",
    ));
    list.push(note(
        "It can make mistakes or be tricked by what it reads. Turn it on only if you need it.",
    ));
    list.push(switch(
        prefs,
        "Developer",
        "Each change here asks for the administrator password",
        &DEVELOPMENT,
    ));
    // Nothing below means anything before the password.
    if prefs.value(&DEVELOPMENT) == 0 || DEVELOPMENT.get() == 0 {
        return list;
    }
    list.push(heading("MCP server"));
    list.push(switch(
        prefs,
        "Server",
        "Assistants connect through lume-mcp, never from the network",
        &DEV_SERVER,
    ));
    list.push(segments(
        "Turns itself off",
        "The shortcut in Shortcuts cuts it at any time",
        &DEV_TIME,
    ));
    if DEV_SERVER.get() == 1 {
        let count = prefs.assistants.0.to_string();
        list.push(action("Connected now", count, "Show", Act::ShowAssistants));
    }
    list.push(heading("Permissions"));
    list.push(note(
        "Ask comes once for each connection, and for each command.",
    ));
    for (index, (_, _, setting, title, detail)) in PERMISSIONS.iter().enumerate() {
        if !dangerous(index) {
            list.push(segments(title, detail, setting));
        }
    }
    list.push(heading("Dangerous"));
    list.push(note(
        "Code injection can ban game accounts, steal logins and lose work.",
    ));
    for (index, (_, _, setting, title, detail)) in PERMISSIONS.iter().enumerate() {
        if dangerous(index) {
            list.push(segments(title, detail, setting));
        }
        if index == INJECTION && prefs.value(setting) > 0 {
            list.push(segments(
                "Injection turns itself off",
                "",
                &DEV_INJECTION_TIME,
            ));
        }
    }
    if prefs.value(&DEV_INJECTION) > 0 {
        list.push(heading("Offline games"));
        list.push(note(
            "Code goes into a game only if it is listed here. A game that goes online can ban your account.",
        ));
        for app in development::games() {
            let act = Act::ForgetGame(app.clone());
            let remove = Control::Buttons(vec![("Remove".into(), act)]);
            list.push(app_row(&app, apps::name(&app), app.clone(), remove));
        }
        list.push(row(
            "Add game",
            "",
            Control::Select("Choose".into(), Menu::OfflineGame),
        ));
    }
    let programs = development::programs();
    if prefs.value(&DEV_ADMINISTRATOR) == 2 {
        list.push(segments(
            "Administrator goes back to Ask",
            "",
            &DEV_ADMINISTRATOR_TIME,
        ));
        if !programs.is_empty() {
            list.push(note(
                "A harmful program could pass for one that always connects, and control the whole system.",
            ));
        }
    }
    if !programs.is_empty() {
        list.push(heading("Always connect"));
        for program in programs {
            let name = program.rsplit('/').next().unwrap_or(&program).to_string();
            list.push(action(
                name,
                &program,
                "Forget",
                Act::ForgetAssistant(program.clone()),
            ));
        }
    }
    list.push(heading("Picture filters"));
    list.push(note(
        "Made with Filter, in the screenshot tool: what the pictures of assistants ignore or wait for.",
    ));
    for filter in filters::load() {
        let what = match (&filter.rule, filter.watch) {
            (Rule::Area(_), _) => i18n::tr("Ignore area").to_string(),
            (Rule::Picture(_), false) => i18n::tr("Ignore picture").to_string(),
            (Rule::Picture(_), true) => i18n::tr("Wait for picture").to_string(),
        };
        let remove = Control::Buttons(vec![("Remove".into(), Act::ForgetFilter(filter.id))]);
        list.push(app_row(&filter.app, apps::name(&filter.app), what, remove));
    }
    list.push(heading("What was done"));
    if prefs.assistants.1.is_empty() {
        list.push(note("Nothing in this session"));
    }
    for entry in &prefs.assistants.1 {
        let action = i18n::tr(&entry.action);
        let line = format!("{} · {action}", entry.program);
        list.push(note(format!("{line} · {}", i18n::tr(entry.result))));
    }
    list.push(action(
        "Whole log",
        "Every request and its answer",
        "Open",
        Act::AssistantLog,
    ));
    list
}

pub(super) fn update_rows(prefs: &Prefs) -> Vec<Row> {
    use updates::State;
    let zzzyra = updates::zzzyra();
    let mut list = vec![heading(if zzzyra { "Zzzyra and Lume" } else { "Lume" })];
    if updates::supported() {
        let state = &prefs.update.0;
        let check = || vec![("Check".into(), Act::CheckUpdates)];
        let (detail, control) = match state {
            State::Unknown => ("", Control::Buttons(check())),
            State::Checking => ("", Control::Value("Checking…".into())),
            State::Current => ("Everything is up to date", Control::Buttons(check())),
            State::Available(_) => (
                "There is a new version",
                Control::Buttons(vec![
                    ("What is new".into(), Act::UpdateNews),
                    ("Update".into(), Act::InstallUpdates),
                ]),
            ),
            State::Installing(None) => ("Waiting for the password", Control::Progress(None)),
            State::Installing(percent) => (
                "Updating… Do not turn the computer off",
                Control::Progress(*percent),
            ),
            State::Installed { .. } => (
                "Updated. Sign out to start the new version.",
                Control::Buttons(check()),
            ),
            State::Waiting => (
                "Update programs and kernel first",
                Control::Buttons(vec![("Try again".into(), Act::InstallUpdates)]),
            ),
            State::Failed(error) => (*error, Control::Buttons(check())),
        };
        let title = if zzzyra {
            "System version"
        } else {
            "Lume version"
        };
        list.push(row(title, detail, control));
        if let State::Available(packages) = state {
            for package in packages {
                let versions = format!("{} → {}", package.current, package.new);
                list.push(row(package.name.clone(), "", Control::Value(versions)));
            }
        }
        list.push(segments(
            "New versions",
            "The last two look once a day",
            &settings::UPDATES,
        ));
        if prefs.value(&settings::UPDATES) == updates::AUTOMATIC {
            list.push(note(
                "Waits when programs have to be updated first, and tells you.",
            ));
        }
    } else if updates::old() {
        list.push(action(
            "Zzzyra system",
            "Opens zzzyra-update in the terminal",
            "Check",
            Act::Update(true),
        ));
    } else {
        list.push(note(
            "This copy of Lume was not installed from a package, so it cannot update itself.",
        ));
    }
    list.push(heading("Programs"));
    // Only Zzzyra brings the service that updates the programs.
    if !zzzyra || !updates::supported() {
        list.push(action(
            "Programs and kernel",
            "Opens pacman -Syu in the terminal",
            "Refresh",
            Act::Update(false),
        ));
        return list;
    }
    let update = || Control::Buttons(vec![("Update".into(), Act::InstallPrograms)]);
    let (detail, control) = match &prefs.update.1 {
        State::Installing(None) => ("Waiting for the password", Control::Progress(None)),
        State::Installing(percent) => (
            "Updating… Do not turn the computer off",
            Control::Progress(*percent),
        ),
        State::Current => ("Everything is up to date", update()),
        State::Installed { restart: true } => {
            ("Updated. Restart the computer to finish.", update())
        }
        State::Installed { .. } => ("Updated", update()),
        // Someone has to read what pacman says and answer it.
        State::Failed(error) => (
            *error,
            Control::Buttons(vec![("Open in terminal".into(), Act::Update(false))]),
        ),
        _ => ("Everything that comes from Arch", update()),
    };
    list.push(row("Programs and kernel", detail, control));
    list
}

pub(super) fn language_rows(prefs: &Prefs) -> Vec<Row> {
    use settings::*;
    let mut list = vec![
        heading("Language and formats"),
        select(
            prefs,
            "Application language",
            "Applies to apps opened from now on",
            LANGUAGE,
            Menu::Language,
        ),
        select(
            prefs,
            "Region",
            "Country formats for dates, numbers and currency",
            REGION,
            Menu::Region,
        ),
        note("Only languages already generated on the system appear (locale-gen)."),
        heading("Date and time"),
        select(
            prefs,
            "Time zone",
            "Applies to Lume and its applications",
            TIMEZONE,
            Menu::Timezone,
        ),
        segments("Clock", "Automatic follows the region", &CLOCK),
        segments("Date in the bar", "Automatic follows the region", &DATE),
    ];
    if prefs.value(&DATE) == DATE.options.len() - 1 {
        list.push(row(
            "Custom date format",
            "strftime codes, e.g. %d %B %Y",
            Control::Field(prefs.custom.clone(), "%d/%m/%Y", Field::CustomDate, None),
        ));
    }
    list
}

pub(super) fn about_rows(prefs: &Prefs) -> Vec<Row> {
    let mut list = vec![heading("This computer")];
    for (title, value) in &prefs.cache.facts {
        list.push(row(*title, "", Control::Value(value.clone())));
    }
    list.push(heading("USB devices"));
    list.extend(prefs.cache.devices.iter().map(|name| note(name.clone())));
    list.push(heading("Legal"));
    list.push(row(
        "License, terms and privacy",
        "Free software under GPL-3.0-or-later, without warranty",
        Control::Buttons(vec![
            ("License".into(), Act::Legal("LICENSE")),
            ("Terms".into(), Act::Legal("TERMS.md")),
            ("Privacy".into(), Act::Legal("PRIVACY.md")),
        ]),
    ));
    list
}
