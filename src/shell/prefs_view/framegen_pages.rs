use super::*;

pub(super) fn framegen_rows(prefs: &Prefs, screen: &str) -> Vec<Row> {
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
            let remove = Control::Buttons(vec![("Remove".into(), act)]);
            list.push(app_row(&app, apps::name(&app), app.clone(), remove));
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
pub(super) fn refresh_of(screen: &str) -> Option<f64> {
    screen
        .rsplit(|c: char| !c.is_ascii_digit())
        .find(|number| !number.is_empty())?
        .parse()
        .ok()
        .filter(|&rate: &f64| rate > 0.0)
}
