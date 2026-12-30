use super::*;

pub(super) fn layout_name(prefs: &Prefs, layout: &str, variant: &str) -> String {
    prefs
        .cache
        .layouts
        .iter()
        .find(|l| l.layout == layout && l.variant == variant)
        .map_or_else(|| format!("{layout} {variant}"), |l| l.name.clone())
}

pub(super) fn scale_row(prefs: &Prefs) -> Row {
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

pub(super) fn screen_rows(prefs: &Prefs, screen: &str) -> Vec<Row> {
    use settings::*;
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

pub(super) fn keyboard_rows(prefs: &Prefs) -> Vec<Row> {
    use settings::*;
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

pub(super) fn mouse_rows(prefs: &Prefs) -> Vec<Row> {
    use settings::*;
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

pub(super) fn sound_rows(prefs: &Prefs, status: &Status) -> Vec<Row> {
    use settings::*;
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

pub(super) fn power_rows(prefs: &Prefs, status: &Status) -> Vec<Row> {
    use settings::*;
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
