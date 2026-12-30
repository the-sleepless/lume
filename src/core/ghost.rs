//! Input for windows that are not in front, without touching the pointer and the
//! keyboard of the user. A Wayland application only knows of the events that it
//! gets, so one can be told of a pointer and a keyboard of its own while the
//! user works in another. There is one hand for each application.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use smithay::{
    backend::input::ButtonState,
    desktop::{PopupKind, Window, WindowSurfaceType},
    input::keyboard::{Keycode, KeymapFile, xkb},
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel::State,
        wayland_server::{
            Client, Resource,
            backend::ClientId,
            protocol::{
                wl_keyboard::{KeyState, KeymapFormat, WlKeyboard},
                wl_pointer::{Axis, AxisSource, ButtonState as Pressed, WlPointer},
                wl_surface::WlSurface,
            },
        },
    },
    utils::{IsAlive, Logical, Point, SERIAL_COUNTER},
};

use crate::{
    core::{
        hands::{BURST, BUSY, Step, Windows, writing},
        wake::wake,
        xwayland::surface_of,
    },
    services::development::Request,
    state::Lume,
};

/// An application keeps believing that it has the pointer and the keyboard for
/// this long after the last action, so that its menus stay open.
const KEPT: Duration = Duration::from_secs(20);
const TAKEN: &str = "the user went to this application, so this stopped half way";

struct Task {
    request: Request,
    steps: VecDeque<Step>,
    glide: Option<(Point<f64, Logical>, u32)>,
    until: Option<Instant>,
    keys: Vec<u32>,
    buttons: Vec<u32>,
    before: Windows,
}

/// What an application believes about its pointer and keyboard.
pub struct Ghost {
    window: Window,
    client: Client,
    /// Where its pointer is: the surface, and the place inside the window.
    pointer: Option<WlSurface>,
    at: Point<f64, Logical>,
    keyboard: Option<WlSurface>,
    /// Its menus, which close when it loses the keyboard.
    popups: Vec<PopupKind>,
    /// The keys as it knows them.
    keys: Option<xkb::State>,
    /// Its keymap is not that of the user.
    foreign: bool,
    /// The user already had the keyboard or the pointer in this application.
    shared: (bool, bool),
    task: Option<Task>,
    last: Instant,
}

#[derive(Default)]
pub struct Ghosts(Vec<Ghost>);

impl Ghosts {
    pub fn windows(&self) -> impl Iterator<Item = &Window> {
        self.0.iter().map(|ghost| &ghost.window)
    }

    fn of(&mut self, client: &ClientId) -> Option<&mut Ghost> {
        self.0.iter_mut().find(|ghost| ghost.client.id() == *client)
    }
}

fn serial() -> u32 {
    SERIAL_COUNTER.next_serial().into()
}

/// `count` steps of a wheel, as each version of the protocol tells them.
fn turn(pointer: &WlPointer, time: u32, across: bool, amount: f64) {
    let axis = if across {
        Axis::HorizontalScroll
    } else {
        Axis::VerticalScroll
    };
    if pointer.version() >= 5 {
        pointer.axis_source(AxisSource::Wheel);
    }
    if pointer.version() >= 8 {
        pointer.axis_value120(axis, (amount * 120.0) as i32);
    } else if pointer.version() >= 5 {
        pointer.axis_discrete(axis, amount as i32);
    }
    pointer.axis(time, axis, amount * 15.0);
}

fn frame(pointer: &WlPointer) {
    if pointer.version() >= 5 {
        pointer.frame();
    }
}

impl Ghost {
    fn tell_modifiers(&self, keyboard: &WlKeyboard) {
        let Some(keys) = &self.keys else {
            return;
        };
        keyboard.modifiers(
            serial(),
            keys.serialize_mods(xkb::STATE_MODS_DEPRESSED),
            keys.serialize_mods(xkb::STATE_MODS_LATCHED),
            keys.serialize_mods(xkb::STATE_MODS_LOCKED),
            keys.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE),
        );
    }
}

impl Lume {
    pub fn client_of(&self, window: &Window) -> Option<Client> {
        surface_of(window)?.client()
    }

    fn keyboards(&self, client: &Client) -> Vec<WlKeyboard> {
        let keyboard = self.seat.get_keyboard();
        keyboard.map_or_else(Vec::new, |keyboard| {
            keyboard.client_keyboards(client).collect()
        })
    }

    fn pointers(&self, client: &Client) -> Vec<WlPointer> {
        let pointer = self.seat.get_pointer();
        pointer.map_or_else(Vec::new, |pointer| {
            pointer.client_pointers(client).collect()
        })
    }

    /// The surface of this application that has the user's keyboard.
    fn real_keyboard(&self, client: &Client) -> Option<WlSurface> {
        self.focused_surface()
            .filter(|surface| surface.client().as_ref() == Some(client))
    }

    /// The surface of this application under the user's pointer, and where.
    fn real_pointer(&self, client: &Client) -> Option<(WlSurface, Point<f64, Logical>)> {
        let pointer = self.seat.get_pointer()?;
        let focus = pointer
            .current_focus()
            .filter(|surface| surface.client().as_ref() == Some(client))?;
        let at = pointer.current_location();
        let (window, corner) = self.space.element_under(at)?;
        let inside = at - corner.to_f64();
        let (surface, place) = window.surface_under(inside, WindowSurfaceType::ALL)?;
        (surface == focus).then(|| (surface, inside - place.to_f64()))
    }

    /// Whether an action with priority types where the user has the keyboard.
    pub fn behind_has_priority(&self) -> bool {
        self.assistants.ghosts.0.iter().any(|ghost| {
            ghost
                .task
                .as_ref()
                .is_some_and(|task| task.request.priority)
                && self.real_keyboard(&ghost.client).is_some()
        })
    }

    /// Whether such an action drags where the user's pointer is.
    pub fn drags_under_pointer(&self) -> bool {
        self.assistants.ghosts.0.iter().any(|ghost| {
            ghost
                .task
                .as_ref()
                .is_some_and(|task| task.request.priority && !task.buttons.is_empty())
                && self.real_pointer(&ghost.client).is_some()
        })
    }

    /// Whether the user is writing in this application right now.
    pub fn user_is_in(&self, client: &Client) -> bool {
        self.user_is_busy() && self.real_keyboard(client).is_some()
    }

    /// A device of the user is about to say something. An application that also
    /// has a hand of an assistant must hear it where the user is.
    pub fn user_comes(&mut self, writing: bool) {
        for client in self.haunted() {
            if writing && self.real_keyboard(&client).is_some() {
                self.release_ghost(&client.id());
            } else if !writing && self.real_pointer(&client).is_some() {
                self.lend_pointer_back(&client);
            }
        }
    }

    fn haunted(&self) -> Vec<Client> {
        let ghosts = self.assistants.ghosts.0.iter();
        ghosts.map(|ghost| ghost.client.clone()).collect()
    }

    /// The next step that needs the pointer takes it again, except in a drag.
    fn lend_pointer_back(&mut self, client: &Client) {
        let held = |ghost: &mut Ghost| {
            let task = ghost.task.as_ref();
            task.is_some_and(|task| !task.buttons.is_empty())
        };
        if self.assistants.ghosts.of(&client.id()).is_some_and(held) {
            self.release_ghost(&client.id());
        } else {
            self.with_ghost(client, |state, ghost| state.release_ghost_pointer(ghost));
        }
    }

    /// The hand of the application of a window, which now is for this window.
    fn ghost_for(&mut self, window: &Window) -> Option<&mut Ghost> {
        let client = self.client_of(window)?;
        let other = self
            .assistants
            .ghosts
            .of(&client.id())
            .is_some_and(|ghost| ghost.window != *window);
        if other {
            self.release_ghost(&client.id());
        }
        if self.assistants.ghosts.of(&client.id()).is_none() {
            self.assistants.ghosts.0.push(Ghost {
                window: window.clone(),
                client: client.clone(),
                pointer: None,
                at: Point::default(),
                keyboard: None,
                popups: Vec::new(),
                keys: None,
                foreign: false,
                shared: (false, false),
                task: None,
                last: Instant::now(),
            });
        }
        self.assistants.ghosts.of(&client.id())
    }

    /// Tells an application that a window of it has the keyboard.
    pub fn haunt(&mut self, window: &Window) {
        let Some(ghost) = self.ghost_for(window) else {
            return;
        };
        ghost.last = Instant::now();
        if ghost.keyboard.as_ref().is_some_and(IsAlive::alive) {
            return;
        }
        ghost.popups.retain(IsAlive::alive);
        let menu = ghost.popups.last().map(|menu| menu.wl_surface().clone());
        let client = ghost.client.clone();
        let Some(surface) = menu.or_else(|| surface_of(window)) else {
            return;
        };
        let keyboards = self.keyboards(&client);
        let real = self.real_keyboard(&client);
        let shared = real.is_some();
        if let Some(real) = real {
            for keyboard in &keyboards {
                keyboard.leave(serial(), &real);
            }
        }
        let keys = self.user_keys();
        if let Some(ghost) = self.assistants.ghosts.of(&client.id()) {
            if !ghost.foreign {
                ghost.keys = keys;
            }
            for keyboard in &keyboards {
                keyboard.enter(serial(), &surface, Vec::new());
                ghost.tell_modifiers(keyboard);
            }
            ghost.keyboard = Some(surface);
            ghost.shared.0 = shared;
        }
        if let Some(toplevel) = window.toplevel() {
            toplevel.with_pending_state(|state| state.states.set(State::Activated));
            toplevel.send_pending_configure();
        }
    }

    /// The user's keymap with nothing pressed, in the layout in use.
    pub fn user_keys(&mut self) -> Option<xkb::State> {
        let keyboard = self.seat.get_keyboard()?;
        keyboard.with_xkb_state(self, |context| {
            let held = context.xkb().lock().ok()?;
            let layout = held.active_layout().0;
            // SAFETY: the state keeps its own reference to the keymap.
            let mut keys = xkb::State::new(unsafe { held.keymap() });
            keys.update_mask(0, 0, 0, 0, 0, layout);
            Some(keys)
        })
    }

    /// Moves the pointer that an application believes in.
    fn ghost_moves(&mut self, client: &Client, at: Point<f64, Logical>, held: bool) {
        let time = self.start_time.elapsed().as_millis() as u32;
        let real = self.real_pointer(client);
        let pointers = self.pointers(client);
        let Some(ghost) = self.assistants.ghosts.of(&client.id()) else {
            return;
        };
        ghost.at = at;
        let geometry = ghost.window.geometry().loc.to_f64();
        let found = ghost
            .window
            .surface_under(at + geometry, WindowSurfaceType::ALL);
        // What is pressed keeps the surface where it began, as with a real one.
        let now = found.filter(|(surface, _)| !held || ghost.pointer.as_ref() == Some(surface));
        let before = ghost.pointer.take().filter(IsAlive::alive);
        let Some((surface, place)) = now else {
            if held {
                ghost.pointer = before;
            } else if let Some(before) = before {
                for pointer in &pointers {
                    pointer.leave(serial(), &before);
                    frame(pointer);
                }
            }
            return;
        };
        let inside = at + geometry - place.to_f64();
        for pointer in &pointers {
            if before.as_ref() == Some(&surface) {
                pointer.motion(time, inside.x, inside.y);
            } else {
                let left = before
                    .as_ref()
                    .or(real.as_ref().map(|(surface, _)| surface));
                if let Some(left) = left {
                    pointer.leave(serial(), left);
                }
                pointer.enter(serial(), &surface, inside.x, inside.y);
            }
            frame(pointer);
        }
        ghost.pointer = Some(surface);
        ghost.shared.1 = real.is_some();
    }

    /// The application hears again of the real pointer and keyboard only.
    pub fn release_ghost(&mut self, client: &ClientId) {
        let ghosts = &mut self.assistants.ghosts.0;
        let Some(index) = ghosts.iter().position(|ghost| ghost.client.id() == *client) else {
            return;
        };
        let mut ghost = ghosts.remove(index);
        if let Some(mut task) = ghost.task.take() {
            self.lift(&ghost, &mut task);
            task.request.refuse(TAKEN);
        }
        let client = ghost.client.clone();
        for menu in ghost.popups.iter().rev().filter(|menu| menu.alive()) {
            if let PopupKind::Xdg(menu) = menu {
                menu.send_popup_done();
            }
        }
        self.release_ghost_pointer(&mut ghost);
        let user = ghost.foreign.then(|| self.user_keys()).flatten();
        let real = self.real_keyboard(&client);
        let focused = self.focused_window().as_ref() == Some(&ghost.window);
        let Some(surface) = ghost.keyboard.take() else {
            return;
        };
        if let Some(toplevel) = ghost.window.toplevel()
            && ghost.window.alive()
            && !focused
        {
            toplevel.with_pending_state(|state| state.states.unset(State::Activated));
            toplevel.send_pending_configure();
        }
        let modifiers = self
            .seat
            .get_keyboard()
            .map(|keyboard| keyboard.modifier_state().serialized);
        for keyboard in self.keyboards(&client) {
            if surface.alive() {
                keyboard.leave(serial(), &surface);
            }
            if let Some(keys) = &user {
                send_keymap(&keyboard, &keys.get_keymap());
            }
            if let (Some(real), Some(modifiers)) = (&real, modifiers) {
                keyboard.enter(serial(), real, Vec::new());
                keyboard.modifiers(
                    serial(),
                    modifiers.depressed,
                    modifiers.latched,
                    modifiers.locked,
                    modifiers.layout_effective,
                );
            }
        }
    }

    fn release_ghost_pointer(&mut self, ghost: &mut Ghost) {
        let Some(surface) = ghost.pointer.take() else {
            return;
        };
        let real = self.real_pointer(&ghost.client);
        for pointer in self.pointers(&ghost.client) {
            if surface.alive() {
                pointer.leave(serial(), &surface);
            }
            if let Some((real, at)) = &real {
                pointer.enter(serial(), real, at.x, at.y);
            }
            frame(&pointer);
        }
    }

    /// Nothing stays pressed.
    fn lift(&mut self, ghost: &Ghost, task: &mut Task) {
        let time = self.start_time.elapsed().as_millis() as u32;
        let (keys, buttons) = (
            std::mem::take(&mut task.keys),
            std::mem::take(&mut task.buttons),
        );
        for keyboard in self.keyboards(&ghost.client) {
            for code in &keys {
                keyboard.key(serial(), time, *code, KeyState::Released);
            }
        }
        for pointer in self.pointers(&ghost.client) {
            for button in &buttons {
                pointer.button(serial(), time, *button, Pressed::Released);
            }
            frame(&pointer);
        }
    }

    /// Does steps in a window that is not in front. Places are inside it.
    pub fn begin_behind(&mut self, request: Request, steps: Vec<Step>, window: &Window) {
        let Some(client) = self.client_of(window) else {
            return request.refuse("the window closed");
        };
        if !request.priority && self.user_is_in(&client) {
            return request.refuse(BUSY);
        }
        if request.priority && self.real_keyboard(&client).is_some() {
            self.let_go_of_user();
        }
        let before = self.windows_now();
        self.haunt(window);
        let Some(ghost) = self.assistants.ghosts.of(&client.id()) else {
            return request.refuse("the window closed");
        };
        if ghost.task.is_some() {
            return request.refuse("another action is still going on in this application");
        }
        ghost.task = Some(Task {
            request,
            steps: steps.into(),
            glide: None,
            until: None,
            keys: Vec::new(),
            buttons: Vec::new(),
            before,
        });
        wake();
    }

    pub fn advance_ghosts(&mut self) {
        if self.assistants.ghosts.0.is_empty() {
            return;
        }
        let stop = if !self.services.development.serving() {
            Some("the server was turned off")
        } else {
            self.private_in_sight()
        };
        for client in self.haunted() {
            let writes = self.real_keyboard(&client).is_some();
            let points = self.real_pointer(&client).is_some();
            let ghost = self.assistants.ghosts.of(&client.id());
            if ghost.is_some_and(|ghost| ghost.pointer.is_some() && points && !ghost.shared.1) {
                self.lend_pointer_back(&client);
            }
            let Some(ghost) = self.assistants.ghosts.of(&client.id()) else {
                continue;
            };
            ghost.popups.retain(IsAlive::alive);
            let task = ghost.task.take();
            let first = task.as_ref().is_some_and(|task| task.request.priority);
            let refused = match (&task, stop) {
                (_, Some(reason)) => Some(reason),
                _ if !ghost.window.alive() => Some("the window closed"),
                (Some(task), _) if task.request.ticket.cancelled() => Some("it was cancelled"),
                // The user came: the application goes back to them.
                _ if writes && !ghost.shared.0 && !first => Some(TAKEN),
                (None, _) if ghost.last.elapsed() >= KEPT => Some(""),
                _ => None,
            };
            if let Some(reason) = refused {
                if let Some(mut task) = task {
                    self.end_task(&client, &mut task);
                    task.request.refuse(reason);
                }
                self.release_ghost(&client.id());
                continue;
            }
            let Some(mut task) = task else {
                continue;
            };
            wake();
            // A menu that closed gives the keyboard back to its window.
            let window = ghost.window.clone();
            self.haunt(&window);
            let ended = self.do_steps(&client, &mut task);
            if ended {
                self.end_task(&client, &mut task);
                self.settle_behind(task.request, task.before, &window);
            } else if let Some(ghost) = self.assistants.ghosts.of(&client.id()) {
                ghost.task = Some(task);
            }
        }
    }

    fn end_task(&mut self, client: &Client, task: &mut Task) {
        let ghosts = &mut self.assistants.ghosts.0;
        let at = ghosts.iter().position(|ghost| ghost.client == *client);
        if let Some(at) = at {
            let mut ghost = ghosts.remove(at);
            self.lift(&ghost, task);
            if ghost.foreign {
                self.use_keymap(&mut ghost, None);
            }
            ghost.last = Instant::now();
            self.assistants.ghosts.0.push(ghost);
        }
    }

    /// Does what fits in this frame. Returns whether that was all.
    fn do_steps(&mut self, client: &Client, task: &mut Task) -> bool {
        if task.until.is_some_and(|until| Instant::now() < until) {
            return false;
        }
        task.until = None;
        let time = self.start_time.elapsed().as_millis() as u32;
        for _ in 0..BURST {
            let Some(step) = task.steps.pop_front() else {
                return true;
            };
            match step {
                Step::Move(to, frames) => {
                    let ghost = self.assistants.ghosts.of(&client.id());
                    let here = ghost.map_or(to, |ghost| ghost.at);
                    let (from, done) = task.glide.take().unwrap_or((here, 0));
                    // Nobody sees it glide, but a drag is noticed by its way.
                    let frames = if task.buttons.is_empty() { 1 } else { frames };
                    let part = f64::from(done + 1) / f64::from(frames);
                    let at = Point::from((
                        from.x + (to.x - from.x) * part,
                        from.y + (to.y - from.y) * part,
                    ));
                    self.ghost_moves(client, at, !task.buttons.is_empty());
                    if done + 1 < frames {
                        task.glide = Some((from, done + 1));
                        task.steps.push_front(step);
                    }
                    return false;
                }
                Step::Button(button, down) => {
                    let state = if down {
                        task.buttons.push(button);
                        ButtonState::Pressed
                    } else {
                        task.buttons.retain(|held| *held != button);
                        ButtonState::Released
                    };
                    self.point_again(client, down);
                    for pointer in self.pointers(client) {
                        pointer.button(serial(), time, button, state.into());
                        frame(&pointer);
                    }
                    return false;
                }
                Step::Turn(across, amount) => {
                    self.point_again(client, true);
                    for pointer in self.pointers(client) {
                        turn(&pointer, time, across, amount);
                        frame(&pointer);
                    }
                    return false;
                }
                Step::Key(code, down) => {
                    if down {
                        task.keys.push(code);
                    } else {
                        task.keys.retain(|held| *held != code);
                    }
                    let keyboards = self.keyboards(client);
                    if let Some(ghost) = self.assistants.ghosts.of(&client.id()) {
                        let (state, direction) = if down {
                            (KeyState::Pressed, xkb::KeyDirection::Down)
                        } else {
                            (KeyState::Released, xkb::KeyDirection::Up)
                        };
                        let changed = ghost
                            .keys
                            .as_mut()
                            .map_or(0, |keys| keys.update_key(Keycode::new(code + 8), direction));
                        for keyboard in &keyboards {
                            keyboard.key(serial(), time, code, state);
                            if changed != 0 {
                                ghost.tell_modifiers(keyboard);
                            }
                        }
                    }
                }
                Step::Keymap(text) => {
                    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
                    let keymap = xkb::Keymap::new_from_string(
                        &context,
                        text,
                        xkb::KEYMAP_FORMAT_TEXT_V1,
                        xkb::KEYMAP_COMPILE_NO_FLAGS,
                    );
                    if keymap.is_none() {
                        eprintln!("assistant: a keymap was not accepted");
                        task.steps.clear();
                    }
                    self.with_ghost(client, |state, ghost| state.use_keymap(ghost, keymap));
                }
                Step::Restore => {
                    self.with_ghost(client, |state, ghost| state.use_keymap(ghost, None));
                }
                // A field only takes whole texts while it has the real keyboard.
                Step::Write(text) | Step::Field(text, _) | Step::Insert(text) => {
                    for step in writing(&text).into_iter().rev() {
                        task.steps.push_front(step);
                    }
                }
                // Turning a camera brings the window to the front.
                Step::Unpaste | Step::Look(..) => {}
                Step::Wait(time) => {
                    task.until = Some(Instant::now() + time);
                    return false;
                }
            }
        }
        false
    }

    /// The user's pointer may have been given back since the last move.
    fn point_again(&mut self, client: &Client, needed: bool) {
        let ghost = self.assistants.ghosts.of(&client.id());
        let at = ghost.filter(|ghost| ghost.pointer.is_none());
        if let Some(at) = at.map(|ghost| ghost.at).filter(|_| needed) {
            self.ghost_moves(client, at, false);
        }
    }

    fn with_ghost(&mut self, client: &Client, act: impl FnOnce(&mut Self, &mut Ghost)) {
        let ghosts = &mut self.assistants.ghosts.0;
        if let Some(at) = ghosts.iter().position(|ghost| ghost.client == *client) {
            let mut ghost = ghosts.remove(at);
            act(self, &mut ghost);
            self.assistants.ghosts.0.push(ghost);
        }
    }

    /// Gives an application another keymap, or that of the user.
    fn use_keymap(&mut self, ghost: &mut Ghost, keymap: Option<xkb::Keymap>) {
        ghost.foreign = keymap.is_some();
        ghost.keys = match &keymap {
            Some(keymap) => Some(xkb::State::new(keymap)),
            None => self.user_keys(),
        };
        let Some(keys) = &ghost.keys else {
            return;
        };
        for keyboard in self.keyboards(&ghost.client) {
            send_keymap(&keyboard, &keys.get_keymap());
            ghost.tell_modifiers(&keyboard);
        }
    }

    /// A menu of an application whose keyboard is not the real one. It must not
    /// take that of the user. Returns whether it was so.
    pub fn ghost_menu(&mut self, menu: &PopupKind) -> bool {
        let Some(client) = menu.wl_surface().client() else {
            return false;
        };
        let keyboards = self.keyboards(&client);
        let Some(ghost) = self.assistants.ghosts.of(&client.id()) else {
            return false;
        };
        let Some(before) = ghost.keyboard.replace(menu.wl_surface().clone()) else {
            ghost.keyboard = None;
            return false;
        };
        ghost.popups.push(menu.clone());
        for keyboard in &keyboards {
            if before.alive() {
                keyboard.leave(serial(), &before);
            }
            keyboard.enter(serial(), menu.wl_surface(), Vec::new());
            ghost.tell_modifiers(keyboard);
        }
        true
    }
}

fn send_keymap(keyboard: &WlKeyboard, keymap: &xkb::Keymap) {
    let file = KeymapFile::new(keymap);
    // From version 7 on, clients map it privately, as a sealed file needs.
    let sent = file.with_fd(keyboard.version() >= 7, |fd, size| {
        keyboard.keymap(KeymapFormat::XkbV1, fd, size as u32);
    });
    if let Err(error) = sent {
        eprintln!("assistant: the keymap was not sent: {error}");
    }
}
