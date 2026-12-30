use crate::shell::flyout::Kind;
use crate::shell::pointer::clickable;
use smithay::input::pointer::CursorIcon;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    time::Instant,
};

use crate::shell::theme::Sprite;
use smithay::{
    desktop::Window,
    utils::{Logical, Point, Rectangle},
};

use crate::core::xwayland::surface_of;
use crate::{
    core::render,
    services::apps,
    services::audio::{self, Action},
    services::launchers::{self, Origin},
    services::panels::SPACER,
    services::rules,
    services::settings,
    services::tray::{Command, Entry},
    shell::decor::title_and_app,
    shell::icons::Symbol,
    shell::launcher::Place,
    shell::prefs::page,
    shell::theme::{self, text},
    state::Lume,
};

const WIDTH: i32 = 276;
const ROW: i32 = 34;
const PADDING: i32 = 8;
const SEPARATOR: i32 = 13;
const LINE: i32 = 60;
const SOUND_HEAD: i32 = LINE * 2 + 6;
/// Where icons and labels start.
const ICON: i32 = 19;
const LABEL: i32 = 48;
const ENDS: [(&str, audio::Target); 2] = [
    ("Output", audio::Target::Speaker),
    ("Microphone", audio::Target::Microphone),
];

fn head(target: &Target) -> i32 {
    if matches!(target, Target::Volume(..)) {
        SOUND_HEAD
    } else {
        0
    }
}

fn mute_button(line: i32) -> (i32, i32, i32, i32) {
    (ICON - 6, 23 + line * LINE, 30, 30)
}

fn track(line: i32) -> (i32, i32, i32) {
    (LABEL + 8, 38 + line * LINE, WIDTH - LABEL - ICON - 16)
}

fn row_top(items: &[(Item, &'static str)], row: usize) -> i32 {
    let lines = items
        .windows(2)
        .take(row)
        .filter(|pair| pair[0].0.group() != pair[1].0.group())
        .count();
    row as i32 * ROW + lines as i32 * SEPARATOR
}

fn height(items: &[(Item, &'static str)]) -> i32 {
    row_top(items, items.len().saturating_sub(1)) + ROW + PADDING * 2
}

impl Item {
    fn group(self) -> u8 {
        match self {
            Item::Terminal
            | Item::Screenshot
            | Item::Files
            | Item::Overview
            | Item::Open
            | Item::NewWindow
            | Item::SoundSettings
            | Item::Tray(_) => 0,
            // The application's own, set apart right after opening it.
            Item::AppAction(_) => 1,
            Item::Minimize | Item::Maximize => 2,
            Item::SendNext | Item::SendPrevious | Item::MoveLeft | Item::MoveRight => 3,
            Item::Pin | Item::Unpin | Item::Favorite | Item::EditLauncher => 4,
            Item::RuleDesktop | Item::RuleMaximized | Item::RuleFloating | Item::RuleFramegen => 5,
            Item::NewLauncher => 6,
            Item::EditPanels
            | Item::ConfigureTray
            | Item::ClockTime
            | Item::ClockDate
            | Item::MenuView
            | Item::MenuSettings
            | Item::LargerIcons
            | Item::SmallerIcons
            | Item::ShowIcons
            | Item::HideIcons
            | Item::Wallpaper
            | Item::Display => 7,
            Item::Close
            | Item::CloseAll
            | Item::Remove
            | Item::RemoveWidget
            | Item::RestoreLauncher
            | Item::DeleteLauncher
            | Item::Trash => 8,
        }
    }

    /// What cannot be taken back.
    fn alarming(self) -> bool {
        matches!(self, Item::DeleteLauncher | Item::Trash)
    }

    fn icon(self) -> Symbol {
        Symbol::Own(match self {
            Item::Terminal => "terminal",
            Item::Screenshot => "capture",
            Item::SoundSettings | Item::ConfigureTray | Item::MenuSettings => "sliders",
            Item::MenuView => "apps",
            Item::Files => "folder",
            Item::LargerIcons => "zoom-in",
            Item::SmallerIcons => "zoom-out",
            Item::ShowIcons | Item::ClockTime | Item::ClockDate => "eye",
            Item::HideIcons => "eye-off",
            Item::NewWindow => "window-new",
            Item::Minimize => "minimize",
            Item::Maximize | Item::RuleMaximized => "maximize",
            Item::Favorite => "star",
            Item::Pin | Item::RuleDesktop => "pin",
            Item::Unpin => "unpin",
            Item::Open => "open",
            Item::MoveLeft | Item::SendPrevious => "arrow-left",
            Item::MoveRight | Item::SendNext => "arrow-right",
            Item::Remove => "minus",
            Item::EditPanels | Item::EditLauncher => "pencil",
            Item::Wallpaper => "image",
            Item::Display => "display",
            Item::NewLauncher => "plus",
            Item::RestoreLauncher => "undo",
            Item::DeleteLauncher | Item::Trash | Item::RemoveWidget => "trash",
            Item::Overview => "overview",
            Item::RuleFloating => "window",
            Item::RuleFramegen => "frames",
            Item::Close | Item::CloseAll => "close",
            Item::AppAction(_) => "open",
            Item::Tray(_) => return Symbol::Theme(String::new()),
        })
    }
}

#[derive(Clone, Copy)]
pub enum Item {
    Terminal,
    Screenshot,
    Files,
    LargerIcons,
    SmallerIcons,
    ShowIcons,
    HideIcons,
    NewWindow,
    Minimize,
    Maximize,
    Favorite,
    Pin,
    Unpin,
    Open,
    Close,
    CloseAll,
    MoveLeft,
    MoveRight,
    Remove,
    EditPanels,
    ConfigureTray,
    Wallpaper,
    Display,
    NewLauncher,
    EditLauncher,
    RestoreLauncher,
    DeleteLauncher,
    RemoveWidget,
    ClockTime,
    ClockDate,
    MenuView,
    MenuSettings,
    Trash,
    Tray(i32),
    /// An action the application declares in its desktop file, by its place.
    AppAction(usize),
    SoundSettings,
    Overview,
    SendNext,
    SendPrevious,
    RuleDesktop,
    RuleMaximized,
    RuleFloating,
    RuleFramegen,
}

#[derive(Clone)]
pub enum Target {
    Desktop,
    Window(Window),
    App(String),
    Item(u32, usize),
    Volume(u32, usize),
    Panel(u32),
    Widget(u32),
    Tray(String),
    File(PathBuf),
}

pub struct Context {
    target: Target,
    anchor: Point<i32, Logical>,
    /// The panel it belongs to, which stays while it is open.
    pub panel: Option<u32>,
    items: Vec<(Item, &'static str)>,
    custom: Vec<Entry>,
    /// What the items of the application's own actions do.
    actions: Actions,
    pub hover: Option<usize>,
    drag: Option<audio::Target>,
    opened: Instant,
}

/// The actions of one application, and the desktop file they belong to.
#[derive(Clone, Default)]
struct Actions {
    id: String,
    terminal: bool,
    list: Vec<apps::Action>,
}

fn launcher_items(id: &str) -> Vec<(Item, &'static str)> {
    let mut items = vec![
        (Item::EditLauncher, "Edit launcher"),
        (Item::NewLauncher, "New launcher"),
    ];
    items.extend(undo_item(launchers::origin(id)));
    items
}

fn undo_item(origin: Origin) -> Option<(Item, &'static str)> {
    match origin {
        Origin::Changed => Some((Item::RestoreLauncher, "Reset to original")),
        Origin::Created => Some((Item::DeleteLauncher, "Delete launcher")),
        Origin::Untouched => None,
    }
}

impl Lume {
    /// The application whose actions belong to what was clicked.
    fn actions_of(&self, target: &Target) -> Actions {
        let known = |id: String| {
            let app = self.shell.menu.app_of(id.trim_end_matches(".desktop"))?;
            Some(Actions {
                id: app.id.clone(),
                terminal: app.terminal,
                list: app.actions.clone(),
            })
        };
        let found = match target {
            Target::App(id) => known(id.clone()),
            Target::Item(panel, index) | Target::Volume(panel, index) => self
                .shell
                .panels
                .get(*panel)
                .and_then(|spec| spec.items.get(*index))
                .and_then(|item| self.app_of_item(item))
                .and_then(known),
            Target::Window(window) => known(title_and_app(window).1),
            Target::File(path) => apps::read(path).map(|app| Actions {
                id: path
                    .file_name()
                    .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
                terminal: app.terminal,
                list: app.actions,
            }),
            _ => None,
        };
        found.unwrap_or_default()
    }

    fn window_items(&self, window: &Window) -> Vec<(Item, &'static str)> {
        let Some(surface) = surface_of(window) else {
            return Vec::new();
        };
        let (_, app_id) = title_and_app(window);
        let minimized = self.windows.minimized.iter().any(|(w, ..)| w == window);
        let mut items = Vec::new();
        let favorite = self.shell.menu.favorite_state(&app_id);
        if favorite.is_some() {
            items.push((Item::NewWindow, "New window"));
        }
        items.push((
            Item::Minimize,
            if minimized { "Restore" } else { "Minimize" },
        ));
        if !minimized {
            items.push((
                Item::Maximize,
                if self.is_maximized(&surface) {
                    "Restore size"
                } else {
                    "Maximize"
                },
            ));
        }
        if self.desktop_count() > 1 {
            items.push((Item::SendNext, "To next desktop"));
            items.push((Item::SendPrevious, "To previous desktop"));
        }
        if let Some(favorite) = favorite {
            items.push((
                Item::Favorite,
                if favorite {
                    "Remove from favorites"
                } else {
                    "Add to favorites"
                },
            ));
        }
        if let Some(id) = self.shell.menu.id_for(&app_id) {
            items.push(self.pin_entry(&id));
        }
        if !app_id.is_empty() {
            let rule = rules::get(&app_id);
            let desktop = if rule.desktop.is_some() {
                "Forget this app's desktop"
            } else {
                "Always open on this desktop"
            };
            let maximized = if rule.maximized {
                "Stop opening maximized"
            } else {
                "Always open maximized"
            };
            let floating = if rule.floating {
                "Allow tiling this app"
            } else {
                "Never tile this app"
            };
            if self.desktop_count() > 1 {
                items.push((Item::RuleDesktop, desktop));
            }
            items.push((Item::RuleMaximized, maximized));
            if settings::TILING_FEATURE.get() == 1 {
                items.push((Item::RuleFloating, floating));
            }
            if settings::FRAMEGEN.get() == 1 {
                let framegen = if self.framegen_marked(&app_id) {
                    "Stop generating frames"
                } else {
                    "Generate frames for this app"
                };
                items.push((Item::RuleFramegen, framegen));
            }
        }
        items.push((Item::Close, "Close"));
        if self.group_of(window).len() > 1 {
            items.push((Item::CloseAll, "Close all windows"));
        }
        items
    }

    fn pin_entry(&self, id: &str) -> (Item, &'static str) {
        if self.pinned_as(id).is_some() {
            (Item::Unpin, "Unpin from panel")
        } else {
            (Item::Pin, "Pin to panel")
        }
    }

    fn app_items(&self, id: &str) -> Vec<(Item, &'static str)> {
        let mut items = vec![(Item::Open, "Open"), self.pin_entry(id)];
        // Settings and Screenshot are part of Lume, with no file to edit.
        if !apps::own(id) {
            items.extend(launcher_items(id));
        }
        if let Some(favorite) = self
            .shell
            .menu
            .favorite_state(id.trim_end_matches(".desktop"))
        {
            items.push((
                Item::Favorite,
                if favorite {
                    "Remove from favorites"
                } else {
                    "Add to favorites"
                },
            ));
        }
        items
    }

    fn file_items(&self, path: &PathBuf) -> Vec<(Item, &'static str)> {
        let mut items = vec![(Item::Open, "Open"), (Item::Files, "Show in files")];
        let launcher = self
            .shell
            .desktop
            .entries
            .iter()
            .any(|entry| &entry.path == path && entry.exec.is_some());
        if launcher && apps::read(path).is_some() {
            items.push((Item::EditLauncher, "Edit launcher"));
            items.extend(undo_item(launchers::file_origin(path)));
        }
        items.push((Item::Trash, "Move to trash"));
        items
    }

    fn desktop_items(&self) -> Vec<(Item, &'static str)> {
        let mut items = vec![
            (Item::Terminal, "Terminal"),
            (Item::Files, "Open desktop folder"),
            (Item::Overview, "Overview"),
            (Item::NewLauncher, "New launcher"),
            (Item::Screenshot, "Take a screenshot"),
        ];
        if settings::DESKTOP_ICONS.get() == 1 {
            let size = &settings::ICON_SIZE;
            if size.get() < size.max {
                items.push((Item::LargerIcons, "Larger icons"));
            }
            if size.get() > size.min {
                items.push((Item::SmallerIcons, "Smaller icons"));
            }
            items.push((Item::HideIcons, "Hide desktop icons"));
        } else {
            items.push((Item::ShowIcons, "Show desktop icons"));
        }
        items.push((Item::Wallpaper, "Change wallpaper"));
        items.push((Item::Display, "Display settings"));
        items
    }

    fn item_items(&self, panel: u32, index: usize) -> Vec<(Item, &'static str)> {
        let Some(spec) = self.shell.panels.get(panel) else {
            return Vec::new();
        };
        let Some(id) = spec.items.get(index) else {
            return Vec::new();
        };
        let app = self
            .app_of_item(id)
            .and_then(|app| self.shell.menu.id_for(&app));
        let mut items = app.map_or_else(Vec::new, |app| self.app_items(&app));
        let windows = self.windows_of_item(id).len();
        if windows > 0 {
            // Opening Settings again only brings its window forward.
            if id != "settings"
                && id != apps::SETTINGS_APP
                && let Some(open) = items
                    .iter_mut()
                    .find(|(item, _)| matches!(item, Item::Open))
            {
                *open = (Item::NewWindow, "New window");
            }
            items.push(if windows > 1 {
                (Item::CloseAll, "Close all windows")
            } else {
                (Item::Close, "Close")
            });
        }
        // Arranging the panel belongs to edit mode.
        let editing = self.editing().is_some();
        if editing && id != SPACER {
            let (back, forward) = if spec.vertical() {
                ("Move up", "Move down")
            } else {
                ("Move left", "Move right")
            };
            if index > 0 {
                items.push((Item::MoveLeft, back));
            }
            if index + 1 < spec.items.len() {
                items.push((Item::MoveRight, forward));
            }
        }
        if id == "menu" {
            let other = if settings::MENU_VIEW.get() == 0 {
                "Show applications as a grid"
            } else {
                "Show applications as a list"
            };
            items.push((Item::MenuView, other));
            items.push((Item::MenuSettings, "Configure application menu"));
        }
        if id == "tray" {
            items.push((Item::ConfigureTray, "Configure system tray"));
        }
        if editing {
            items.push((Item::Remove, "Remove from panel"));
            items.push((Item::EditPanels, "Edit this panel"));
        }
        items
    }

    /// Closes the menu of a window that is gone.
    pub fn forget_context(&mut self, gone: &Window) {
        if let Some(Target::Window(window)) = self.shell.context.as_ref().map(|c| &c.target)
            && window == gone
        {
            self.shell.context = None;
        }
    }

    pub fn open_tray_menu(
        &mut self,
        key: String,
        entries: Vec<Entry>,
        panel: u32,
        point: Point<i32, Logical>,
    ) {
        let size = (WIDTH, entries.len() as i32 * ROW + PADDING * 2).into();
        let anchor = self.beside(Some(panel), Some(point), size);
        self.shell.menu.open = false;
        self.shell.context = Some(Context {
            target: Target::Tray(key),
            anchor,
            panel: Some(panel),
            items: entries.iter().map(|e| (Item::Tray(e.id), "")).collect(),
            custom: entries,
            actions: Actions::default(),
            hover: None,
            drag: None,
            opened: Instant::now(),
        });
    }

    pub fn open_context_beside(&mut self, target: Target, panel: u32, point: Point<i32, Logical>) {
        self.open_context(target, point, false);
        let Some(area) = self.context_area() else {
            return;
        };
        let location = self.beside(Some(panel), Some(point), area.size);
        if let Some(context) = &mut self.shell.context {
            context.anchor = location;
            context.panel = Some(panel);
        }
    }

    pub fn open_context(&mut self, target: Target, at: Point<i32, Logical>, above: bool) {
        let items = match &target {
            Target::Window(window) => self.window_items(window),
            Target::App(id) => self.app_items(id),
            Target::Item(panel, index) => self.item_items(*panel, *index),
            Target::Tray(_) => Vec::new(),
            Target::Volume(panel, index) => {
                let mut items = vec![(Item::SoundSettings, "Sound settings")];
                items.extend(self.item_items(*panel, *index));
                items
            }
            Target::File(path) => self.file_items(path),
            Target::Widget(id) => self.widget_items(*id),
            Target::Panel(_) => vec![
                (Item::EditPanels, "Edit this panel"),
                (Item::NewLauncher, "New launcher"),
            ],
            Target::Desktop => self.desktop_items(),
        };
        let mut items = items;
        let actions = self.actions_of(&target);
        items.extend((0..actions.list.len()).map(|at| (Item::AppAction(at), "")));
        if settings::OVERVIEW.get() == 0 {
            items.retain(|(item, _)| !matches!(item, Item::Overview));
        }
        if items.is_empty() {
            return;
        }
        items.sort_by_key(|(item, _)| item.group());
        let height = height(&items) + head(&target);
        let mut anchor = if above {
            Point::from((at.x - WIDTH / 2, at.y - height))
        } else {
            at
        };
        if let Some(screen) = self.output_at(at) {
            let (start, size) = (screen.loc, screen.size);
            anchor.x = anchor.x.min(start.x + size.w - WIDTH - 4).max(start.x + 4);
            anchor.y = anchor.y.min(start.y + size.h - height - 4).max(start.y + 4);
        }
        self.shell.menu.open = false;
        self.shell.context = Some(Context {
            target,
            anchor,
            panel: None,
            items,
            custom: Vec::new(),
            actions,
            hover: None,
            drag: None,
            opened: Instant::now(),
        });
    }

    pub fn context_area(&self) -> Option<Rectangle<i32, Logical>> {
        self.shell.context.as_ref().map(|context| {
            let tall = height(&context.items) + head(&context.target);
            Rectangle::new(context.anchor, (WIDTH, tall).into())
        })
    }

    pub fn context_row(&self, position: Point<f64, Logical>) -> Option<usize> {
        let area = self.context_area()?;
        if !area.to_f64().contains(position) {
            return None;
        }
        let context = self.shell.context.as_ref()?;
        let items = &context.items;
        let offset = position.y as i32 - area.loc.y - PADDING - head(&context.target);
        (0..items.len()).find(|&row| {
            let top = row_top(items, row);
            offset >= top && offset < top + ROW
        })
    }

    pub fn context_cursor(&self, position: Point<f64, Logical>) -> Option<CursorIcon> {
        let area = self.context_area()?;
        if !area.to_f64().contains(position) {
            return None;
        }
        let local = position.to_i32_floor::<i32>() - area.loc - Point::from((0, PADDING));
        let context = self.shell.context.as_ref()?;
        let knob = local.y < head(&context.target)
            && (0..ENDS.len() as i32).any(|line| {
                let (x, y, width, height) = mute_button(line);
                let (start, middle, length) = track(line);
                Rectangle::new((x, y).into(), (width, height).into()).contains(local)
                    || (local.y - middle).abs() <= 16
                        && local.x >= start - 10
                        && local.x <= start + length + 10
            });
        Some(clickable(knob || self.context_row(position).is_some()))
    }

    fn click_sound_head(&mut self, position: Point<f64, Logical>) -> bool {
        let Some(area) = self.context_area() else {
            return false;
        };
        let local = position.to_i32_floor::<i32>() - area.loc - Point::from((0, PADDING));
        let Some(context) = &mut self.shell.context else {
            return false;
        };
        if local.y >= head(&context.target) {
            return false;
        }
        for (line, (_, target)) in ENDS.into_iter().enumerate() {
            let (x, y, width, height) = mute_button(line as i32);
            let (start, middle, length) = track(line as i32);
            if Rectangle::new((x, y).into(), (width, height).into()).contains(local) {
                audio::set(Action::ToggleMute(target));
            } else if (local.y - middle).abs() <= 16
                && local.x >= start - 10
                && local.x <= start + length + 10
            {
                context.drag = Some(target);
            }
        }
        self.drag_context(position);
        true
    }

    pub fn drag_context(&mut self, position: Point<f64, Logical>) {
        let Some(area) = self.context_area() else {
            return;
        };
        let Some(target) = self.shell.context.as_ref().and_then(|context| context.drag) else {
            return;
        };
        let (start, _, length) = track(0);
        let fraction = (position.x - (area.loc.x + start) as f64) / length as f64;
        let volume = (fraction.clamp(0.0, 1.0) * audio::LOUDEST as f64).round() as u32;
        if audio::read()
            .0
            .level(target)
            .is_some_and(|level| level.volume != volume)
        {
            audio::set(Action::Volume(target, volume));
        }
    }

    pub fn end_context_drag(&mut self) {
        if let Some(context) = &mut self.shell.context {
            context.drag = None;
        }
    }

    pub fn click_context(&mut self, position: Point<f64, Logical>) {
        if self.click_sound_head(position) {
            return;
        }
        let Some(row) = self.context_row(position) else {
            return;
        };
        let Some(context) = self.shell.context.take() else {
            return;
        };
        let mut context = context;
        if let Target::Volume(panel, index) = context.target {
            context.target = Target::Item(panel, index);
        }
        let item = context.items[row].0;
        if let Item::AppAction(at) = item {
            if let Some(action) = context.actions.list.get(at) {
                let Actions { id, terminal, .. } = &context.actions;
                self.launch_exec(id, &action.exec, *terminal);
            }
            return;
        }
        match item {
            Item::Terminal => {
                if let Err(error) = self.spawn_terminal() {
                    eprintln!("failed to open the terminal: {error}");
                }
            }
            Item::Files => self.open_desktop_folder(),
            Item::SoundSettings => self.open_page(page::SOUND),
            Item::Overview => self.toggle_overview(),
            Item::Screenshot => self.request_screenshot(),
            Item::ShowIcons => self.show_desktop_icons(true),
            Item::HideIcons => self.show_desktop_icons(false),
            Item::LargerIcons | Item::SmallerIcons => {
                let size = settings::ICON_SIZE.get();
                let larger = matches!(item, Item::LargerIcons);
                settings::ICON_SIZE.set(if larger {
                    size + 1
                } else {
                    size.saturating_sub(1)
                });
                self.persist();
            }
            Item::Wallpaper => self.open_page(page::DESKTOP),
            Item::Display => self.open_page(page::SCREEN),
            Item::MenuSettings => {
                self.toggle_flyout(Kind::MenuOptions, None);
                return;
            }
            Item::MenuView => {
                settings::MENU_VIEW.set(1 - settings::MENU_VIEW.get());
                if let Err(error) = settings::save() {
                    eprintln!("menu: could not save: {error}");
                }
            }
            Item::ConfigureTray => {
                if let Target::Item(panel, _) | Target::Volume(panel, _) = context.target {
                    self.toggle_flyout(Kind::Tray, Some(panel));
                }
                return;
            }
            Item::EditPanels => {
                let panel = match context.target {
                    Target::Item(panel, _) | Target::Panel(panel) => Some(panel),
                    _ => None,
                };
                self.open_edit(panel);
                return;
            }
            Item::NewLauncher => {
                let place = match context.target {
                    Target::Panel(panel) | Target::Item(panel, _) => Place::Panel(panel),
                    Target::Desktop => Place::Desktop,
                    _ => Place::Menu,
                };
                self.new_launcher(place);
            }
            _ => {}
        }
        match context.target {
            Target::Desktop => {}
            Target::File(path) => match item {
                Item::Open => self.open_desktop_path(&path),
                Item::Trash => self.trash_selected(),
                Item::EditLauncher => self.edit_desktop_launcher(&path),
                Item::RestoreLauncher | Item::DeleteLauncher => {
                    self.restore_desktop_launcher(&path);
                }
                _ => {}
            },
            Target::Tray(key) => {
                if let Item::Tray(id) = item {
                    self.services.tray.send(Command::Click(key, id));
                }
            }
            Target::Widget(id) => match item {
                Item::RemoveWidget => self.remove_widget(id),
                Item::ClockTime => self.toggle_clock(id, true),
                Item::ClockDate => self.toggle_clock(id, false),
                _ => {}
            },
            Target::Panel(_) | Target::Volume(..) => {}
            Target::Item(panel, index) => {
                let app = self
                    .shell
                    .panels
                    .get(panel)
                    .and_then(|spec| spec.items.get(index))
                    .cloned()
                    .unwrap_or_default();
                match item {
                    Item::MoveLeft => self.move_item(panel, index, -1),
                    Item::MoveRight => self.move_item(panel, index, 1),
                    Item::Remove => self.remove_item(panel, index),
                    Item::Close | Item::CloseAll => {
                        for window in self.windows_of_item(&app) {
                            self.begin_close(window);
                        }
                    }
                    _ => {
                        let id = self
                            .app_of_item(&app)
                            .and_then(|app| self.shell.menu.id_for(&app))
                            .unwrap_or(app);
                        self.click_app_item(item, &id);
                    }
                }
            }
            Target::Window(window) => self.click_window_item(item, window),
            Target::App(id) => self.click_app_item(item, &id),
        }
    }

    fn click_app_item(&mut self, item: Item, id: &str) {
        let app_id = id.trim_end_matches(".desktop");
        match item {
            Item::Open | Item::NewWindow => self.launch_app(app_id),
            Item::Pin => self.pin(id),
            Item::Unpin => self.unpin(id),
            Item::Favorite => self.shell.menu.toggle_favorite(app_id),
            Item::EditLauncher => self.edit_launcher(id),
            Item::RestoreLauncher | Item::DeleteLauncher => self.restore_launcher(id),
            _ => {}
        }
    }

    fn click_window_item(&mut self, item: Item, window: Window) {
        match item {
            Item::NewWindow => {
                let (_, app_id) = title_and_app(&window);
                self.launch_app(&app_id);
            }
            Item::Minimize => {
                if self.windows.minimized.iter().any(|(w, ..)| w == &window) {
                    self.activate(window);
                } else {
                    if let Some(surface) = surface_of(&window) {
                        self.minimize(&surface);
                    }
                }
            }
            Item::Maximize => self.toggle_maximize(&window),
            Item::SendNext | Item::SendPrevious => {
                let count = self.desktop_count();
                let step = if matches!(item, Item::SendNext) {
                    1
                } else {
                    count - 1
                };
                let target = (self.desktop_of(&window) + step) % count;
                self.send_to_desktop(&window, target);
            }
            Item::Favorite => {
                let (_, app_id) = title_and_app(&window);
                self.shell.menu.toggle_favorite(&app_id);
            }
            Item::Pin | Item::Unpin => {
                let (_, app_id) = title_and_app(&window);
                if let Some(id) = self.shell.menu.id_for(&app_id) {
                    if matches!(item, Item::Pin) {
                        self.pin(&id);
                    } else {
                        self.unpin(&id);
                    }
                }
            }
            Item::RuleDesktop | Item::RuleMaximized | Item::RuleFloating | Item::RuleFramegen => {
                let (_, app_id) = title_and_app(&window);
                if matches!(item, Item::RuleFramegen) {
                    self.framegen_mark(&app_id, !self.framegen_marked(&app_id));
                    return;
                }
                let mut rule = rules::get(&app_id);
                match item {
                    Item::RuleDesktop => {
                        rule.desktop = match rule.desktop {
                            Some(_) => None,
                            None => Some(self.desktop_of(&window)),
                        };
                    }
                    Item::RuleMaximized => rule.maximized = !rule.maximized,
                    _ => rule.floating = !rule.floating,
                }
                rules::set(&app_id, &rule);
                self.windows.layout.clear();
            }
            Item::Close => self.begin_close(window),
            Item::CloseAll => {
                for window in self.group_of(&window) {
                    self.begin_close(window);
                }
            }
            _ => {}
        }
    }

    pub fn context_layers(&mut self) -> Vec<(Sprite, Point<i32, Logical>, f32)> {
        let Some(context) = &self.shell.context else {
            return Vec::new();
        };
        let (items, hover, anchor) = (context.items.clone(), context.hover, context.anchor);
        let extra = head(&context.target);
        let drag = context.drag;
        let custom = context.custom.clone();
        let alpha = render::ease(context.opened.elapsed().as_secs_f32() / 0.14);
        let height = height(&items) - PADDING * 2;
        let tops: Vec<i32> = (0..items.len()).map(|row| row_top(&items, row)).collect();
        let alarming: Vec<bool> = items.iter().map(|(item, _)| item.alarming()).collect();
        // Names from desktop files are already in the user's language.
        let own: Vec<bool> = items
            .iter()
            .map(|(item, _)| matches!(item, Item::AppAction(_)))
            .collect();
        let actions = context.actions.clone();
        let labels: Vec<&str> = if custom.is_empty() {
            items
                .iter()
                .map(|(item, label)| match item {
                    Item::AppAction(at) => actions.list.get(*at).map_or("", |a| a.name.as_str()),
                    _ => label,
                })
                .collect()
        } else {
            custom.iter().map(|entry| entry.label.as_str()).collect()
        };
        let mut pictures = DefaultHasher::new();
        for entry in &custom {
            entry.icon_name.hash(&mut pictures);
            entry.pixels.as_ref().map(|p| &p.data).hash(&mut pictures);
        }

        let symbols: Vec<Symbol> = if custom.is_empty() {
            items.iter().map(|(item, _)| item.icon()).collect()
        } else {
            custom
                .iter()
                .map(|entry| Symbol::Theme(entry.icon_name.clone()))
                .collect()
        };
        let list = self.shell.art.cached(
            format!("context-{}-{}", labels.join("|"), pictures.finish()),
            (WIDTH, height),
            |canvas, font, icons| {
                let mut pictured = false;
                for (row, symbol) in symbols.iter().enumerate() {
                    let top = tops[row];
                    if row > 0 && top - tops[row - 1] > ROW {
                        canvas.divider(ICON, top - SEPARATOR / 2 - 1, WIDTH - ICON * 2);
                    }
                    let at = (ICON, top + (ROW - 18) / 2);
                    if let Some(pixels) = custom.get(row).and_then(|e| e.pixels.as_ref()) {
                        let size = (pixels.width, pixels.height);
                        canvas.image(&pixels.data, size, (at.0, at.1, 18, 18));
                        pictured = true;
                    } else {
                        let color = if alarming[row] {
                            theme::alarm()
                        } else {
                            theme::dim()
                        };
                        pictured |= canvas.symbol(icons, symbol, at, 18, color);
                    }
                }
                if let Some(font) = font {
                    let left = if pictured { LABEL } else { ICON };
                    for (row, label) in labels.iter().enumerate() {
                        let color = if alarming[row] {
                            theme::alarm()
                        } else {
                            text()
                        };
                        let at = (left, tops[row] + ROW / 2 + 5);
                        if own.get(row) == Some(&true) {
                            canvas.raw(font, label, at, WIDTH - 12, color);
                        } else {
                            canvas.text(font, label, at, WIDTH - 12, color);
                        }
                    }
                }
            },
        );
        let mut layers = vec![(list, anchor + Point::from((0, PADDING + extra)), alpha)];
        if extra > 0 {
            let sound = audio::read().0;
            let levels = ENDS.map(|(_, target)| sound.level(target));
            let pointer = self
                .seat
                .get_pointer()
                .map(|pointer| pointer.current_location().to_i32_floor::<i32>() - anchor)
                .unwrap_or_default();
            let over = (0..ENDS.len()).find(|line| {
                let (x, y, width, height) = mute_button(*line as i32);
                Rectangle::<i32, Logical>::new((x, y + PADDING).into(), (width, height).into())
                    .contains(pointer)
            });
            let key = format!("context-sound-{levels:?}-{drag:?}-{over:?}");
            let buffer = self
                .shell
                .art
                .cached(key, (WIDTH, extra), |canvas, font, _| {
                    for (line, (name, target)) in ENDS.into_iter().enumerate() {
                        let button = mute_button(line as i32);
                        let (x, y, ..) = button;
                        let level = levels[line];
                        let muted = level.is_none_or(|level| level.muted);
                        let icon = match (target, muted) {
                            (audio::Target::Microphone, false) => "mic",
                            (audio::Target::Microphone, true) => "mic-off",
                            (_, true) => "mute",
                            (_, false) => "volume",
                        };
                        if over == Some(line) {
                            canvas.rounded(button, 8, theme::soft());
                        }
                        canvas.glyph(icon, (x + 6, y + 6), 18, text());
                        let (start, middle, length) = track(line as i32);
                        let volume = level.map_or(0, |level| level.volume);
                        let hot = drag == Some(target);
                        canvas.slider((start, middle, length), volume as f32 / 100.0, hot, !muted);
                        if let Some(font) = font {
                            let value = match level {
                                None => "Not found".to_string(),
                                Some(level) if level.muted => "Muted".to_string(),
                                Some(level) => format!("{}%", level.volume),
                            };
                            let at = WIDTH - ICON - theme::text_width(Some(font), &value);
                            canvas.text(&font.strong(), name, (ICON, y - 8), at - 8, text());
                            canvas.text(font, &value, (at, y - 8), WIDTH, theme::dim());
                        }
                    }
                    canvas.divider(ICON, extra - SEPARATOR / 2, WIDTH - ICON * 2);
                });
            layers.push((buffer, anchor + Point::from((0, PADDING)), alpha));
        }
        if let Some(row) = hover {
            let size = (WIDTH - PADDING * 2, ROW);
            let pill = self
                .shell
                .art
                .cached("context-pill".into(), size, |canvas, _, _| {
                    canvas.rounded((0, 0, size.0, size.1), 8, theme::soft());
                });
            let offset = Point::from((PADDING, PADDING + extra + row_top(&items, row)));
            layers.push((pill, anchor + offset, alpha));
        }
        layers
    }
}
