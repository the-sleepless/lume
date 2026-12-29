//! What assistants can do once `core::development` let a request through. What
//! is slow runs in a thread, which answers by itself.

use std::{
    process::{Command, Stdio},
    thread,
    time::Duration,
};

use image::{RgbaImage, imageops};
use serde_json::{Value, json};
use smithay::{
    backend::renderer::gles::GlesRenderer,
    desktop::Window,
    reexports::wayland_server::Resource,
    utils::{IsAlive, Logical, Physical, Point, Rectangle, Size},
};

use crate::{
    core::{
        hands::{self, Step},
        render::{self, Programs},
        wake::wake,
        xwayland::{surface_of, unmanaged},
    },
    crash,
    services::{
        apps,
        development::{self, Event, Request},
        elements::{self, Elements, Place, Search},
        settings,
        status::Status,
    },
    shell::{confirm::risky, decor::title_and_app, prefs::page, share},
    state::Lume,
};

/// Windows that ask for passwords, by a part of their name or program.
pub const SECRET: [&str; 8] = [
    "polkit",
    "kwallet",
    "askpass",
    "pinentry",
    "gcr-prompter",
    "keyring",
    "keepass",
    "bitwarden",
];
const WIDTH: u32 = 1000;
const WIDEST: u32 = 2000;
/// An application may take this long to show its window.
const OPENING: Duration = Duration::from_secs(8);
const LINES: u64 = 40;
const MOST_LINES: u64 = 400;

/// Numbers that stay with a window while it lives.
#[derive(Default)]
pub struct Known {
    windows: Vec<(u32, Window)>,
    last: u32,
}

impl Known {
    pub fn id(&mut self, window: &Window) -> u32 {
        self.windows.retain(|(_, known)| known.alive());
        if let Some((id, _)) = self.windows.iter().find(|(_, known)| known == window) {
            return *id;
        }
        self.last += 1;
        self.windows.push((self.last, window.clone()));
        self.last
    }

    pub fn window(&self, id: u64) -> Option<Window> {
        let known = self
            .windows
            .iter()
            .find(|(known, _)| u64::from(*known) == id);
        known
            .map(|(_, window)| window.clone())
            .filter(IsAlive::alive)
    }
}

enum Subject {
    Monitor(Rectangle<i32, Logical>),
    Window(Window),
}

/// A picture to take when the next frame is drawn, where the renderer is.
pub struct Shot {
    request: Request,
    subject: Subject,
    area: Option<Rectangle<i32, Logical>>,
    width: u32,
    /// The window in front, when it is what was asked for.
    front: Option<u32>,
}

fn place(area: Rectangle<i32, Logical>) -> Value {
    json!([area.loc.x, area.loc.y, area.size.w, area.size.h])
}

/// `[x, y, width, height]`, if it is one.
fn area_in(value: &Value) -> Option<Rectangle<i32, Logical>> {
    let numbers: Vec<i32> = value
        .as_array()?
        .iter()
        .map(|number| {
            number
                .as_i64()
                .and_then(|number| i32::try_from(number).ok())
        })
        .collect::<Option<_>>()?;
    let &[x, y, w, h] = numbers.as_slice() else {
        return None;
    };
    (w > 0 && h > 0).then(|| Rectangle::new((x, y).into(), (w, h).into()))
}

impl Lume {
    pub fn pid_of(&self, window: &Window) -> Option<i32> {
        if let Some(surface) = window.x11_surface() {
            return surface.pid().and_then(|pid| i32::try_from(pid).ok());
        }
        let client = surface_of(window)?.client()?;
        let credentials = client.get_credentials(&self.display_handle).ok()?;
        Some(credentials.pid)
    }

    /// What an assistant must neither see nor touch, if it is in sight.
    pub fn private_in_sight(&self) -> Option<&'static str> {
        if self.shell.lock.is_some() {
            return Some("the session is locked");
        }
        if self.shell.confirm.is_some() {
            return Some("a question of the desktop is open, and only the user answers it");
        }
        let on_page = self
            .shell
            .settings
            .as_ref()
            .is_some_and(|window| window.prefs.page == page::DEVELOPMENT);
        if on_page {
            return Some("Settings > Developer is open. Ask the user to leave that page");
        }
        self.windows
            .open
            .iter()
            .any(|window| self.secret(window))
            .then_some("a window for passwords is open. Ask the user to finish there")
    }

    fn secret(&self, window: &Window) -> bool {
        let program = self
            .pid_of(window)
            .and_then(|pid| std::fs::read_to_string(format!("/proc/{pid}/comm")).ok())
            .unwrap_or_default();
        let name = format!("{} {program}", title_and_app(window).1).to_lowercase();
        SECRET.iter().any(|secret| name.contains(secret))
    }

    /// Runs a tool that was allowed.
    pub fn run_tool(&mut self, request: Request) {
        let answer = match request.tool.as_str() {
            "hello" => Ok(json!({
                "lume": env!("CARGO_PKG_VERSION"),
                "language": crate::i18n::code(),
            })),
            "windows" => Ok(self.list_windows()),
            "state" => self.tell_state(&request.arguments),
            "logs" => return read_logs(request),
            "screenshot" => return self.queue_shot(request),
            "open" => return self.open_for(request),
            "window" => return self.window_action(request),
            "elements" => return self.read_elements(request),
            "click" | "fill" => return self.find_element(request),
            "choose" => return self.choose_option(request),
            "text" => return self.look_before_writing(request),
            "pointer" | "keys" => {
                return match self.target_of(&request) {
                    Ok(_) => self.write_for(request, false),
                    Err(error) => request.refuse(&error),
                };
            }
            "run" | "admin" => return self.run_command_for(request),
            "inject" => return self.inject(request),
            "set" => self.set_for(&request.arguments),
            _ => Err("there is no such tool".to_string()),
        };
        match answer {
            Ok(answer) => request.answer(answer),
            Err(error) => request.refuse(&error),
        }
    }

    fn list_windows(&mut self) -> Value {
        let focused = self.focused_window();
        let mut windows: Vec<Window> = self.space.elements().rev().cloned().collect();
        let hidden: Vec<Window> = self
            .windows
            .open
            .iter()
            .filter(|window| !windows.contains(window))
            .cloned()
            .collect();
        windows.extend(hidden);
        let list = windows.iter().filter(|window| !unmanaged(window));
        let mut listed = Vec::new();
        for window in list {
            let (title, app) = title_and_app(window);
            let mut entry = json!({
                "id": self.assistants.known.id(window),
                "title": title,
                "app": app,
            });
            if let Some(pid) = self.pid_of(window) {
                entry["pid"] = pid.into();
            }
            let mut states = Vec::new();
            if Some(window) == focused.as_ref() {
                states.push("focused");
            }
            match self.space.element_location(window) {
                Some(location) => {
                    entry["place"] = place(Rectangle::new(location, window.geometry().size));
                    let monitor = self.output_of(window).and_then(|area| self.name_of(area));
                    entry["monitor"] = monitor.into();
                }
                None => states.push("not visible"),
            }
            if let Some(surface) = surface_of(window) {
                if self.is_fullscreen(&surface) {
                    states.push("full screen");
                } else if self.is_maximized(&surface) {
                    states.push("maximized");
                }
            }
            if self.desktop_count() > 1 {
                entry["desktop"] = (self.desktop_of(window) + 1).into();
            }
            if !states.is_empty() {
                entry["state"] = states.join(", ").into();
            }
            listed.push(entry);
        }
        json!(listed)
    }

    fn name_of(&self, area: Rectangle<i32, Logical>) -> Option<String> {
        self.space
            .outputs()
            .find(|output| self.space.output_geometry(output) == Some(area))
            .map(|output| output.name())
    }

    fn tell_state(&self, arguments: &Value) -> Result<Value, String> {
        match arguments["about"].as_str() {
            Some("monitors") => {
                let outputs = self.space.outputs().filter_map(|output| {
                    let mode = output.current_mode()?;
                    Some(json!({
                        "name": output.name(),
                        "place": place(self.space.output_geometry(output)?),
                        "pixels": [mode.size.w, mode.size.h],
                        "hz": f64::from(mode.refresh) / 1000.0,
                        "scale": self.scale(),
                    }))
                });
                Ok(outputs.collect())
            }
            Some("usage") => Ok(usage(&self.services.monitor.read())),
            Some("settings") => {
                let filter = arguments["filter"].as_str().unwrap_or_default();
                Ok(settings::told(filter))
            }
            _ => Err("about is monitors, usage or settings".into()),
        }
    }

    fn open_for(&mut self, request: Request) {
        let wanted = request.arguments["app"].as_str().unwrap_or_default();
        let folded = apps::fold(wanted);
        let index = self.shell.menu.find(wanted).or_else(|| {
            let list = apps::list();
            let exact = list.iter().find(|app| apps::fold(&app.name) == folded);
            let near = || {
                list.iter()
                    .find(|app| !folded.is_empty() && apps::fold(&app.name).contains(&folded))
            };
            let id = exact.or_else(near)?.id.clone();
            self.shell.menu.find(id.trim_end_matches(".desktop"))
        });
        let Some(index) = index else {
            return request.refuse("no installed application has this name");
        };
        let before = self.windows_now();
        self.launch(index);
        self.settle(request, before, Some(OPENING));
    }

    fn window_action(&mut self, request: Request) {
        let id = request.arguments["id"].as_u64().unwrap_or(0);
        let Some(window) = self.assistants.known.window(id) else {
            return request.refuse("there is no such window: call windows");
        };
        let Some(surface) = surface_of(&window) else {
            return request.refuse("the window is still opening");
        };
        let before = self.windows_now();
        let shown = self.space.element_location(&window).is_some();
        let action = request.arguments["action"].as_str().unwrap_or_default();
        // Everything but closing and hiding needs it in sight.
        if !matches!(action, "close" | "minimize") && !shown {
            self.activate(window.clone());
        }
        match action {
            "focus" => {
                if self.focused_window().as_ref() != Some(&window) {
                    self.activate(window);
                }
            }
            "minimize" => self.minimize(&surface),
            "maximize" => self.maximize(&window),
            "restore" => {
                if self.is_fullscreen(&surface) {
                    self.leave_fullscreen(&window);
                } else {
                    self.unmaximize(&window);
                }
            }
            "fullscreen" => self.enter_fullscreen(&window),
            "close" => self.begin_close(window),
            "move" => {
                let Some(area) = area_in(&request.arguments["place"]) else {
                    return request.refuse("move needs place: [x, y, width, height]");
                };
                let seen = |output: &smithay::output::Output| {
                    self.space
                        .output_geometry(output)
                        .is_some_and(|screen| screen.overlaps(area))
                };
                if !self.space.outputs().any(seen) {
                    return request.refuse("that place is outside every monitor");
                }
                if self.is_fullscreen(&surface) {
                    self.leave_fullscreen(&window);
                }
                let bar = self.bar_height(&window);
                let whole = Rectangle::new(
                    (area.loc.x, area.loc.y - bar).into(),
                    (area.size.w, area.size.h + bar).into(),
                );
                self.tile(&window, whole);
            }
            "desktop" => {
                let desktop = request.arguments["desktop"].as_u64().unwrap_or(0) as usize;
                if desktop == 0 || desktop > self.desktop_count() {
                    return request.refuse("there is no such desktop");
                }
                self.send_to_desktop(&window, desktop - 1);
            }
            _ => {
                return request.refuse(
                    "action is focus, minimize, maximize, restore, fullscreen, close, move or \
                     desktop",
                );
            }
        }
        self.settle(request, before, None);
    }

    fn set_for(&mut self, arguments: &Value) -> Result<Value, String> {
        let key = arguments["key"].as_str().unwrap_or_default();
        let (value, before) = settings::choice_for(key, &arguments["value"])?;
        if risky(key) {
            // The user confirms it, or it goes back by itself.
            if self.shell.confirm.is_some() {
                return Err("a question of the desktop is open".into());
            }
            settings::write(key, &value.to_string());
            self.apply_keys(&[key.to_string()]);
            self.start_confirm(vec![(key.to_string(), before.to_string())]);
            return Ok("changed. The user has 10 seconds to keep it".into());
        }
        settings::write(key, &value.to_string());
        self.apply_keys(&[key.to_string()]);
        self.persist();
        Ok(settings::told(key))
    }

    fn read_elements(&mut self, request: Request) {
        let id = request.arguments["window"].as_u64().unwrap_or(0);
        let Some(window) = self.assistants.known.window(id) else {
            return request.refuse("there is no such window: call windows");
        };
        if self.owns_settings(&window) {
            return request.refuse(
                "the settings of Lume tell no elements: use the tools state and set, or a \
                 screenshot and the pointer",
            );
        }
        let Some(pid) = self.pid_of(&window) else {
            return request.refuse("the program of this window is not known");
        };
        let lower = |name: &str| {
            let text = request.arguments[name].as_str().unwrap_or_default();
            text.to_lowercase()
        };
        let search = Search {
            window: id as u32,
            pid,
            title: title_and_app(&window).0,
            filter: lower("filter"),
            role: lower("role"),
        };
        let elements = self.services.elements.clone();
        thread::spawn(move || match elements.read(&search) {
            Ok(text) => request.answer(text.into()),
            Err(error) => request.refuse(&error),
        });
    }

    /// Finds out first whether the focus is in a password field.
    fn look_before_writing(&mut self, request: Request) {
        let window = match self.target_of(&request) {
            Ok(window) => window,
            Err(error) => return request.refuse(&error),
        };
        let pid = window.as_ref().and_then(|window| self.pid_of(window));
        let (Some(window), Some(pid)) = (window, pid) else {
            return self.write_for(request, true);
        };
        let search = Search {
            window: 0,
            pid,
            title: title_and_app(&window).0,
            filter: String::new(),
            role: String::new(),
        };
        let elements = self.services.elements.clone();
        let sender = self.services.development.sender();
        thread::spawn(move || {
            let secret = elements.secret_focus(&search);
            let _ = sender.send(Event::Looked(request, secret));
            wake();
        });
    }

    /// The window that a request is for, brought to the front. A text says which
    /// one, unless a field of Lume has the keyboard, and keys may go to the one
    /// in front. Never by accident to the program where the assistant runs: a
    /// Return there would be an answer to itself.
    fn target_of(&mut self, request: &Request) -> Result<Option<Window>, String> {
        let id = &request.arguments["window"];
        if !id.is_null() {
            let window = id.as_u64().and_then(|id| self.assistants.known.window(id));
            let window = window.ok_or("there is no such window: call windows")?;
            if self.shell_has_keys() {
                return Err(
                    "something of the desktop is open and has the keyboard: write there \
                            without a window, or close it with keys Escape"
                        .into(),
                );
            }
            if !request.forced() && self.user_is_busy() {
                return Err(hands::BUSY.into());
            }
            if self.space.element_location(&window).is_none()
                || self.focused_window().as_ref() != Some(&window)
            {
                self.activate(window.clone());
            }
            return Ok(Some(window));
        }
        if self.shell_has_keys() {
            return Ok(None);
        }
        let front = self.focused_window();
        if request.tool == "text" && self.focused_surface().is_some() {
            return Err("say in window which one the text is for: call windows".into());
        }
        if request.tool == "keys"
            && let Some(pid) = front.as_ref().and_then(|window| self.pid_of(window))
            && self.runs_in(request.client, pid)
        {
            return Err(
                "your own program is in front: say in window which one the keys are for".into(),
            );
        }
        Ok(None)
    }

    /// Does the steps of a request. With `only`, they are for its window alone.
    pub fn write_for(&mut self, request: Request, only: bool) {
        let id = request.arguments["window"].as_u64().filter(|_| only);
        let target = id.and_then(|id| self.assistants.known.window(id));
        if id.is_some() && target.is_none() {
            return request.refuse("the window closed");
        }
        match self.plan(&request) {
            Ok(steps) => self.begin_gesture(request, steps, target),
            Err(error) => request.refuse(&error),
        }
    }

    fn choose_option(&mut self, request: Request) {
        let number = elements::number(&request.arguments["element"]).unwrap_or(0);
        let Some(element) = self.services.elements.known(number) else {
            return request.refuse("there is no such element: call elements");
        };
        if !request.forced() && self.user_is_busy() {
            return request.refuse(hands::BUSY);
        }
        let option = request.arguments["option"].as_str().unwrap_or_default();
        let option = option.to_string();
        let elements = self.services.elements.clone();
        thread::spawn(move || match elements.choose(&element, &option) {
            Ok(chosen) => request.answer(chosen.into()),
            Err(error) => request.refuse(&error),
        });
    }

    /// Asks the application where the element is now; `act_on_element` goes on.
    fn find_element(&mut self, request: Request) {
        let number = elements::number(&request.arguments["element"]).unwrap_or(0);
        let Some(element) = self.services.elements.known(number) else {
            return request.refuse("there is no such element: call elements");
        };
        if request.tool == "fill" && Elements::secret(&element) {
            return request.refuse("passwords are only for the user to type");
        }
        let elements = self.services.elements.clone();
        let sender = self.services.development.sender();
        thread::spawn(move || {
            let place = elements.place(&element);
            let _ = sender.send(Event::Placed(request, element.window, place));
            wake();
        });
    }

    pub fn act_on_element(&mut self, request: Request, id: u32, place: Result<Place, String>) {
        let ((x, y, width, height), frame) = match place {
            Ok(place) => place,
            Err(error) => return request.refuse(&error),
        };
        let Some(window) = self.assistants.known.window(u64::from(id)) else {
            return request.refuse("the window closed");
        };
        if self.space.element_location(&window).is_none()
            || self.focused_window().as_ref() != Some(&window)
        {
            self.activate(window.clone());
        }
        let Some(corner) = self.space.element_location(&window) else {
            return request.refuse("the window is not in sight");
        };
        let geometry = window.geometry();
        let size = geometry.size;
        // GTK 3 also counts the shadow around the window.
        let shadow = if frame.is_some_and(|frame| frame > (size.w, size.h)) {
            geometry.loc
        } else {
            (0, 0).into()
        };
        let inside = (x + width / 2 - shadow.x, y + height / 2 - shadow.y);
        if inside.0 < 0 || inside.1 < 0 || inside.0 >= size.w || inside.1 >= size.h {
            return request.refuse("the element is scrolled out of sight: scroll to it first");
        }
        let at = (corner + Point::from(inside)).to_f64();
        let mut steps = hands::click(Some(at), 0x110, 1);
        if request.tool == "fill" {
            let text = request.arguments["text"].as_str().unwrap_or_default();
            steps.push(Step::Wait(Duration::from_millis(120)));
            match self.press("ctrl+a Delete") {
                Ok(empty) => steps.extend(empty),
                Err(error) => return request.refuse(&error),
            }
            match self.write_steps(text) {
                Ok(write) => steps.extend(write),
                Err(error) => return request.refuse(&error),
            }
        }
        let target = (request.tool == "fill").then_some(window);
        self.begin_gesture(request, steps, target);
    }

    fn queue_shot(&mut self, request: Request) {
        let arguments = &request.arguments;
        let (mut front, mut within) = (None, None);
        let subject = if let Some(id) = arguments["window"].as_u64() {
            self.assistants.known.window(id).map(Subject::Window)
        } else if arguments["front"] == true
            && !self.shell_has_keys()
            && let Some(window) = self.focused_window()
            && let (Some(corner), Some(screen)) = (
                self.space.element_location(&window),
                self.output_of(&window),
            )
        {
            // From the monitor, because a menu may be another window.
            front = Some(self.assistants.known.id(&window));
            within = Some(Rectangle::new(corner - screen.loc, window.geometry().size));
            Some(Subject::Monitor(screen))
        } else {
            let wanted = arguments["monitor"].as_str();
            let area = match wanted {
                Some(name) => self.output_area(name),
                None => self.active_screen(),
            };
            area.map(Subject::Monitor)
        };
        let Some(subject) = subject else {
            return request.refuse("there is no such window or monitor: call windows or state");
        };
        let area = match &arguments["area"] {
            Value::Null => None,
            value => match area_in(value) {
                Some(area) => Some(area),
                None => return request.refuse("area is [x, y, width, height]"),
            },
        };
        let area = match (within, area) {
            (Some(window), Some(area)) => {
                let area = Rectangle::new(window.loc + area.loc, area.size);
                match area.intersection(window) {
                    Some(area) => Some(area),
                    None => return request.refuse("the area is outside"),
                }
            }
            (within, area) => area.or(within),
        };
        let width = arguments["width"]
            .as_u64()
            .map_or(WIDTH, |width| width.clamp(100, u64::from(WIDEST)) as u32);
        self.assistants.shots.push(Shot {
            request,
            subject,
            area,
            width,
            front,
        });
        wake();
    }

    /// Takes the pictures that were asked for of the monitor being drawn, or
    /// of windows. Something private may have appeared since.
    pub fn take_shots(
        &mut self,
        renderer: &mut GlesRenderer,
        programs: &Programs,
        size: Size<i32, Physical>,
        origin: Point<i32, Logical>,
        first: bool,
    ) {
        if self.assistants.shots.is_empty() {
            return;
        }
        let (now, later) = std::mem::take(&mut self.assistants.shots)
            .into_iter()
            .partition(|shot| match &shot.subject {
                Subject::Monitor(area) => area.loc == origin,
                Subject::Window(_) => first,
            });
        self.assistants.shots = later;
        for shot in now {
            if let Some(reason) = self.private_in_sight() {
                shot.request.refuse(reason);
                continue;
            }
            let zoom = self.scale();
            let (size, corner, captured) = match &shot.subject {
                Subject::Monitor(area) => {
                    let captured = self
                        .elements(renderer, programs, size, area.loc, first)
                        .and_then(|elements| render::capture(renderer, &elements, size, zoom));
                    (size, area.loc, captured)
                }
                Subject::Window(window) => {
                    let size: Size<i32, Physical> = window
                        .geometry()
                        .size
                        .to_f64()
                        .to_physical(zoom)
                        .to_i32_round();
                    if size.w <= 0 || size.h <= 0 {
                        shot.request.refuse("the window has no size yet");
                        continue;
                    }
                    let elements = share::window_elements(renderer, window, size, zoom);
                    let corner = self.space.element_location(window).unwrap_or_default();
                    let captured = render::capture(renderer, &elements, size, zoom);
                    (size, corner, captured)
                }
            };
            match captured {
                Ok(pixels) => {
                    thread::spawn(move || finish_shot(shot, pixels, size, corner, zoom));
                }
                Err(error) => shot.request.refuse(&format!("the picture failed: {error}")),
            }
        }
    }
}

/// Cuts, shrinks and sends a picture. `corner` is where it is on the desktop.
fn finish_shot(
    shot: Shot,
    pixels: Vec<u8>,
    size: Size<i32, Physical>,
    corner: Point<i32, Logical>,
    zoom: f64,
) {
    let Some(mut picture) = RgbaImage::from_raw(size.w as u32, size.h as u32, pixels) else {
        return shot.request.refuse("the picture came out wrong");
    };
    let whole = Rectangle::from_size(size.to_f64().to_logical(zoom).to_i32_round::<i32>());
    let mut area = whole;
    if let Some(wanted) = shot.area {
        let Some(inside) = wanted.intersection(whole) else {
            return shot.request.refuse("the area is outside");
        };
        area = inside;
        let cut: Rectangle<i32, Physical> = inside.to_f64().to_physical(zoom).to_i32_round();
        let (x, y) = (cut.loc.x.max(0) as u32, cut.loc.y.max(0) as u32);
        let (w, h) = (cut.size.w.max(1) as u32, cut.size.h.max(1) as u32);
        picture = imageops::crop_imm(&picture, x, y, w, h).to_image();
    }
    if picture.width() > shot.width {
        let height = u64::from(picture.height()) * u64::from(shot.width);
        let height = (height / u64::from(picture.width())).max(1) as u32;
        picture = imageops::resize(&picture, shot.width, height, imageops::FilterType::Triangle);
    }
    let mut png = std::io::Cursor::new(Vec::new());
    if let Err(error) = picture.write_to(&mut png, image::ImageFormat::Png) {
        return shot.request.refuse(&format!("the picture failed: {error}"));
    }
    let origin = corner + area.loc;
    let scale = f64::from(area.size.w) / f64::from(picture.width().max(1));
    let window = shot.front.map(|id| format!("window {id}, "));
    shot.request.answer(json!({
        "png": base64(png.get_ref()),
        "text": format!(
            "{}origin [{}, {}], scale {scale:.3}: position = origin + picture position x scale",
            window.unwrap_or_default(),
            origin.x,
            origin.y
        ),
    }));
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for part in bytes.chunks(3) {
        let byte = |index: usize| u32::from(part.get(index).copied().unwrap_or(0));
        let value = byte(0) << 16 | byte(1) << 8 | byte(2);
        for index in 0..4 {
            if index <= part.len() {
                let letter = value >> (18 - 6 * index) & 63;
                text.push(char::from(LETTERS[letter as usize]));
            } else {
                text.push('=');
            }
        }
    }
    text
}

fn usage(status: &Status) -> Value {
    let part = |(used, total): (u64, u64)| used * 100 / total.max(1);
    let mut usage = json!({
        "processor_percent": status.cpu.round(),
        "memory_percent": part(status.memory),
        "disk_percent": part(status.disk),
        "uptime_minutes": status.uptime / 60,
        "network": status.network,
    });
    if let Some((level, charging)) = status.battery {
        usage["battery_percent"] = level.into();
        usage["charging"] = charging.into();
    }
    usage
}

/// The command that prints a log, latest lines last.
fn log_command(source: &str) -> Option<Command> {
    let mut journal = Command::new("journalctl");
    journal.args(["--boot", "--no-pager", "--output=short", "--quiet"]);
    let file = |path: std::path::PathBuf| {
        let mut command = Command::new("cat");
        command.arg("--").arg(path);
        command
    };
    match source {
        "lume" => {
            journal.args(["_COMM=lume", "+", "SYSLOG_IDENTIFIER=zzzyra-session"]);
            Some(journal)
        }
        "system" => Some(journal),
        "crashes" => {
            let mut command = Command::new("coredumpctl");
            command.args(["list", "--no-pager", "--quiet"]);
            Some(command)
        }
        "lume-crashes" => crash::log_path().map(file),
        "assistants" => Some(file(development::log_path())),
        _ => None,
    }
}

fn read_logs(request: Request) {
    let source = request.arguments["source"].as_str().unwrap_or_default();
    let Some(mut command) = log_command(source) else {
        return request.refuse("source is lume, system, crashes, lume-crashes or assistants");
    };
    let filter = request.arguments["filter"]
        .as_str()
        .unwrap_or_default()
        .to_lowercase();
    let most = request.arguments["lines"].as_u64().unwrap_or(LINES);
    let most = most.clamp(1, MOST_LINES) as usize;
    if filter.is_empty() && command.get_program() == "journalctl" {
        command.arg(format!("--lines={most}"));
    }
    thread::spawn(move || {
        command.stdin(Stdio::null()).stderr(Stdio::null());
        match command.output() {
            Ok(output) => {
                let text = String::from_utf8_lossy(&output.stdout);
                let lines = latest(&text, &filter, most);
                if lines.is_empty() {
                    request.answer("nothing found".into());
                } else {
                    request.answer(lines.into());
                }
            }
            Err(error) => request.refuse(&format!("the log cannot be read: {error}")),
        }
    });
}

fn latest(text: &str, filter: &str, most: usize) -> String {
    let mut lines: Vec<&str> = text
        .lines()
        .rev()
        .filter(|line| filter.is_empty() || line.to_lowercase().contains(filter))
        .take(most)
        .collect();
    lines.reverse();
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_become_text() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(&[255, 239, 190, 0]), "/+++AA==");
    }

    #[test]
    fn the_latest_lines_that_match_come_in_order() {
        let text = "one Error\ntwo\nthree error\nfour ERROR\n";
        assert_eq!(latest(text, "error", 2), "three error\nfour ERROR");
        assert_eq!(latest(text, "", 1), "four ERROR");
        assert_eq!(latest(text, "nothing", 5), "");
    }

    #[test]
    fn an_area_has_four_numbers_and_a_size() {
        assert!(area_in(&json!([1, 2, 3, 4])).is_some());
        for wrong in [
            json!([1, 2, 3]),
            json!([0, 0, 0, 5]),
            json!(["a", 0, 1, 1]),
            json!([0, 0, u64::MAX, 1]),
            json!({}),
        ] {
            assert!(area_in(&wrong).is_none(), "{wrong}");
        }
    }
}
