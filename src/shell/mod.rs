pub mod annotate;
pub mod confirm;
pub mod context;
pub mod decor;
pub mod desktop;
pub mod development;
pub mod drop;
pub mod edit;
pub mod flyout;
pub mod font;
pub mod glyphs;
pub mod icons;
pub mod input;
pub mod launcher;
pub mod lock;
pub mod menu;
pub mod menu_options;
pub mod music;
pub mod overview;
pub mod panels;
pub mod paper;
pub mod pointer;
pub mod popups;
pub mod prefs;
pub mod prefs_view;
pub mod preview;
pub mod screenshot;
pub mod settings_window;
pub mod shadow;
pub mod share;
pub mod shot_filter;
pub mod slides;
pub mod splash;
pub mod switcher;
pub mod theme;
pub mod wallpaper;
pub mod welcome;
pub mod widgets;

use std::collections::HashMap;

use smithay::{
    backend::renderer::element::Id,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point},
};

use crate::core::render::{Backdrop, Sheets};
use crate::shell::desktop::Desktop;
use crate::shell::{
    context::Context, decor::Button, flyout::Flyout, lock::Lock, menu::Menu, panels::Panels,
    theme::Art, widgets::Widgets,
};

pub struct Shell {
    pub flyout: Option<Flyout>,
    pub settings: Option<settings_window::SettingsWindow>,
    pub confirm: Option<confirm::Confirm>,
    pub confirm_at: Point<i32, Logical>,
    pub casts: Vec<share::Cast>,
    pub popup_at: Point<i32, Logical>,
    pub switcher: Option<switcher::Switcher>,
    pub screenshot: screenshot::Screenshot,
    pub panels: Panels,
    pub widgets: Widgets,
    pub desktop: Desktop,
    pub overview: overview::Overview,
    pub edit: Option<edit::Mode>,
    pub editor: Option<launcher::Editor>,
    pub drops: drop::Drops,
    pub menu: Menu,
    pub context: Option<Context>,
    pub glass_ids: HashMap<String, Id>,
    pub sheets: Sheets,
    pub backdrops: HashMap<(i32, i32), Backdrop>,
    pub art: Art,
    pub wallpapers: wallpaper::Wallpapers,
    pub screenshot_png: Option<std::sync::mpsc::Receiver<std::sync::Arc<[u8]>>>,
    pub lock: Option<Lock>,
    pub splash: Option<splash::Splash>,
    pub paste: Option<smithay::utils::Point<i32, smithay::utils::Logical>>,
    pub pointer: pointer::Pointer,
    pub button_hover: Option<(WlSurface, Button)>,
    pub button_lifts: Vec<(WlSurface, Button, f32)>,
}

impl Shell {
    pub fn new() -> Self {
        Self {
            flyout: None,
            confirm_at: Point::default(),
            casts: Vec::new(),
            popup_at: Point::default(),
            settings: None,
            confirm: None,
            splash: None,
            switcher: None,
            screenshot: Default::default(),
            panels: Panels::new(),
            widgets: Widgets::new(),
            desktop: Desktop::new(),
            overview: Default::default(),
            edit: None,
            editor: None,
            drops: drop::Drops::new(),
            menu: Menu::new(),
            context: None,
            glass_ids: HashMap::new(),
            sheets: Sheets::default(),
            backdrops: HashMap::new(),
            art: Art::new(),
            wallpapers: wallpaper::Wallpapers::new(),
            screenshot_png: None,
            lock: None,
            paste: None,
            pointer: Default::default(),
            button_hover: None,
            button_lifts: Vec::new(),
        }
    }
}
