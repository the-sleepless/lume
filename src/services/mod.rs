pub mod appearance;
pub mod apps;
pub mod attempts;
pub mod audio;
pub mod autoinject;
pub mod autostart;
pub mod cast_stream;
pub mod cleanup;
pub mod color;
pub mod crashes;
pub mod desktop;
pub mod development;
pub mod dirs;
pub mod disturb;
pub mod elements;
pub mod face;
pub mod filters;
pub mod global_shortcuts;
pub mod launchers;
pub mod launching;
pub mod logind;
pub mod media;
pub mod network;
pub mod notify;
pub mod panels;
pub mod picker;
pub mod priority;
pub mod process;
pub mod rules;
pub mod screencast;
pub mod settings;
pub mod shortcuts;
pub mod signals;
pub mod status;
pub mod sync;
pub mod system;
pub mod themes;
pub mod tray;
pub mod updates;
pub mod uri;
pub mod userdirs;
pub mod users;
pub mod voice;
pub mod widgets;

use crate::services::{
    apps::Installed, development::Development, elements::Elements,
    global_shortcuts::GlobalShortcuts, media::Media, notify::Notifications, screencast::Screencast,
    status::Monitor, tray::Tray, updates::Updates,
};

pub struct Services {
    pub notifications: Notifications,
    pub monitor: Monitor,
    pub tray: Tray,
    pub media: Media,
    pub installed: Installed,
    pub screencast: Screencast,
    pub global_shortcuts: GlobalShortcuts,
    pub updates: Updates,
    pub development: Development,
    pub elements: Elements,
}

impl Services {
    pub fn new() -> Self {
        let notifications = Notifications::start();
        crashes::start(notifications.poster());
        let screencast = Screencast::start(notifications.poster());
        Self {
            global_shortcuts: GlobalShortcuts::new(screencast.connection()),
            monitor: Monitor::start(notifications.poster()),
            development: Development::new(),
            elements: Elements::default(),
            updates: Updates::start(notifications.poster()),
            notifications,
            installed: Installed::new(),
            screencast,
            tray: Tray::start(),
            media: Media::start(),
        }
    }
}
