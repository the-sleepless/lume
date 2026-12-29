use crate::core::framegen;
use crate::i18n;
use crate::services::development::{self, INJECTION, PERMISSIONS};
use crate::services::filters::{self, Rule};
use crate::services::updates;
use crate::shell::development::dangerous;
use crate::shell::theme::Font;

use crate::{
    services::apps,
    services::audio::{Level, Target},
    services::global_shortcuts,
    services::rules,
    services::settings::{self, Setting},
    services::shortcuts,
    services::status::Status,
    services::system,
    services::themes,
    shell::flyout::POWER,
    shell::icons::Icons,
    shell::input::{Input, Style},
    shell::prefs::{Act, Field, Knob, Menu, PAGES, Prefs, index_of, installed, page, resettable},
    shell::theme::{self, Art, BODY, CAPTION, Canvas, TITLE, accent, dim, on_accent, soft, text},
    shell::wallpaper,
};

const SIDE: i32 = 248;
/// Where the page starts to scroll, under its title.
const TOP: i32 = 64;
const MARGIN: i32 = 28;
const ROW: i32 = 54;
/// A row whose control goes under its texts.
const TALL_ROW: i32 = 98;
/// Width of drop-downs and sliders, so that controls line up.
const CONTROL: i32 = 224;
const SWATCH: i32 = 36;
const PAGE_ROW: i32 = 27;
/// Height of the search field above the pages.
const SEARCH: i32 = 48;

const SECTIONS: [(&str, &[usize]); 5] = [
    (
        "Personalization",
        &[page::APPEARANCE, page::DESKTOP, page::EFFECTS],
    ),
    (
        "Windows and tools",
        &[
            page::WINDOWS,
            page::SHORTCUTS,
            page::SCREENSHOT,
            page::APPLICATIONS,
        ],
    ),
    (
        "Devices",
        &[
            page::SCREEN,
            page::FRAMEGEN,
            page::SOUND,
            page::KEYBOARD,
            page::MOUSE,
        ],
    ),
    ("Connections", &[page::NETWORK, page::BLUETOOTH]),
    (
        "System",
        &[
            page::NOTIFICATIONS,
            page::POWER,
            page::LANGUAGE,
            page::ACCESSIBILITY,
            page::UPDATES,
            page::DEVELOPMENT,
            page::ABOUT,
        ],
    ),
];
const HEADER: i32 = 29;
const PROGRESS: i32 = 240;

/// Height of a section heading and of a page row. A low window trades the
/// headings for thin separators, so that every page stays reachable.
fn sidebar_rows(height: i32) -> (i32, i32) {
    let pages = SECTIONS.iter().map(|(_, pages)| pages.len()).sum::<usize>() as i32;
    let step = |header: i32| (height - SEARCH - SECTIONS.len() as i32 * header) / pages;
    if step(HEADER) >= 22 {
        (HEADER, step(HEADER).min(PAGE_ROW))
    } else {
        (7, step(7).clamp(16, PAGE_ROW))
    }
}

type Area = (i32, i32, i32, i32);

/// The size of a row of choices, then each one's place in it and its width.
type Choices = ((i32, i32), Vec<(i32, i32, i32)>);

enum Control {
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

struct Row {
    title: String,
    detail: String,
    control: Control,
    icon: Option<String>,
}

fn row(title: impl Into<String>, detail: impl Into<String>, control: Control) -> Row {
    Row {
        title: title.into(),
        detail: detail.into(),
        control,
        icon: None,
    }
}

fn startup_row(entry: &crate::services::autostart::Entry) -> Row {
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

fn heading(title: &str) -> Row {
    row(title, "", Control::Heading)
}

fn note(title: impl Into<String>) -> Row {
    row(title, "", Control::Note)
}

fn segments(title: &str, detail: &str, setting: &'static Setting) -> Row {
    row(title, detail, Control::Segments(setting))
}

fn slider(title: &str, detail: &str, setting: &'static Setting, value: String) -> Row {
    row(title, detail, Control::Slider(setting, value))
}

fn gate(item: Row, supported: bool, reason: &str) -> Row {
    if supported {
        item
    } else {
        row(item.title, reason, Control::Blocked)
    }
}

fn picture(title: &str, detail: &str, key: &'static str, prefs: &Prefs) -> Row {
    let name = prefs.read(key);
    let name = name.rsplit('/').next().unwrap_or_default().to_string();
    row(title, detail, Control::Picture(key, name))
}

fn switch(prefs: &Prefs, title: &str, detail: &str, setting: &'static Setting) -> Row {
    let on = prefs.value(setting) == 1;
    let act = Act::Set(index_of(setting), usize::from(!on));
    row(title, detail, Control::Switch(on, act))
}

fn select(prefs: &Prefs, title: &str, detail: &str, key: &str, menu: Menu) -> Row {
    let value = prefs.read(key);
    let value = if value.is_empty() {
        "System default".to_string()
    } else {
        value
    };
    row(title, detail, Control::Select(value, menu))
}

/// A row for a setting that lives in another page.
fn link(title: &str, page: usize) -> Row {
    action(title, i18n::tr(PAGES[page].0), "Open", Act::Page(page))
}

fn percent(prefs: &Prefs, setting: &'static Setting) -> String {
    format!("{}%", prefs.value(setting))
}

fn layout_name(prefs: &Prefs, layout: &str, variant: &str) -> String {
    prefs
        .cache
        .layouts
        .iter()
        .find(|l| l.layout == layout && l.variant == variant)
        .map_or_else(|| format!("{layout} {variant}"), |l| l.name.clone())
}

fn action(title: impl Into<String>, detail: impl Into<String>, label: &str, act: Act) -> Row {
    row(title, detail, Control::Buttons(vec![(label.into(), act)]))
}

fn icon_pack_rows(prefs: &Prefs, list: &mut Vec<Row>) {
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

fn theme_rows(list: &mut Vec<Row>) {
    list.push(heading("Themes"));
    list.push(row("", "", Control::Themes));
    list.push(action(
        "Current look",
        "Colors, wallpaper, effects and icon themes",
        "Save as theme",
        Act::SaveTheme,
    ));
}

fn desktop_rows(prefs: &Prefs) -> Vec<Row> {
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
        segments("Menu size", "", &MENU_SIZE),
        segments("Applications shown as", "", &MENU_VIEW),
        segments("Menu position", "", &MENU_PLACE),
        switch(
            prefs,
            "Highlight new apps",
            "Marks what was installed and not opened yet",
            &MENU_NEW,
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

fn network_rows(prefs: &Prefs) -> Vec<Row> {
    let Some(network) = &prefs.cache.network else {
        return vec![note("Searching for networks...")];
    };
    if let Some(error) = &network.error {
        return vec![
            note("Could not reach NetworkManager."),
            note(error.clone()),
            action("Try again", "", "Refresh", Act::Reload),
        ];
    }
    let mut list = vec![heading("Devices")];
    for (device, kind, state, connection) in &network.devices {
        let up = state.starts_with("connected");
        let kind = match kind.as_str() {
            "ethernet" => "Wired",
            "wifi" => "Wi-Fi",
            other => other,
        };
        let title = format!("{} ({device})", i18n::tr(kind));
        let detail = if up {
            i18n::fill("Connected: {}", &[connection])
        } else {
            "Disconnected".to_string()
        };
        list.push(if state.contains("externally") || state == "unmanaged" {
            row(
                title,
                "Managed outside NetworkManager",
                Control::Value(String::new()),
            )
        } else {
            let label = if up { "Disconnect" } else { "Connect" };
            action(title, detail, label, Act::Device(device.clone(), !up))
        });
    }
    if network.devices.iter().any(|device| device.1 == "wifi") {
        list.push(heading("Wi-Fi"));
        list.push(row(
            "Wi-Fi on",
            "",
            Control::Switch(network.wifi_enabled, Act::WifiPower(!network.wifi_enabled)),
        ));
        for (index, wifi) in network.wifi.iter().enumerate() {
            let security = i18n::tr(if wifi.secure { "secured" } else { "open" });
            let detail = i18n::fill("Signal {}%, {}", &[&wifi.signal.to_string(), security]);
            list.push(if wifi.active {
                row(
                    wifi.ssid.clone(),
                    detail,
                    Control::Value("Connected".into()),
                )
            } else {
                action(wifi.ssid.clone(), detail, "Connect", Act::Wifi(index))
            });
            if prefs.wifi.as_ref() == Some(&wifi.ssid) && wifi.secure {
                list.push(row(
                    "Password",
                    "Empty uses the saved password",
                    Control::Field(
                        prefs.password.clone(),
                        "Network password",
                        Field::Password,
                        Some(("Join", Act::WifiConnect)),
                    ),
                ));
            }
        }
    }
    list.push(action("Refresh the list", "", "Refresh", Act::Reload));
    list
}

fn bluetooth_rows(prefs: &Prefs) -> Vec<Row> {
    match &prefs.cache.bluetooth {
        None => vec![note("Searching...")],
        Some(Err(error)) => vec![
            note("Bluetooth unavailable. Needs the bluez-utils package and the bluetooth service."),
            note(error.clone()),
            action("Try again", "", "Refresh", Act::Reload),
        ],
        Some(Ok(bluetooth)) => {
            let mut list = vec![row(
                "Bluetooth on",
                "",
                Control::Switch(bluetooth.powered, Act::BluetoothPower(!bluetooth.powered)),
            )];
            list.push(heading("Paired devices"));
            for device in bluetooth.devices.iter().filter(|device| device.paired) {
                let label = if device.connected {
                    "Disconnect"
                } else {
                    "Connect"
                };
                let act = Act::BluetoothDevice(device.address.clone(), !device.connected);
                let buttons = vec![
                    (label.to_string(), act),
                    (
                        "Forget".to_string(),
                        Act::BluetoothForget(device.address.clone()),
                    ),
                ];
                let control = Control::Buttons(buttons);
                list.push(row(device.name.clone(), device.address.clone(), control));
            }
            list.push(heading("Nearby devices"));
            list.push(action(
                "Put the device in pairing mode",
                "Devices that ask for a PIN need bluetoothctl",
                "Search",
                Act::BluetoothScan,
            ));
            for device in bluetooth.devices.iter().filter(|device| !device.paired) {
                let act = Act::BluetoothPair(device.address.clone());
                list.push(action(
                    device.name.clone(),
                    device.address.clone(),
                    "Pair",
                    act,
                ));
            }
            list.push(action("Refresh the list", "", "Refresh", Act::Reload));
            list
        }
    }
}

fn notification_rows(prefs: &Prefs) -> Vec<Row> {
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
        action(
            "Notification history",
            i18n::fill("{} stored", &[&prefs.cache.notifications.to_string()]),
            "Clear",
            Act::ClearNotifications,
        ),
    ]);
    list
}

fn framegen_rows(prefs: &Prefs, screen: &str) -> Vec<Row> {
    use settings::*;
    let mut list = vec![heading("Frame generation")];
    if !prefs.cache.capabilities.hardware {
        list.push(note("Only works in the direct hardware session."));
    }
    list.push(switch(
        prefs,
        "Frame generation",
        "Creates frames between those of a game, for smoother motion",
        &FRAMEGEN,
    ));
    list.push(note(
        "Each game starts with it off, showing only the FPS. The shortcut turns it on.",
    ));
    list.push(if prefs.recommending.is_some() {
        row(
            "Options for your computer",
            "",
            Control::Value("Measuring…".into()),
        )
    } else {
        action(
            "Options for your computer",
            "Measures the graphics card and picks the options below",
            "Use recommended",
            Act::Recommend,
        )
    });
    list.push(heading("Applications"));
    list.push(note(
        "Works while one of these applications fills the screen.",
    ));
    for app in rules::apps() {
        if rules::get(&app).framegen {
            let act = Act::ForgetFramegen(app.clone());
            list.push(action(apps::name(&app), app, "Remove", act));
        }
    }
    list.push(row(
        "Add application",
        "",
        Control::Select("Choose".into(), Menu::Framegen),
    ));
    list.push(heading("Frame rate"));
    list.push(segments(
        "Mode",
        "Fixed multiplies the frames; adaptive aims at a number",
        &FRAMEGEN_MODE,
    ));
    if prefs.value(&FRAMEGEN_MODE) == 0 {
        list.push(segments(
            "Multiplier",
            "Frames shown for each one of the game",
            &FRAMEGEN_TIMES,
        ));
    } else {
        list.push(slider(
            "Target",
            "Frames per second on the screen",
            &FRAMEGEN_TARGET,
            format!("{} FPS", prefs.value(&FRAMEGEN_TARGET)),
        ));
    }
    list.push(switch(
        prefs,
        "Limit the game",
        "Off uses the limit of the game itself",
        &FRAMEGEN_LIMITED,
    ));
    if prefs.value(&FRAMEGEN_LIMITED) == 1 {
        list.push(slider(
            "FPS limit",
            "The most the game itself draws",
            &FRAMEGEN_LIMIT,
            format!("{} FPS", prefs.value(&FRAMEGEN_LIMIT)),
        ));
        list.push(switch(
            prefs,
            "Less delay (experimental)",
            "Holds the game before it draws. If it stutters, turn it off",
            &FRAMEGEN_EARLY,
        ));
    }
    list.push(switch(
        prefs,
        "VSync",
        "Off goes over the refresh rate, and the picture can tear",
        &FRAMEGEN_VSYNC,
    ));
    if let Some(refresh) = refresh_of(screen) {
        let (real, output) = framegen::rates(|setting| prefs.value(setting), refresh);
        list.push(row(
            "On this screen",
            "Frames of the game that are used, and frames shown",
            Control::Value(if output.is_finite() {
                format!("{real:.0} → {output:.0} FPS")
            } else {
                FRAMEGEN_TIMES.options[prefs.value(&FRAMEGEN_TIMES)].into()
            }),
        ));
        let target = if prefs.value(&FRAMEGEN_MODE) == 1 {
            prefs.value(&FRAMEGEN_TARGET) as f64
        } else if prefs.value(&FRAMEGEN_LIMITED) == 1 {
            (prefs.value(&FRAMEGEN_LIMIT) * (prefs.value(&FRAMEGEN_TIMES) + 2)) as f64
        } else {
            0.0
        };
        if prefs.value(&FRAMEGEN_VSYNC) == 1 && target > refresh + 1.0 {
            list.push(note(
                "The refresh rate of the screen holds the frames back. Turn VSync off to go over it.",
            ));
        }
    }
    list.push(heading("Quality"));
    let quality = FRAMEGEN_QUALITY.options[prefs.value(&FRAMEGEN_QUALITY)];
    list.push(row(
        "Quality mode",
        "Performance leaves more of the graphics card to the game",
        Control::Select(quality.into(), Menu::FramegenQuality),
    ));
    list.push(segments(
        "Frame queue",
        "Each frame that waits steadies the motion and adds delay",
        &FRAMEGEN_QUEUE,
    ));
    if let Some(index) = shortcuts::index_of(shortcuts::Command::Framegen) {
        list.push(heading("Shortcut"));
        list.push(note("Works with the game in full screen, in front."));
        let mut item = row(
            shortcuts::LIST[index].1,
            "",
            Control::Shortcut(index, prefs.recording == Some(index)),
        );
        item.detail = shortcuts::keys(index, &|key| prefs.read(key)).join(" + ");
        list.push(item);
    }
    list.push(heading("Counter"));
    list.push(switch(
        prefs,
        "Show FPS",
        "Over the game, at the top left",
        &FRAMEGEN_FPS,
    ));
    if prefs.value(&FRAMEGEN_FPS) == 1 {
        let kind = FRAMEGEN_FPS_KIND.options[prefs.value(&FRAMEGEN_FPS_KIND)];
        list.push(row(
            "FPS shown",
            "Generated counts all the frames on the screen",
            Control::Select(kind.into(), Menu::FramegenFps),
        ));
    }
    list
}

/// The refresh rate in a mode such as `1920 × 1080 at 60 Hz`: its last number,
/// in every language.
fn refresh_of(screen: &str) -> Option<f64> {
    screen
        .rsplit(|c: char| !c.is_ascii_digit())
        .find(|number| !number.is_empty())?
        .parse()
        .ok()
        .filter(|&rate: &f64| rate > 0.0)
}

fn development_rows(prefs: &Prefs) -> Vec<Row> {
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
            list.push(action(apps::name(&app), app, "Remove", act));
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
        list.push(action(
            apps::name(&filter.app),
            what,
            "Remove",
            Act::ForgetFilter(filter.id),
        ));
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

fn update_rows(prefs: &Prefs) -> Vec<Row> {
    use updates::State;
    let mut list = vec![heading("Zzzyra and Lume")];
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
        list.push(row("System version", detail, control));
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
            "zzzyra-update only exists on systems installed by Zzzyra.",
        ));
    }
    list.push(heading("Programs"));
    if !updates::supported() {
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

fn scale_row(prefs: &Prefs) -> Row {
    let largest = prefs.cache.capabilities.max_scale;
    let detail = if largest < settings::SCALE.max {
        i18n::fill("This screen supports up to {}%", &[&largest.to_string()])
    } else {
        String::new()
    };
    gate(
        row(
            "Interface scale",
            detail,
            Control::Slider(&settings::SCALE, percent(prefs, &settings::SCALE)),
        ),
        largest > settings::SCALE.min,
        "This screen is too small for a larger interface",
    )
}

fn rows(page: usize, prefs: &Prefs, status: &Status, screen: &str) -> Vec<Row> {
    use settings::*;
    match page {
        page::DESKTOP => desktop_rows(prefs),
        page::NETWORK => network_rows(prefs),
        page::BLUETOOTH => bluetooth_rows(prefs),
        page::NOTIFICATIONS => notification_rows(prefs),
        page::FRAMEGEN => framegen_rows(prefs, screen),
        page::UPDATES => update_rows(prefs),
        page::DEVELOPMENT => development_rows(prefs),
        page::ACCESSIBILITY => vec![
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
        ],
        page::SCREENSHOT => {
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
        page::EFFECTS => {
            let mut list = vec![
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
        page::APPEARANCE => {
            let mut list = vec![
                heading("Colors"),
                segments("Theme", "Automatic uses light from 7:00 to 19:00", &THEME),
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
        page::SCREEN => {
            let (name, mode) = screen.split_once('|').unwrap_or((screen, ""));
            let mut list = vec![heading("Connected monitors")];
            for (connector, monitor, modes) in &prefs.cache.monitors {
                let best = modes.first().map_or("", String::as_str);
                list.push(row(
                    monitor.clone(),
                    i18n::fill("{}, up to {}", &[connector, best]),
                    Control::Value(i18n::fill("{} resolutions", &[&modes.len().to_string()])),
                ));
            }
            list.push(row("Screen in use", name, Control::Value(mode.to_string())));
            if prefs.cache.displays.is_empty() {
                list.push(note(
                    "Resolution, rotation and primary monitor apply to the direct hardware session.",
                ));
            }
            for (index, (name, _, current)) in prefs.cache.displays.iter().enumerate() {
                list.push(heading(name));
                let chosen = prefs.read(&format!("mode-{name}"));
                list.push(row(
                    "Resolution and refresh rate",
                    "Only modes reported by this monitor",
                    Control::Select(
                        if chosen.is_empty() {
                            current.clone()
                        } else {
                            chosen
                        },
                        Menu::Mode(index),
                    ),
                ));
                let profile = prefs.read(&format!("profile-{name}"));
                let shown = match profile.rsplit('/').next() {
                    Some(file) if !file.is_empty() => file.to_string(),
                    _ => "None".to_string(),
                };
                list.push(row(
                    "Color profile",
                    "Calibration curves of an ICC file in ~/.local/share/icc",
                    Control::Select(shown, Menu::Profile(index)),
                ));
                let turn = prefs
                    .read(&format!("rotation-{name}"))
                    .parse::<usize>()
                    .unwrap_or(0);
                let buttons = ["Normal", "90°", "180°", "270°"]
                    .iter()
                    .enumerate()
                    .filter(|(option, _)| *option != turn)
                    .map(|(option, label)| (label.to_string(), Act::Rotate(index, option)))
                    .collect();
                list.push(row(
                    "Rotate",
                    i18n::fill(
                        "Now: {}",
                        &[i18n::tr(["Normal", "90°", "180°", "270°"][turn.min(3)])],
                    ),
                    Control::Buttons(buttons),
                ));
                if prefs.cache.displays.len() > 1 {
                    list.push(if index == 0 {
                        row(
                            "Primary monitor",
                            "Gets the bar and the dock",
                            Control::Value("This one".into()),
                        )
                    } else {
                        action(
                            "Primary monitor",
                            "Gets the bar and the dock",
                            "Use this one",
                            Act::Primary(index),
                        )
                    });
                }
            }
            list.extend([
                heading("Picture"),
                scale_row(prefs),
                segments("Night light", "Warm filter over the screen", &NIGHT),
                slider(
                    "Night light temperature",
                    "Lower is warmer",
                    &WARMTH,
                    format!("{} K", prefs.value(&WARMTH)),
                ),
            ]);
            match prefs.cache.brightness {
                Some(value) => list.push(row(
                    "Brightness",
                    format!("{value}%"),
                    Control::Buttons(vec![
                        ("−".into(), Act::Brightness(-10)),
                        ("+".into(), Act::Brightness(10)),
                    ]),
                )),
                None => list.push(slider(
                    "Brightness",
                    "Dims the picture of the monitor",
                    &settings::BRIGHTNESS,
                    percent(prefs, &settings::BRIGHTNESS),
                )),
            }
            list
        }
        page::KEYBOARD => {
            let layouts = prefs.layouts();
            let mut list = vec![heading("Layouts")];
            for (index, (layout, variant)) in layouts.iter().enumerate() {
                let mut buttons = Vec::new();
                if index > 0 {
                    buttons.push(("Make primary".into(), Act::PrimaryLayout(index)));
                }
                if layouts.len() > 1 {
                    buttons.push(("Remove".into(), Act::RemoveLayout(index)));
                }
                let mut detail = format!("{layout} {variant}").trim().to_string();
                if index == 0 {
                    detail = i18n::fill("{}, primary", &[&detail]);
                }
                list.push(row(
                    layout_name(prefs, layout, variant),
                    detail,
                    Control::Buttons(buttons),
                ));
            }
            list.extend([
                row(
                    "Add layout",
                    "Search by language, country or variant",
                    Control::Select("Choose".into(), Menu::Layout),
                ),
                row(
                    "Primary layout",
                    "",
                    Control::Keyboard(prefs.cache.preview.clone()),
                ),
                segments(
                    "Switch between layouts",
                    "With two or more in the list",
                    &SWITCH,
                ),
                heading("Key repeat"),
                slider(
                    "Delay",
                    "Hold time before repeating starts",
                    &REPEAT_DELAY,
                    format!("{} ms", prefs.value(&REPEAT_DELAY)),
                ),
                slider(
                    "Speed",
                    "Repeats per second",
                    &REPEAT_RATE,
                    format!("{}/s", prefs.value(&REPEAT_RATE)),
                ),
            ]);
            list
        }
        page::MOUSE => {
            let can = &prefs.cache.capabilities;
            let host = "The host session controls the pointer while Lume runs in a window";
            let why = |reason: &'static str| if can.hardware { reason } else { host };
            vec![
                heading("Scrolling"),
                segments("Scroll direction", "Wheel and touchpad", &SCROLL),
                heading("Pointer"),
                select(
                    prefs,
                    "Cursor",
                    "Applications and hardware session",
                    CURSOR_THEME,
                    Menu::Cursors,
                ),
                slider(
                    "Cursor size",
                    "",
                    &CURSOR_SIZE,
                    format!("{} px", prefs.value(&CURSOR_SIZE)),
                ),
                gate(
                    slider(
                        "Cursor speed",
                        "",
                        &SPEED,
                        format!("{}", prefs.value(&SPEED) as i32 - 50),
                    ),
                    can.pointer_speed,
                    why(
                        "Not supported: this pointer reports absolute positions (tablet or virtual machine)",
                    ),
                ),
                gate(
                    segments(
                        "Acceleration",
                        "Adaptive accelerates on fast movements",
                        &ACCEL,
                    ),
                    can.pointer_speed,
                    why("Not supported by the connected pointer"),
                ),
                gate(
                    switch(
                        prefs,
                        "Left-handed",
                        "Swaps the left and right buttons",
                        &LEFT_HANDED,
                    ),
                    can.left_handed,
                    why("Not supported by the connected pointer"),
                ),
                gate(
                    switch(prefs, "Tap to click", "Touchpad", &TAP),
                    can.tap,
                    why("This computer has no touchpad"),
                ),
            ]
        }
        page::SHORTCUTS => {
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
            let mut bound: Vec<(&str, &str, Vec<String>)> =
                apps::shortcuts(&apps, &|key| prefs.read(key))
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
                let mut item = row(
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
                let mut item = row(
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
        page::WINDOWS => {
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
                list.push(action(
                    apps::name(app),
                    &detail,
                    "Remove",
                    Act::ForgetRule(index),
                ));
            }
            list
        }
        page::APPLICATIONS => {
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
        page::SOUND => {
            let sound = &status.sound;
            let mut list = Vec::new();
            let ends = [
                ("Output", "Volume", Target::Speaker, Menu::Output),
                ("Input", "Microphone", Target::Microphone, Menu::Input),
            ];
            for (title, name, target, menu) in ends {
                list.push(heading(title));
                let Some(device) = sound.device(target) else {
                    list.push(note(i18n::fill(
                        "No {} device found.",
                        &[&match i18n::code() {
                            "de" => i18n::tr(title).to_string(),
                            _ => i18n::tr(title).to_lowercase(),
                        }],
                    )));
                    continue;
                };
                let choice = Control::Select(device.description.clone(), menu);
                list.push(row("Device", "", choice));
                list.push(row(name, "", Control::Level(target, device.level)));
            }
            list.push(heading("Applications"));
            if sound.streams.is_empty() {
                list.push(note("Nothing is playing."));
            }
            for stream in &sound.streams {
                let control = Control::Level(Target::App(stream.index), stream.level);
                list.push(row(stream.name.clone(), "", control));
            }
            list.extend([
                heading("Alerts"),
                switch(prefs, "System sounds", "", &SOUNDS),
                action("Test the sound", "", "Play", Act::TestSound),
            ]);
            list
        }
        page::POWER => {
            let mut list = vec![
                heading("Your account"),
                picture("Profile picture", "Shown when you sign in", "face", prefs),
                heading("When idle"),
                segments(
                    "Turn off the screen",
                    "Moving the mouse turns it back on",
                    &BLANK,
                ),
                segments("Suspend", "", &SUSPEND),
                heading("Locking"),
                segments(
                    "Lock automatically",
                    "Asks for your password to return",
                    &LOCK,
                ),
                switch(prefs, "Lock on suspend", "", &LOCK_SLEEP),
            ];
            if let Some((level, charging)) = status.battery {
                list.push(heading("Battery"));
                let state = if charging { "Charging" } else { "On battery" };
                list.push(row(state, "", Control::Value(format!("{level}%"))));
            }
            list.push(heading("Session"));
            for (index, (label, _, _)) in POWER.into_iter().enumerate() {
                list.push(row(
                    label,
                    "",
                    Control::Buttons(vec![(label.into(), Act::Power(index))]),
                ));
            }
            list
        }
        page::LANGUAGE => {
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
        _ => {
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
    }
}

struct View<'a> {
    values: std::collections::BTreeMap<String, String>,
    max_scale: usize,
    canvas: Canvas,
    font: Option<&'a Font>,
    bold: Option<&'a Font>,
    icons: &'a mut Icons,
    slides: &'a mut crate::shell::slides::Slides,
    hover: Option<Act>,
    confirm: Option<Act>,
    hits: Vec<(Area, Act)>,
    tracks: Vec<(Knob, i32, i32)>,
    drag: Option<Knob>,
    order: Vec<(Area, Act)>,
    thumbnails: &'a std::collections::HashMap<String, Vec<u8>>,
    focus: Option<Field>,
    trash: (usize, f32),
}

impl View<'_> {
    fn value(&self, setting: &Setting) -> usize {
        self.values
            .get(setting.key)
            .and_then(|value| value.parse().ok())
            .unwrap_or_else(|| setting.get())
    }

    fn text_value(&self, key: &str) -> String {
        self.values
            .get(key)
            .cloned()
            .unwrap_or_else(|| settings::read(key))
    }

    fn write(&mut self, value: &str, x: i32, y: i32, right: i32, color: [u8; 4]) {
        if let Some(font) = self.font {
            self.canvas.text(font, value, (x, y), right, color);
        }
    }

    fn width(&self, value: &str) -> i32 {
        theme::text_width(self.font, value)
    }

    fn title(&mut self, value: &str, size: f32, x: i32, y: i32, right: i32) {
        if let Some(font) = self.bold.or(self.font) {
            self.canvas.sized(font, size, value, (x, y), right, text());
        }
    }

    fn caption(&mut self, value: &str, x: i32, y: i32, right: i32) {
        if let Some(font) = self.font {
            self.canvas
                .sized(font, CAPTION, value, (x, y), right, dim());
        }
    }

    /// A value that ends at `right`.
    fn write_end(&mut self, value: &str, right: i32, y: i32, color: [u8; 4]) {
        let x = right - self.width(value);
        self.write(value, x, y, right + 1, color);
    }

    fn hit(&mut self, area: Area, act: Act) {
        if !self.order.iter().any(|(_, other)| other == &act) {
            self.order.push((area, act.clone()));
        }
        let (top, bottom) = self.canvas.clip;
        let start = area.1.max(top);
        let end = (area.1 + area.3).min(bottom);
        if end > start {
            self.hits.push(((area.0, start, area.2, end - start), act));
        }
    }

    fn button(&mut self, area: Area, label: &str, act: Act, active: bool) {
        let asking = self.confirm.as_ref() == Some(&act);
        let hovered = self.hover.as_ref() == Some(&act);
        if asking {
            self.canvas.rounded(area, 9, theme::alarm());
        } else if active {
            self.canvas.primary(area, 9, hovered);
        } else {
            self.canvas.button(area, 9, hovered);
        }
        let label = if asking { "Confirm" } else { label };
        let x = area.0 + (area.2 - self.width(label)).max(0) / 2;
        let color = if asking {
            theme::ink_on(theme::alarm())
        } else if active {
            on_accent()
        } else {
            text()
        };
        self.write(label, x, area.1 + area.3 / 2 + 5, area.0 + area.2, color);
        self.hit(area, act);
    }

    /// Plain text that acts, for what should not call for attention.
    fn link(&mut self, x: i32, y: i32, label: &str, act: Act) {
        let asking = self.confirm.as_ref() == Some(&act);
        let label = if asking { "Confirm" } else { label };
        let color = if asking {
            theme::alarm()
        } else if self.hover.as_ref() == Some(&act) {
            text()
        } else {
            dim()
        };
        let width = self.width(label);
        self.write(label, x, y + 19, x + width + 1, color);
        self.hit((x - 2, y, width + 4, 28), act);
    }

    fn button_width(&self, label: &str) -> i32 {
        (self.width(label) + 28).max(if self.confirm.is_some() { 92 } else { 38 })
    }

    fn switch(&mut self, x: i32, y: i32, (name, on): (&str, bool), act: Act) {
        let hovered = self.hover.as_ref() == Some(&act);
        let shown = self
            .slides
            .at(&format!("switch-{name}"), f32::from(u8::from(on)));
        self.canvas.toggle((x, y), shown, hovered);
        self.hit((x, y, 42, 24), act);
    }

    /// The icon a desktop file names, or a terminal for a bare command.
    fn app_icon(&mut self, name: &str, x: i32, y: i32) {
        if let Some(pixmap) = self.icons.get(name, 30) {
            self.canvas.pixmap(pixmap, (x, y));
        } else {
            self.canvas.rounded((x, y, 30, 30), 8, soft());
            self.canvas.glyph("terminal", (x + 6, y + 6), 18, dim());
        }
    }

    fn slider(&mut self, knob: Knob, fraction: f32, (x, y, width): (i32, i32, i32), lit: bool) {
        let act = Act::Slide(knob);
        let hot = self.drag == Some(knob) || self.hover.as_ref() == Some(&act);
        self.canvas.slider((x, y, width), fraction, hot, lit);
        self.tracks.push((knob, x, width));
        self.hit((x - 10, y - 16, width + 20, 32), act);
    }

    fn control_width(&self, control: &Control, width: i32) -> i32 {
        match control {
            Control::Segments(setting) => self.segments(setting, width).0.0,
            Control::Buttons(buttons) => {
                let buttons: i32 = buttons
                    .iter()
                    .map(|(label, _)| self.button_width(label) + 8)
                    .sum();
                buttons - 8
            }
            Control::Select(..) => CONTROL,
            Control::Picture(..) => 370,
            Control::Blocked => self.width("Unavailable"),
            Control::Slider(_, value) => CONTROL + self.width(value) + 16,
            Control::Level(..) => CONTROL + 104,
            Control::Value(value) => self.width(value).min(width - 230),
            Control::Progress(_) => PROGRESS,
            Control::Switch(..) => 42,
            Control::Toggle(_, _, remove) => 42 + if remove.is_some() { 112 } else { 0 },
            Control::Field(..) => 360,
            Control::Accents(setting, _) => setting.options.len() as i32 * SWATCH - 8,
            _ => 0,
        }
    }

    fn carded_height(&self, item: &Row, width: i32) -> Option<i32> {
        match &item.control {
            Control::Heading
            | Control::Note
            | Control::Themes
            | Control::Wallpapers(_)
            | Control::Keyboard(_) => None,
            Control::Shortcut(..) | Control::AppShortcut(..) | Control::GlobalShortcut(..) => {
                Some(46)
            }
            control => {
                let wide = self.control_width(control, width);
                let mut height = if wide > 0 && width - wide < 220 {
                    TALL_ROW
                } else {
                    ROW
                };
                if let Control::Segments(setting) = control {
                    height += self.segments(setting, width).0.1 - 34;
                }
                Some(height)
            }
        }
    }

    fn rows(&mut self, rows: Vec<Row>, x: i32, mut y: i32, width: i32) -> i32 {
        const INSET: i32 = 16;
        let inner = width - INSET * 2;
        let mut rows = rows.into_iter().peekable();
        // The first heading of a page needs no air above it.
        if rows
            .peek()
            .is_some_and(|item| matches!(item.control, Control::Heading))
        {
            y -= 10;
        }
        while let Some(item) = rows.next() {
            if self.carded_height(&item, inner).is_none() {
                y += self.row(item, x, y, width);
                continue;
            }
            let mut group = vec![item];
            while let Some(next) = rows.next_if(|next| self.carded_height(next, inner).is_some()) {
                group.push(next);
            }
            let tall: i32 = group
                .iter()
                .filter_map(|item| self.carded_height(item, inner))
                .sum();
            self.canvas.card((x, y, width, tall), 12);
            for (index, item) in group.into_iter().enumerate() {
                if index > 0 {
                    self.canvas.divider(x + INSET, y, inner);
                }
                y += self.row(item, x + INSET, y, inner);
            }
            y += 8;
        }
        y
    }

    fn row(&mut self, item: Row, x: i32, y: i32, width: i32) -> i32 {
        let right = x + width;
        let has_detail = !item.detail.is_empty();
        let control_width = self.control_width(&item.control, width);
        let stacked = control_width > 0 && width - control_width < 220;
        let text_right = if stacked || control_width == 0 {
            right
        } else {
            right - control_width - 16
        };
        match item.control {
            Control::Heading => {
                self.title(&item.title, BODY, x, y + 25, right);
                return 38;
            }
            Control::Note => {
                self.caption(&item.title, x, y + 18, right);
                return 30;
            }
            Control::Shortcut(index, recording) => {
                let keys = shortcuts::keys(index, &|key| self.text_value(key));
                let changed = shortcuts::changed(index, &|key| self.text_value(key));
                let reset = changed.then_some(("Reset", Act::RestoreShortcut(index)));
                let keys = (keys, recording, Act::Record(index), reset);
                self.shortcut(keys, &item.title, (x, y, width));
                return 46;
            }
            Control::AppShortcut(ref app, ref keys, recording) => {
                let stored = self.text_value(&shortcuts::app_key(app));
                let label = if stored.is_empty() { "Remove" } else { "Reset" };
                let clear = Some((label, Act::ClearApp(app.clone())));
                let keys = (keys.clone(), recording, Act::RecordApp(app.clone()), clear);
                self.shortcut(keys, &item.title, (x, y, width));
                return 46;
            }
            Control::GlobalShortcut(ref key, recording) => {
                let keys = shortcuts::decode(&self.text_value(key))
                    .map(|(mods, sym)| shortcuts::names(mods, sym))
                    .unwrap_or_default();
                let clear = (!keys.is_empty()).then(|| ("Remove", Act::ClearGlobal(key.clone())));
                // Without keys there would be nothing to click.
                let keys = if keys.is_empty() {
                    vec![i18n::tr("Choose…").to_string()]
                } else {
                    keys
                };
                let keys = (keys, recording, Act::RecordGlobal(key.clone()), clear);
                self.shortcut(keys, &item.title, (x, y, width));
                return 46;
            }
            _ => {}
        }
        let title_y = if has_detail { y + 23 } else { y + 32 };
        let mut words = x;
        if let Some(icon) = &item.icon {
            self.app_icon(icon, x, y + (ROW - 30) / 2);
            words += 42;
        }
        self.write(&item.title, words, title_y, text_right, text());
        if has_detail {
            self.caption(&item.detail, words, y + 42, text_right);
        }
        let mut height = if stacked { TALL_ROW } else { ROW };
        // The middle of the line the control sits on.
        let middle = if stacked { y + 71 } else { y + ROW / 2 };
        let left = if stacked { x } else { right - control_width };
        match item.control {
            Control::Switch(on, act) => {
                self.switch(right - 42, middle - 12, (&item.title, on), act)
            }
            Control::Toggle(on, act, remove) => {
                self.switch(right - 42, middle - 12, (&item.title, on), act);
                if let Some(remove) = remove {
                    self.button((right - 154, middle - 16, 100, 32), "Remove", remove, false);
                }
            }
            Control::Segments(setting) => {
                let ((total, tall), areas) = self.segments(setting, width);
                let left = if stacked { x } else { right - total };
                let top = middle - 17;
                self.canvas.track((left, top, total, tall));
                let picked = self.value(setting);
                if let Some((_, (at_x, at_y, span))) = offered(setting)
                    .into_iter()
                    .zip(&areas)
                    .find(|((option, _), _)| *option == picked)
                {
                    let key = setting.key;
                    // From the start of the track: a place in the window would slide,
                    // and repaint the page each frame, whenever the window is resized.
                    let x = left as f32 + self.slides.at(&format!("{key}-x"), *at_x as f32);
                    let wide = self.slides.at(&format!("{key}-w"), *span as f32);
                    self.canvas.chosen((x as i32, top + at_y, wide as i32, 28));
                }
                for ((option, name), (at_x, at_y, span)) in offered(setting).into_iter().zip(areas)
                {
                    let area = (left + at_x, top + at_y, span, 28);
                    let act = Act::Set(index_of(setting), option);
                    let chosen = self.value(setting) == option;
                    if !chosen && self.hover.as_ref() == Some(&act) {
                        self.canvas.rounded(area, 7, soft());
                    }
                    let font = if chosen {
                        self.bold.or(self.font)
                    } else {
                        self.font
                    };
                    if let Some(font) = font {
                        let label = theme::text_width(Some(font), name);
                        let at = (area.0 + (span - label) / 2, area.1 + 19);
                        let color = if chosen { text() } else { dim() };
                        self.canvas.text(font, name, at, area.0 + span, color);
                    }
                    self.hit(area, act);
                }
                height += tall - 34;
            }
            Control::Buttons(buttons) => {
                let mut at = left;
                for (label, act) in buttons {
                    let button = self.button_width(&label);
                    self.button((at, middle - 16, button, 32), &label, act, false);
                    at += button + 8;
                }
            }
            Control::Select(value, menu) => {
                let area = (left, middle - 17, CONTROL, 34);
                let act = Act::Open(menu);
                self.canvas.rounded(area, 9, theme::well());
                self.canvas.ring(area, 9, 1, theme::line());
                if self.hover.as_ref() == Some(&act) {
                    self.canvas.rounded(area, 9, soft());
                }
                self.write(&value, left + 13, middle + 5, left + CONTROL - 32, text());
                let (cx, cy) = ((left + CONTROL - 17) as f32, (middle - 2) as f32);
                self.canvas.line((cx - 4.0, cy), (cx, cy + 4.0), dim());
                self.canvas.line((cx, cy + 4.0), (cx + 4.0, cy), dim());
                self.hit(area, act);
            }
            Control::Picture(key, name) => {
                let shown = if name.is_empty() {
                    "No picture"
                } else {
                    name.as_str()
                };
                self.write(shown, left, middle + 5, left + 172, dim());
                let choose = if name.is_empty() { 282 } else { 180 };
                self.button(
                    (left + choose, middle - 16, 88, 32),
                    "Choose…",
                    Act::PickFile(key),
                    false,
                );
                if !name.is_empty() {
                    let remove = Act::Choose(key, String::new());
                    self.button((left + 276, middle - 16, 94, 32), "Remove", remove, false);
                }
            }
            Control::Blocked => {
                self.write("Unavailable", left, middle + 5, right + 1, dim());
            }
            Control::Slider(setting, value) => {
                let largest = if std::ptr::eq(setting, &settings::SCALE) {
                    self.max_scale
                } else {
                    setting.max
                };
                let shown = self.value(setting).min(largest);
                let fraction = shown.saturating_sub(setting.min) as f32
                    / (largest - setting.min).max(1) as f32;
                let knob = Knob::Setting(index_of(setting));
                let start = left + control_width - CONTROL;
                self.write_end(&value, start - 16, middle + 5, dim());
                self.slider(knob, fraction, (start, middle, CONTROL), true);
            }
            Control::Level(target, level) => {
                let act = Act::Mute(target);
                let mute = (left, middle - 17, 34, 34);
                self.canvas
                    .button(mute, 9, self.hover.as_ref() == Some(&act));
                let icon = match (target, level.muted) {
                    (Target::Microphone, _) => "mic",
                    (_, true) => "mute",
                    (_, false) => "volume",
                };
                let color = if level.muted { dim() } else { text() };
                self.canvas.glyph(icon, (left + 8, middle - 9), 18, color);
                self.hit(mute, act);
                let value = if level.muted {
                    "Muted".to_string()
                } else {
                    format!("{}%", level.volume)
                };
                let start = left + control_width - CONTROL;
                self.write_end(&value, start - 16, middle + 5, dim());
                self.slider(
                    Knob::Level(target),
                    level.volume as f32 / 100.0,
                    (start, middle, CONTROL),
                    !level.muted,
                );
            }
            Control::Progress(percent) => {
                let label = percent.map_or("…".to_string(), |percent| format!("{percent}%"));
                self.write(
                    &label,
                    right - self.width(&label),
                    middle + 5,
                    right + 1,
                    dim(),
                );
                let fraction = percent.unwrap_or(0) as f32 / 100.0;
                self.canvas
                    .progress((left, middle, PROGRESS - 52), fraction);
            }
            Control::Value(value) => {
                self.write(&value, left, middle + 5, right + 1, dim());
            }
            Control::Field(value, placeholder, field, submit) => {
                let area = (left, middle - 17, 264, 34);
                let style = Style {
                    secret: field == Field::Password,
                    search: false,
                    focused: self.focus == Some(field),
                };
                value.paint(&mut self.canvas, self.font, area, placeholder, style);
                self.hit(area, Act::Focus(field));
                if let Some(submit) = submit {
                    let (label, act) = submit;
                    self.button((left + 272, middle - 16, 88, 32), label, act, false);
                }
            }
            Control::Accents(accent_setting, hue) => {
                for option in 0..accent_setting.options.len() {
                    let at = left + option as i32 * SWATCH;
                    let act = Act::Set(index_of(accent_setting), option);
                    let around =
                        |by: i32| (at + 2 - by, middle - 12 - by, 24 + by * 2, 24 + by * 2);
                    if self.value(accent_setting) == option {
                        self.canvas.rounded(around(4), 16, text());
                        self.canvas.rounded(around(2), 14, theme::raised());
                    } else if self.hover.as_ref() == Some(&act) {
                        self.canvas.rounded(around(4), 16, soft());
                    }
                    let swatch = theme::accent_of(option, self.value(hue) as i32);
                    self.canvas.rounded(around(0), 12, swatch);
                    self.hit(around(2), act);
                }
            }
            Control::Wallpapers(chosen) => {
                let count = chosen.options.len() as i32;
                let each = ((width - 14 * (count - 1)) / count).min(220);
                let tall = each * 9 / 16;
                for option in 0..count {
                    let at = x + option * (each + 14);
                    let act = Act::Set(index_of(chosen), option as usize);
                    let frame = (at - 3, y + 49, each + 6, tall + 6);
                    if self.value(chosen) == option as usize {
                        self.canvas.rounded(frame, 13, accent());
                    } else if self.hover.as_ref() == Some(&act) {
                        self.canvas.rounded(frame, 13, dim());
                    }
                    if self.canvas.shows(y + 52, tall) {
                        let preview =
                            theme::remembered(format!("wallpaper-{option}-{each}x{tall}"), || {
                                wallpaper::draw(each, tall, option as usize)
                            });
                        self.canvas.blit(&preview, (at, y + 52), 10);
                    }
                    self.hit((at, y + 52, each, tall), act);
                }
                height = tall + 70;
            }
            Control::Themes => {
                height = self.theme_cards(x, y, width);
            }
            Control::Keyboard(keys) => {
                let unit = (width / 14).min(44);
                for (line, symbols) in keys.iter().enumerate() {
                    let offset = [0, unit * 3 / 2, unit * 7 / 4, unit][line.min(3)];
                    for (column, symbol) in symbols.iter().enumerate() {
                        let area = (
                            x + offset + column as i32 * unit,
                            y + 40 + line as i32 * unit,
                            unit - 4,
                            unit - 4,
                        );
                        self.canvas.rounded(area, 7, soft());
                        let label_x = area.0 + (area.2 - self.width(symbol)) / 2;
                        self.write(
                            symbol,
                            label_x,
                            area.1 + area.3 / 2 + 5,
                            area.0 + area.2,
                            text(),
                        );
                    }
                }
                height = 40 + unit * 4 + 12;
            }
            _ => {}
        }
        height
    }

    fn shortcut(
        &mut self,
        (keys, recording, act, extra): (Vec<String>, bool, Act, Option<(&str, Act)>),
        title: &str,
        (x, y, width): (i32, i32, i32),
    ) {
        let right = x + width;
        let widths: Vec<i32> = keys
            .iter()
            .map(|key| (self.width(key) + 22).max(34))
            .collect();
        let prompt = "Press the keys";
        let total = if recording {
            self.width(prompt) + 28
        } else {
            widths.iter().sum::<i32>() + 6 * (keys.len() as i32 - 1).max(0)
        };
        let left = right - total;
        let area = (left - 8, y + 5, total + 16, 36);
        self.write(title, x, y + 28, area.0 - 130, text());
        if recording {
            self.canvas.rounded(area, 9, theme::fill());
            self.write(prompt, left + 14, y + 28, right, on_accent());
        } else {
            if self.hover.as_ref() == Some(&act) {
                self.canvas.rounded(area, 10, soft());
            }
            let mut at = left;
            for (key, key_width) in keys.iter().zip(widths) {
                self.canvas.button((at, y + 10, key_width, 27), 7, false);
                self.write(
                    key,
                    at + (key_width - self.width(key)) / 2,
                    y + 29,
                    at + key_width,
                    text(),
                );
                at += key_width + 6;
            }
        }
        self.hit(area, act);
        if let Some((label, act)) = extra
            && !recording
        {
            let wide = (self.width(i18n::tr(label)) + 24).max(62);
            self.button((area.0 - wide - 8, y + 8, wide, 30), label, act, false);
        }
    }

    fn theme_cards(&mut self, x: i32, y: i32, width: i32) -> i32 {
        const GAP: i32 = 14;
        let columns = ((width + GAP) / 194).clamp(2, 4);
        let each = ((width - GAP * (columns - 1)) / columns).min(224);
        let tall = (each - 12) * 9 / 16;
        let card = tall + 42;
        let cards = themes::contents();
        let current = themes::current(&cards);
        for (index, (name, content, own)) in cards.iter().enumerate() {
            let (column, line) = (index as i32 % columns, index as i32 / columns);
            let (left, top) = (x + column * (each + GAP), y + 6 + line * (card + GAP));
            let act = Act::ApplyTheme(index);
            let frame = (left - 3, top - 3, each + 6, card + 6);
            if current == Some(index) {
                self.canvas.rounded(frame, 15, accent());
            } else if self.hover.as_ref() == Some(&act) {
                self.canvas.rounded(frame, 15, theme::groove());
            }
            self.canvas.card((left, top, each, card), 12);
            self.hit((left, top, each, card), act);
            self.theme_preview(content, (left + 6, top + 6, each - 12, tall));
            let room = each - 16;
            let start = left + 8 + (room - self.width(name)).max(0) / 2;
            self.write(name, start, top + tall + 29, left + each - 8, text());
            if *own {
                let delete = Act::DeleteTheme(index - themes::BUILTIN.len());
                let slot = index - themes::BUILTIN.len();
                let glow = if self.trash.0 == slot {
                    self.trash.1
                } else {
                    0.0
                };
                self.trash_button((left + each - 40, top + 18, 28, 28), glow, delete);
            }
        }
        let lines = (cards.len() as i32 + columns - 1) / columns;
        lines * (card + GAP) + 10
    }

    fn trash_button(&mut self, area: Area, glow: f32, act: Act) {
        let mix = |from: [u8; 4], to: [u8; 4]| -> [u8; 4] {
            std::array::from_fn(|i| (from[i] as f32 + (to[i] as f32 - from[i] as f32) * glow) as u8)
        };
        let ink = mix(text(), theme::ink_on(theme::alarm()));
        self.canvas
            .rounded(area, 9, mix(theme::raised(), theme::alarm()));
        let (x, y) = (area.0 + 8, area.1 + 6);
        self.canvas.rounded((x + 3, y, 6, 3), 1, ink);
        self.canvas.rounded((x, y + 2, 12, 2), 1, ink);
        self.canvas.rounded((x + 1, y + 5, 10, 11), 3, ink);
        let slot = mix(theme::raised(), theme::alarm());
        self.canvas.rounded((x + 4, y + 7, 1, 7), 0, slot);
        self.canvas.rounded((x + 7, y + 7, 1, 7), 0, slot);
        self.hit(area, act);
    }

    fn theme_preview(&mut self, content: &str, (x, y, width, height): Area) {
        if !self.canvas.shows(y, height) {
            return;
        }
        let look = themes::look(content);
        let drawn = wallpaper::drawn(look.wallpaper);
        let thumbnails = self.thumbnails;
        let ready = |path: &str| thumbnails.get(path).filter(|pixels| !pixels.is_empty());
        let chosen = ready(&look.picture);
        let picture = chosen.or_else(|| ready(&drawn));
        // What the preview is made of: it is painted again only when this changes.
        let key = format!(
            "theme-{content}-{width}x{height}-{}-{}-{}",
            chosen.is_some(),
            picture.is_some(),
            settings::light()
        );
        let preview = theme::remembered(key, || {
            let mut preview = Canvas::new(width, height);
            preview.rounded((0, 0, width, height), 0, theme::INK);
            if let Some(pixels) = picture {
                preview.image(pixels, wallpaper::THUMBNAIL, (0, 0, width, height));
            }
            let accent = theme::accent_of(look.accent, look.hue);
            let (surface, side, ink) = if look.light {
                (
                    [238, 242, 243, 244],
                    [220, 229, 232, 255],
                    [20, 34, 46, 150],
                )
            } else {
                ([11, 16, 21, 244], [19, 26, 33, 255], [232, 238, 242, 140])
            };

            preview.rounded((0, 0, width, 10), 0, surface);
            preview.rounded((5, 2, 6, 6), 3, accent);
            preview.rounded((width / 2 - 12, 4, 24, 3), 1, ink);
            for dot in 0..3 {
                preview.rounded((width - 10 - dot * 8, 3, 4, 4), 2, ink);
            }

            let (left, top) = (width / 5, 20);
            let (wide, tall) = (width * 3 / 5, height - 48);
            preview.rounded((left - 2, top + 1, wide + 4, tall + 3), 9, [0, 0, 20, 70]);
            preview.rounded((left, top, wide, tall), 7, surface);
            for (dot, color) in [accent, ink, ink].into_iter().enumerate() {
                preview.rounded((left + wide - 10 - dot as i32 * 8, top + 4, 5, 5), 2, color);
            }
            preview.rounded((left + 8, top + 5, 30, 3), 1, ink);
            let body = top + 13;
            preview.rounded((left + 4, body, wide / 4, tall - 17), 4, side);
            preview.rounded((left + 7, body + 4, wide / 4 - 6, 6), 3, accent);
            for line in 0..2 {
                preview.rounded((left + 9, body + 15 + line * 8, wide / 4 - 12, 3), 1, ink);
            }
            let start = left + wide / 4 + 12;
            let span = wide - wide / 4 - 20;
            for (line, share) in [100, 80, 90].into_iter().enumerate() {
                let at = body + 5 + line as i32 * 9;
                preview.rounded((start, at, span * share / 100, 3), 1, ink);
            }
            preview.rounded((left + wide - 34, top + tall - 14, 28, 9), 4, accent);

            let dock = width / 2 - 33;
            preview.rounded((dock, height - 21, 66, 17), 7, surface);
            for (icon, color) in [accent, theme::accent_of(2, 0), theme::accent_of(3, 0), ink]
                .into_iter()
                .enumerate()
            {
                preview.rounded((dock + 6 + icon as i32 * 15, height - 18, 11, 11), 3, color);
            }
            preview
        });
        self.canvas.blit(&preview, (x, y), 8);
    }

    /// Size of a row of choices and where each sits in it: one line as wide
    /// as their names, or a grid when they do not fit.
    fn segments(&self, setting: &Setting, width: i32) -> Choices {
        let widths: Vec<i32> = offered(setting)
            .iter()
            .map(|(_, name)| theme::text_width(self.bold.or(self.font), name) + 30)
            .collect();
        let total: i32 = widths.iter().sum::<i32>() + 6;
        if total <= width {
            let mut at = 3;
            let areas = widths
                .iter()
                .map(|wide| {
                    at += wide;
                    (at - wide, 3, *wide)
                })
                .collect();
            return ((total, 34), areas);
        }
        let span = widths.iter().copied().max().unwrap_or(60);
        let count = widths.len().max(1) as i32;
        let columns = ((width - 6) / span).clamp(1, count);
        let lines = (count + columns - 1) / columns;
        let areas = (0..count)
            .map(|at| (3 + at % columns * span, 3 + at / columns * 30, span))
            .collect();
        ((span * columns + 6, lines * 30 + 4), areas)
    }
}

/// The choices to show: of the terminals, only the installed ones.
fn offered(setting: &Setting) -> Vec<(usize, &'static str)> {
    let terminal = std::ptr::eq(setting, &settings::TERMINAL);
    setting
        .options
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, name)| !terminal || installed(&name.to_lowercase()))
        .collect()
}

pub struct Painted {
    pub canvas: Canvas,
    pub hits: Vec<(Area, Act)>,
    pub tracks: Vec<(Knob, i32, i32)>,
}

pub const TOAST_TIME: f32 = 3.0;
const TOAST_IN: f32 = 0.28;
const TOAST_OUT: f32 = 0.35;

pub fn toast_phase(elapsed: f32, animated: bool) -> Option<(f32, i32)> {
    if elapsed >= TOAST_TIME {
        return None;
    }
    if !animated {
        return Some((1.0, 0));
    }
    let entering = (elapsed / TOAST_IN).min(1.0);
    let leaving = ((TOAST_TIME - elapsed) / TOAST_OUT).min(1.0);
    let shown = 1.0 - (1.0 - entering.min(leaving)).powi(3);
    Some((shown, ((1.0 - shown) * 26.0).round() as i32))
}

pub fn paint_toast(
    canvas: &mut Canvas,
    font: Option<&Font>,
    (width, height): (i32, i32),
    (message, ok): (&str, bool),
    (shown, drop): (f32, i32),
) {
    let fade = |mut color: [u8; 4]| {
        color[3] = (color[3] as f32 * shown) as u8;
        color
    };
    let toast = (theme::text_width(font, message) + 62).min(width - 40);
    let area = ((width - toast) / 2, height - 56 + drop, toast, 38);
    canvas.glow(area, 12, 8, fade(theme::shade(110)));
    canvas.rounded(area, 12, fade(theme::raised()));
    canvas.ring(area, 12, 1, fade(theme::edge()));
    if ok {
        canvas.rounded((area.0 + 18, area.1 + 15, 8, 8), 4, fade(theme::good()));
    } else {
        canvas.glyph(
            "warning",
            (area.0 + 13, area.1 + 10),
            18,
            fade(theme::alarm()),
        );
    }
    if let Some(font) = font {
        let at = (area.0 + 40, area.1 + 24);
        canvas.text(font, message, at, area.0 + toast - 12, fade(text()));
    }
}

pub fn paint(
    art: &mut Art,
    prefs: &mut Prefs,
    hover: Option<Act>,
    status: &Status,
    screen: &str,
    (width, height): (i32, i32),
) -> Painted {
    let bold = art.font.as_ref().map(Font::strong);
    let mut view = View {
        values: prefs.staged.clone(),
        max_scale: prefs
            .cache
            .capabilities
            .max_scale
            .max(settings::SCALE.min + settings::SCALE.step),
        canvas: Canvas::new(width, height),
        font: art.font.as_ref(),
        bold: bold.as_ref(),
        icons: &mut art.icons,
        slides: &mut art.slides,
        hover,
        confirm: prefs.confirm.clone(),
        hits: Vec::new(),
        tracks: Vec::new(),
        drag: prefs.drag.map(|drag| drag.0),
        order: Vec::new(),
        thumbnails: &prefs.thumbnails,
        focus: prefs.focus,
        trash: prefs.trash,
    };
    view.canvas
        .rounded((0, 0, width, height), 0, theme::ground());
    view.canvas
        .rounded((0, 0, SIDE, height), 0, theme::surface());
    view.canvas.upright(SIDE, 0, height);

    let content = (width - SIDE - MARGIN * 2).clamp(240, 700);
    let x = SIDE + (width - SIDE - content) / 2;
    let search = apps::fold(prefs.search.text());

    const BAR: i32 = 64;
    let pending = prefs.pending();
    let bottom = if pending > 0 { height - BAR } else { height };
    view.canvas.clip = (TOP, bottom);
    let mut y = TOP - prefs.scroll;
    if search.is_empty() {
        y = view.rows(rows(prefs.page, prefs, status, screen), x, y, content);
        if resettable(prefs.page) {
            view.link(x + 2, y + 6, "Restore defaults", Act::ResetPage(prefs.page));
            y += 34;
        }
    } else {
        let mut found = 0;
        for page in (0..PAGES.len()).filter(|&page| page != page::ABOUT) {
            let mut matches: Vec<Row> = rows(page, prefs, status, screen)
                .into_iter()
                .filter(|item| {
                    !matches!(item.control, Control::Heading | Control::Note)
                        && apps::fold(&format!(
                            "{} {}",
                            i18n::tr(&item.title),
                            i18n::tr(&item.detail)
                        ))
                        .contains(&search)
                })
                .collect();
            if apps::fold(i18n::tr(PAGES[page].0)).contains(&search) && matches.is_empty() {
                matches.push(row(
                    i18n::fill("Open {}", &[i18n::tr(PAGES[page].0)]),
                    "",
                    Control::Buttons(vec![("Open".into(), Act::Page(page))]),
                ));
            }
            if matches.is_empty() {
                continue;
            }
            found += matches.len();
            y += view.row(heading(PAGES[page].0), x, y, content);
            y = view.rows(matches, x, y, content);
        }
        if found == 0 {
            y += view.row(note("No setting found."), x, y, content);
        }
    }
    let overflow = (y + prefs.scroll + 16 - bottom).max(0);
    prefs.overflow = overflow;
    if overflow > 0 {
        let track = bottom - TOP;
        let thumb = (track * track / (track + overflow)).max(32);
        let at = TOP + (track - thumb) * prefs.scroll.min(overflow) / overflow;
        view.canvas
            .rounded((width - 8, at, 4, thumb), 2, theme::faint());
    }
    view.canvas.clip = (0, height);

    if pending > 0 {
        view.canvas.divider(SIDE + 1, bottom, width - SIDE - 1);
        let top = bottom + 15;
        let apply_width = view.button_width("Apply") + 36;
        let mut at = x + content - apply_width;
        view.button((at, top, apply_width, 34), "Apply", Act::Apply, true);
        let discard = view.button_width("Discard") + 8;
        at -= discard + 8;
        view.button((at, top, discard, 34), "Discard", Act::Discard, false);
        view.write("Unapplied changes", x, top + 22, at - 12, dim());
    }

    let header = if search.is_empty() {
        PAGES[prefs.page].0
    } else {
        "Results"
    };
    view.title(header, TITLE, x, 42, x + content);

    let field = (12, 6, SIDE - 24, 34);
    let style = Style {
        search: true,
        focused: prefs.focus == Some(Field::Search),
        secret: false,
    };
    prefs
        .search
        .paint(&mut view.canvas, view.font, field, "Search", style);
    view.hit(field, Act::Focus(Field::Search));

    let (header, step) = sidebar_rows(height);
    let mut top = SEARCH;
    for (section, pages) in SECTIONS {
        if header == HEADER {
            view.caption(section, 23, top + 21, SIDE - 12);
        } else {
            view.canvas.divider(23, top + header / 2, SIDE - 46);
        }
        top += header;
        for &index in pages {
            let (name, icon) = PAGES[index];
            let area = (12, top, SIDE - 24, step);
            let act = Act::Page(index);
            let current = index == prefs.page && prefs.search.is_empty();
            if current {
                view.canvas.selected(area, 7);
            } else if view.hover.as_ref() == Some(&act) {
                view.canvas.rounded(area, 7, soft());
            }
            let color = if current { text() } else { dim() };
            view.canvas
                .glyph(icon, (23, top + (step - 18) / 2), 18, color);
            view.write(name, 51, top + step / 2 + 5, area.0 + area.2, text());
            view.hit(area, act);
            top += step;
        }
    }

    if let Some(dropdown) = &prefs.dropdown {
        view.hits.clear();
        view.tracks.clear();
        view.canvas
            .rounded((0, 0, width, height), 0, theme::shade(150));
        view.hit((0, 0, width, height), Act::Dismiss);
        let matches = dropdown.matches();
        let line_height = 36;
        let visible = ((height - 140) / line_height).clamp(3, 10);
        let box_width = 440.min(width - 40);
        let box_height = 66 + visible * line_height + 8;
        let (bx, by) = ((width - box_width) / 2, (height - box_height) / 2);
        view.canvas
            .rounded((bx, by, box_width, box_height), 14, theme::raised());
        view.canvas
            .ring((bx, by, box_width, box_height), 14, 1, theme::edge());
        let query = (bx + 12, by + 14, box_width - 24, 38);
        let style = Style {
            search: true,
            focused: true,
            secret: false,
        };
        dropdown
            .query
            .paint(&mut view.canvas, view.font, query, "Type to search", style);
        view.hit(query, Act::Focus(Field::Dropdown));
        let display = |index: usize, prefix: &str| {
            prefs.cache.displays.get(index).map(|(name, _, current)| {
                let chosen = prefs.read(&format!("{prefix}-{name}"));
                if chosen.is_empty() && prefix == "mode" {
                    current.clone()
                } else {
                    chosen
                }
            })
        };
        let current: Vec<String> = match dropdown.menu {
            Menu::Layout => prefs
                .layouts()
                .iter()
                .map(|(l, v)| format!("{l}:{v}"))
                .collect(),
            Menu::Icons => vec![prefs.read(settings::ICON_THEME)],
            Menu::Cursors => vec![prefs.read(settings::CURSOR_THEME)],
            Menu::Gtk => vec![prefs.read(settings::GTK_THEME)],
            Menu::Language => vec![prefs.read(settings::LANGUAGE)],
            Menu::Region => vec![prefs.read(settings::REGION)],
            Menu::Timezone => vec![prefs.read(settings::TIMEZONE)],
            Menu::Program | Menu::Shortcut | Menu::Framegen | Menu::OfflineGame => Vec::new(),
            Menu::FramegenFps => vec![prefs.read(settings::FRAMEGEN_FPS_KIND.key)],
            Menu::FramegenQuality => vec![prefs.read(settings::FRAMEGEN_QUALITY.key)],
            Menu::Output => vec![status.sound.output.clone()],
            Menu::Input => vec![status.sound.input.clone()],
            Menu::Profile(index) => display(index, "profile").into_iter().collect(),
            Menu::Mode(index) => display(index, "mode").into_iter().collect(),
        };
        let first = dropdown.first.min(matches.len().saturating_sub(1));
        for (line, &index) in matches
            .iter()
            .skip(first)
            .take(visible as usize)
            .enumerate()
        {
            let top = by + 62 + line as i32 * line_height;
            let area = (bx + 12, top, box_width - 24, line_height - 2);
            let act = Act::Pick(index);
            let chosen = current.contains(&dropdown.items[index].1);
            if chosen {
                view.canvas.selected(area, 8);
            } else if view.hover.as_ref() == Some(&act) {
                view.canvas.rounded(area, 8, soft());
            }
            let color = text();
            let mut left = area.0 + 14;
            if let Some(icon) = dropdown.icons.get(index) {
                let at = (area.0 + 10, area.1 + (line_height - 2 - 24) / 2);
                if let Some(pixmap) = view.icons.get(icon, 24) {
                    view.canvas.pixmap(pixmap, at);
                } else {
                    view.canvas.rounded((at.0, at.1, 24, 24), 7, soft());
                }
                left += 30;
            }
            view.write(
                &dropdown.items[index].0,
                left,
                area.1 + line_height / 2 + 4,
                area.0 + area.2 - 8,
                color,
            );
            view.hit(area, act);
        }
        if matches.is_empty() {
            view.write("Nothing found", bx + 26, by + 86, bx + box_width, dim());
        }
    }

    if prefs.dropdown.is_some() {
        view.order.retain(|(_, act)| matches!(act, Act::Pick(_)));
    }
    let focused = prefs
        .cursor
        .as_ref()
        .and_then(|cursor| view.order.iter().find(|(_, act)| act == cursor))
        .map(|(area, _)| *area);
    if let Some((x, y, w, h)) = focused {
        let color = text();
        view.canvas.rounded((x - 4, y - 4, w + 8, 2), 1, color);
        view.canvas.rounded((x - 4, y + h + 2, w + 8, 2), 1, color);
        view.canvas.rounded((x - 4, y - 4, 2, h + 8), 1, color);
        view.canvas.rounded((x + w + 2, y - 4, 2, h + 8), 1, color);
        if std::mem::take(&mut prefs.follow) && x > SIDE && prefs.dropdown.is_none() {
            let wanted = if y < TOP {
                prefs.scroll + y - TOP - 12
            } else if y + h > bottom {
                prefs.scroll + y + h - bottom + 12
            } else {
                prefs.scroll
            };
            if wanted.clamp(0, prefs.overflow) != prefs.scroll {
                prefs.scroll = wanted.clamp(0, prefs.overflow);
                prefs.revision += 1;
            }
        }
    }
    prefs.order = view.order.iter().map(|(_, act)| act.clone()).collect();

    Painted {
        canvas: view.canvas,
        hits: view.hits,
        tracks: view.tracks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_refresh_rate_of_a_mode() {
        let mode = |form: &str| i18n::fill(form, &["1366", "768", "60"]);
        let shown = format!("HDMI-A-1|{}", mode("{} × {} at {} Hz"));
        assert_eq!(refresh_of(&shown), Some(60.0));
        assert_eq!(refresh_of("none"), None);
    }

    #[test]
    fn every_page_has_an_icon() {
        for (name, icon) in PAGES {
            assert!(crate::shell::glyphs::exists(icon), "{name}");
        }
    }

    #[test]
    fn every_page_fits_the_sidebar_of_a_low_window() {
        let pages = SECTIONS.iter().map(|(_, pages)| pages.len()).sum::<usize>() as i32;
        for height in [440, 500, 600, 800] {
            let (header, step) = sidebar_rows(height);
            assert!(
                SEARCH + SECTIONS.len() as i32 * header + pages * step <= height,
                "{height}"
            );
        }
    }
}
