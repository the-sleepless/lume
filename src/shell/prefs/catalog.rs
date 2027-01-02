use super::*;

pub(super) fn choices(setting: &settings::Setting) -> Vec<(String, String)> {
    let options = setting.options.iter().enumerate();
    options
        .map(|(index, label)| (i18n::tr(label).to_string(), index.to_string()))
        .collect()
}

pub(super) fn programs() -> Vec<(String, String, String)> {
    apps::list()
        .iter()
        .filter(|app| !app.exec.is_empty())
        .map(|app| (app.name.clone(), app.exec.clone(), app.icon.clone()))
        .collect()
}

pub fn index_of(setting: &'static Setting) -> usize {
    settings::ALL
        .iter()
        .position(|other| std::ptr::eq(*other, setting))
        .unwrap_or(0)
}

/// Each setting has a single page; others may link to it.
pub(super) fn page_settings(page: usize) -> Vec<&'static Setting> {
    use settings::*;
    match page {
        page::APPEARANCE => vec![&STYLE, &THEME, &ACCENT, &HUE, &TEXT_SCALE],
        page::DESKTOP => vec![
            &WALLPAPER,
            &DESKTOP_ICONS,
            &ICON_SIZE,
            &MENU_SIZE,
            &MENU_VIEW,
            &MENU_PLACE,
            &MENU_NEW,
            &TRAY_NETWORK,
            &TRAY_BATTERY,
            &TRAY_CLIPBOARD,
            &TRAY_NOTIFICATIONS,
            &TRAY_VOLUME,
            &TRAY_POWER,
            &TRAY_MICROPHONE,
        ],
        page::SCREEN => vec![&SCALE, &NIGHT, &WARMTH, &settings::BRIGHTNESS],
        page::KEYBOARD => vec![&REPEAT_RATE, &REPEAT_DELAY, &SWITCH],
        page::MOUSE => vec![&SCROLL, &SPEED, &ACCEL, &LEFT_HANDED, &TAP, &CURSOR_SIZE],
        page::WINDOWS => vec![
            &FOCUS,
            &TITLE_DOUBLE,
            &DESKTOPS,
            &TILING_FEATURE,
            &TILING,
            &OVERVIEW,
        ],
        page::APPLICATIONS => vec![&TERMINAL],
        page::LAUNCHING => vec![&ACCESSIBLE],
        page::SOUND => vec![&SOUNDS],
        page::FRAMEGEN => vec![
            &FRAMEGEN,
            &FRAMEGEN_MODE,
            &FRAMEGEN_TARGET,
            &FRAMEGEN_LIMIT,
            &FRAMEGEN_LIMITED,
            &FRAMEGEN_EARLY,
            &FRAMEGEN_TIMES,
            &FRAMEGEN_QUALITY,
            &FRAMEGEN_QUEUE,
            &FRAMEGEN_VSYNC,
            &FRAMEGEN_FPS,
            &FRAMEGEN_FPS_KIND,
        ],
        page::NOTIFICATIONS => vec![
            &DISTURB,
            &DISTURB_FOR,
            &DISTURB_IN,
            &DISTURB_SCHEDULE,
            &DISTURB_FROM,
            &DISTURB_TO,
        ],
        page::UPDATES => vec![&UPDATES],
        page::DEVELOPMENT => vec![
            &DEVELOPMENT,
            &DEV_SERVER,
            &DEV_TIME,
            &DEV_INJECTION_TIME,
            &DEV_LOGS,
            &DEV_STATE,
            &DEV_SCREEN,
            &DEV_APPLICATIONS,
            &DEV_ELEMENTS,
            &DEV_INPUT,
            &DEV_FORCE_INPUT,
            &DEV_SETTINGS,
            &DEV_COMMANDS,
            &DEV_INJECTION,
            &DEV_ADMINISTRATOR,
            &DEV_ADMINISTRATOR_TIME,
        ],
        page::POWER => vec![&BLANK, &SUSPEND, &LOCK, &LOCK_SLEEP],
        page::LANGUAGE => vec![&CLOCK, &DATE],
        page::SCREENSHOT => vec![&SHOT_SAVE, &SHOT_COPY, &SHOT_DELAY, &HISTORY],
        page::EFFECTS => vec![&MOTION, &MOTION_SPEED, &ANIMATION, &BLUR, &GLASS, &SHADOWS],
        page::ACCESSIBILITY => vec![&CONTRAST],
        _ => Vec::new(),
    }
}

/// Some games only take a new pace well from the start.
pub(super) const RESTART: &str = "Applied to the open game. Restarting it gives a better result.";

pub(super) const FACE: &str = "face";

pub(super) fn page_texts(page: usize) -> &'static [&'static str] {
    match page {
        page::APPEARANCE => &[settings::ICON_THEME, settings::GTK_THEME],
        page::LAUNCHING => &[crate::services::launching::ASSISTED],
        page::MOUSE => &[settings::CURSOR_THEME],
        page::POWER => &[FACE],
        page::DESKTOP => &[settings::PICTURE],
        page::LANGUAGE => &[
            settings::LANGUAGE,
            settings::REGION,
            settings::TIMEZONE,
            settings::CUSTOM_DATE,
        ],
        _ => &[],
    }
}

pub(super) fn on_page(page: usize, key: &str) -> bool {
    page_settings(page).iter().any(|setting| setting.key == key)
        || page_texts(page).contains(&key)
        || match page {
            page::SCREEN => {
                key == "primary-monitor"
                    || ["mode-", "rotation-", "profile-"]
                        .iter()
                        .any(|prefix| key.starts_with(prefix))
            }
            page::KEYBOARD => key == settings::LAYOUTS,
            page::SHORTCUTS => {
                key.starts_with("shortcut-")
                    || key.starts_with(shortcuts::APP_PREFIX)
                    || key.starts_with(shortcuts::GLOBAL_PREFIX)
            }
            _ => false,
        }
}

/// What the Apply button of a page saves. A theme, picked in Appearance, also
/// changes settings that live elsewhere.
pub(super) fn applies(page: usize, key: &str) -> bool {
    on_page(page, key)
        || (page == page::APPEARANCE && themes::holds(key))
        // Its shortcut is also there.
        || (page == page::FRAMEGEN
            && shortcuts::index_of(shortcuts::Command::Framegen)
                .is_some_and(|index| key == shortcuts::key(index)))
}

pub(super) fn input_only(key: &str) -> bool {
    page_settings(page::KEYBOARD)
        .iter()
        .chain(&page_settings(page::MOUSE))
        .any(|setting| setting.key == key && key != settings::CURSOR_SIZE.key)
        || key == settings::LAYOUTS
        || key.starts_with("shortcut-")
        || key.starts_with(shortcuts::APP_PREFIX)
}

pub fn resettable(page: usize) -> bool {
    !page_settings(page).is_empty()
}
