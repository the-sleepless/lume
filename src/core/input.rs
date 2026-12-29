use std::{collections::HashSet, time::Instant};

use crate::core::wake::wake;
use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Device, Event, InputBackend,
        InputEvent, KeyState, KeyboardKeyEvent, Keycode, PointerAxisEvent, PointerButtonEvent,
        PointerMotionEvent,
    },
    backend::session::Session,
    desktop::Window,
    input::{
        keyboard::{FilterResult, KeyboardHandle, Keysym, xkb},
        pointer::{AxisFrame, ButtonEvent, GrabStartData, MotionEvent},
    },
    utils::{Logical, Point, SERIAL_COUNTER, Serial},
};

use crate::{
    core::hands::Hand,
    core::xwayland::{Focus, surface_of},
    services::audio::{self, Action, Target as Sound},
    services::media,
    services::settings,
    services::shortcuts::{self, Command},
    shell::decor::{Button, Hit},
    shell::flyout::Kind,
    shell::{context::Target, menu::Choice},
    state::Lume,
};

enum Shortcut {
    /// Ends the connections of assistants.
    Cut,
    /// A key of the user during a forced action of an assistant.
    Shielded,
    Trash,
    Run(Command),
    Launch(usize),
    /// An action of an application, with its command.
    Action(usize, String),
    Global(u32, u32),
    Key(Keysym, Keysym, u32),
    Switch(i32),
    Hardware(Hardware),
    Quit,
}

const BTN_RIGHT: u32 = 0x111;

/// What Lume took from the focused application for its own shortcuts.
#[derive(Default)]
pub struct Taken {
    /// Keys whose press it never saw, so it must not see the release.
    keys: HashSet<Keycode>,
    /// The focus, away until the modifiers of a shortcut are released.
    focus: Option<Focus>,
    /// Accents being written in the fields of Lume.
    accents: Accents,
}

/// Joins a dead key with the letter after it, as applications do for
/// themselves.
#[derive(Default)]
pub struct Accents {
    /// `Some(None)` when the system has no table for the language.
    state: Option<Option<xkb::compose::State>>,
}

impl Accents {
    fn load() -> Option<xkb::compose::State> {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
            .into_iter()
            .find_map(|name| std::env::var_os(name).filter(|value| !value.is_empty()));
        let table = |locale: &std::ffi::OsStr| {
            let flags = xkb::compose::COMPILE_NO_FLAGS;
            xkb::compose::Table::new_from_locale(&context, locale, flags).ok()
        };
        let table = locale
            .as_deref()
            .and_then(table)
            .or_else(|| table("en_US.UTF-8".as_ref()))?;
        Some(xkb::compose::State::new(
            &table,
            xkb::compose::STATE_NO_FLAGS,
        ))
    }

    /// What a key writes, or nothing while it waits for the next one.
    fn write(&mut self, key: Keysym) -> Option<Keysym> {
        let Some(state) = self.state.get_or_insert_with(Self::load) else {
            return Some(key);
        };
        // Shift and the like, which may be pressed between the two.
        if state.feed(key) == xkb::compose::FeedResult::Ignored {
            return Some(key);
        }
        match state.status() {
            xkb::compose::Status::Composing => None,
            xkb::compose::Status::Composed => {
                let written = state.keysym();
                state.reset();
                written
            }
            // A letter that takes no such accent is lost with it, as elsewhere.
            xkb::compose::Status::Cancelled => {
                state.reset();
                None
            }
            xkb::compose::Status::Nothing => Some(key),
        }
    }
}

fn holding(keyboard: &KeyboardHandle<Lume>) -> bool {
    let modifiers = keyboard.modifier_state();
    modifiers.ctrl || modifiers.alt || modifiers.logo
}

impl Lume {
    fn shortcut(&self, mods: u32, sym: u32) -> Option<Shortcut> {
        if let Some(command) = shortcuts::find(mods, sym) {
            return Some(Shortcut::Run(command));
        }
        if !shortcuts::usable(mods, sym) {
            return None;
        }
        if let Some(index) = self.shell.menu.shortcut_index(mods, sym) {
            return Some(Shortcut::Launch(index));
        }
        if self.services.global_shortcuts.bound(mods, sym) {
            return Some(Shortcut::Global(mods, sym));
        }
        let (index, exec) = self.shell.menu.shortcut_action(mods, sym)?;
        Some(Shortcut::Action(index, exec))
    }
}

/// What the dedicated keys of a keyboard do, even while locked.
#[derive(Clone)]
enum Hardware {
    Sound(Action),
    Player(media::Control),
    Brightness { up: bool },
}

fn media_key(key: Keysym) -> Option<Hardware> {
    use Hardware::{Brightness, Player, Sound as Audio};
    Some(match key {
        Keysym::XF86_AudioRaiseVolume => Audio(Action::Step(Sound::Speaker, 5)),
        Keysym::XF86_AudioLowerVolume => Audio(Action::Step(Sound::Speaker, -5)),
        Keysym::XF86_AudioMute => Audio(Action::ToggleMute(Sound::Speaker)),
        Keysym::XF86_AudioMicMute => Audio(Action::ToggleMute(Sound::Microphone)),
        Keysym::XF86_AudioPlay | Keysym::XF86_AudioPause => Player(media::Control::PlayPause),
        Keysym::XF86_AudioNext => Player(media::Control::Next),
        Keysym::XF86_AudioPrev => Player(media::Control::Previous),
        Keysym::XF86_MonBrightnessUp => Brightness { up: true },
        Keysym::XF86_MonBrightnessDown => Brightness { up: false },
        _ => return None,
    })
}

impl Lume {
    /// Runs a shortcut that leaves the focus where it is. While its modifiers
    /// are held the application loses the keyboard, so it cannot take their
    /// release for a key of its own (menu bars open on a lone Alt).
    fn run_shortcut(&mut self, keyboard: &KeyboardHandle<Lume>, run: impl FnOnce(&mut Self)) {
        self.return_focus(keyboard);
        let before = keyboard.current_focus();
        run(self);
        if before.is_some() && holding(keyboard) && keyboard.current_focus() == before {
            keyboard.set_focus(self, None, SERIAL_COUNTER.next_serial());
            self.taken.focus = before;
        }
    }

    fn return_focus(&mut self, keyboard: &KeyboardHandle<Lume>) {
        let Some(focus) = self.taken.focus.take() else {
            return;
        };
        let shown = focus
            .surface()
            .and_then(|surface| self.window_for(&surface))
            .is_some_and(|window| self.space.elements().any(|other| *other == window));
        if shown && keyboard.current_focus().is_none() && self.shell.lock.is_none() {
            keyboard.set_focus(self, Some(focus), SERIAL_COUNTER.next_serial());
        }
    }

    fn title_action(&mut self, window: &Window) {
        match settings::TITLE_DOUBLE.get() {
            0 => self.toggle_maximize(window),
            1 => {
                if let Some(surface) = surface_of(window) {
                    self.minimize(&surface);
                }
            }
            _ => {}
        }
    }

    pub fn process_input_event<I: InputBackend>(&mut self, event: InputEvent<I>) {
        if !matches!(
            event,
            InputEvent::DeviceAdded { .. } | InputEvent::DeviceRemoved { .. }
        ) {
            self.last_input = Instant::now();
            self.globals.input.idle.notify_activity(&self.seat);
            wake();
        }
        if self.shell.lock.is_some() && !matches!(event, InputEvent::Keyboard { .. }) {
            self.lock_pointer::<I>(event);
            return;
        }
        if self.shell.screenshot.open()
            && !matches!(
                event,
                InputEvent::Keyboard { .. }
                    | InputEvent::DeviceAdded { .. }
                    | InputEvent::DeviceRemoved { .. }
            )
        {
            self.screenshot_pointer::<I>(event);
            return;
        }
        match event {
            InputEvent::Keyboard { event } => self.on_key::<I>(event),
            InputEvent::PointerMotion { event } => {
                self.absolute_pointer = false;
                self.pointer_moved::<I>(event);
            }
            InputEvent::PointerMotionAbsolute { event } => {
                self.absolute_pointer = true;
                let Some(geometry) = self
                    .space
                    .outputs()
                    .next()
                    .and_then(|output| self.space.output_geometry(output))
                else {
                    return;
                };
                let location = event.position_transformed(geometry.size) + geometry.loc.to_f64();
                if !self.pointer_locked() {
                    self.on_motion(location, event.time_msec());
                    self.activate_constraint();
                }
            }
            InputEvent::PointerButton { event } => {
                self.super_armed = false;
                // A click chooses the focus by itself.
                self.taken.focus = None;
                let Some(pointer) = self.seat.get_pointer() else {
                    return;
                };
                let serial = SERIAL_COUNTER.next_serial();
                let button = ButtonEvent {
                    button: event.button_code(),
                    state: event.state(),
                    serial,
                    time: event.time_msec(),
                };
                if event.state() == ButtonState::Pressed && !pointer.is_grabbed() {
                    self.on_press(pointer.current_location(), &button, serial);
                } else {
                    if event.state() == ButtonState::Released && self.shell.confirm.is_none() {
                        self.end_drag();
                        self.end_context_drag();
                        self.release_panel(pointer.current_location());
                        self.edit_release(pointer.current_location());
                        self.release_widget();
                        self.end_band();
                        self.release_desktop_icons();
                        self.release_menu_app(pointer.current_location());
                        self.receive_drop(pointer.current_location());
                        self.overview_release(pointer.current_location());
                    }
                    pointer.button(self, &button);
                    pointer.frame(self);
                }
            }
            InputEvent::PointerAxis { event } => {
                let Some(pointer) = self.seat.get_pointer() else {
                    return;
                };
                if self.shell.overview.open {
                    let amount = event
                        .amount_v120(Axis::Vertical)
                        .or_else(|| event.amount(Axis::Vertical))
                        .unwrap_or(0.0);
                    if amount != 0.0 {
                        self.step_desktop(if amount > 0.0 { 1 } else { -1 });
                    }
                    return;
                }
                let turned = event
                    .amount_v120(Axis::Vertical)
                    .or_else(|| event.amount(Axis::Vertical))
                    .unwrap_or(0.0);
                if turned != 0.0 && self.scroll_edit(pointer.current_location(), turned) {
                    return;
                }
                if self
                    .spot_at(pointer.current_location())
                    .is_some_and(|(_, cell)| cell.id == "volume")
                {
                    let amount = event
                        .amount_v120(Axis::Vertical)
                        .or_else(|| event.amount(Axis::Vertical))
                        .unwrap_or(0.0);
                    self.scroll_volume(amount);
                    return;
                }
                let pixels = event
                    .amount_v120(Axis::Vertical)
                    .map(|steps| steps / 120.0 * 40.0)
                    .or_else(|| event.amount(Axis::Vertical))
                    .unwrap_or(0.0);
                if self.scroll_flyout(pointer.current_location(), pixels) {
                    return;
                }
                if self.pointer_over_settings(pointer.current_location()) {
                    let pixels = event
                        .amount_v120(Axis::Vertical)
                        .map(|steps| steps / 120.0 * 24.0)
                        .or_else(|| event.amount(Axis::Vertical))
                        .unwrap_or(0.0);
                    self.scroll_prefs(pixels);
                    return;
                }
                if self.over_menu(pointer.current_location()) {
                    let pixels = event
                        .amount_v120(Axis::Vertical)
                        .map(|steps| steps / 120.0 * 64.0)
                        .or_else(|| event.amount(Axis::Vertical))
                        .unwrap_or(0.0);
                    self.shell.menu.scroll(pixels);
                    return;
                }
                let mut frame = AxisFrame::new(event.time_msec()).source(event.source());
                for axis in [Axis::Horizontal, Axis::Vertical] {
                    let sign = if settings::SCROLL.get() == 1 {
                        -1.0
                    } else {
                        1.0
                    };
                    let discrete = event.amount_v120(axis).map(|value| value * sign);
                    let amount = event
                        .amount(axis)
                        .map(|value| value * sign)
                        .unwrap_or_else(|| discrete.unwrap_or(0.0) * 15.0 / 120.0);
                    if event.source() == AxisSource::Finger && event.amount(axis) == Some(0.0) {
                        frame = frame.stop(axis);
                    }
                    if amount != 0.0 {
                        frame = frame.value(axis, amount);
                        if let Some(discrete) = discrete {
                            frame = frame.v120(axis, discrete as i32);
                        }
                    }
                }
                pointer.axis(self, frame);
                pointer.frame(self);
            }
            _ => {}
        }
    }

    fn lock_pointer<I: InputBackend>(&mut self, event: InputEvent<I>) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let location = match event {
            InputEvent::PointerMotion { event } => {
                let previous = pointer.current_location();
                self.clamp_pointer(previous, previous + event.delta())
            }
            InputEvent::PointerMotionAbsolute { event } => match self.screen() {
                Some(screen) => event.position_transformed(screen.size) + screen.loc.to_f64(),
                None => return,
            },
            InputEvent::PointerButton { event } => {
                let position = pointer.current_location();
                if event.state() == ButtonState::Pressed && !self.click_paste(position) {
                    self.click_lock(position, event.button_code() == BTN_RIGHT);
                }
                return;
            }
            _ => return,
        };
        pointer.motion(
            self,
            None,
            &MotionEvent {
                location,
                serial: SERIAL_COUNTER.next_serial(),
                time: 0,
            },
        );
        pointer.frame(self);
    }

    pub fn clamp_pointer(
        &self,
        previous: Point<f64, Logical>,
        wanted: Point<f64, Logical>,
    ) -> Point<f64, Logical> {
        let areas: Vec<_> = self
            .space
            .outputs()
            .filter_map(|output| self.space.output_geometry(output))
            .map(|area| area.to_f64())
            .collect();
        if areas.iter().any(|area| area.contains(wanted)) {
            return wanted;
        }
        let Some(area) = areas
            .iter()
            .find(|area| area.contains(previous))
            .or(areas.first())
        else {
            return wanted;
        };
        (
            wanted.x.clamp(area.loc.x, area.loc.x + area.size.w - 1.0),
            wanted.y.clamp(area.loc.y, area.loc.y + area.size.h - 1.0),
        )
            .into()
    }

    /// Whether something open in the shell takes the keys, whatever window is in
    /// front.
    pub fn shell_has_keys(&self) -> bool {
        self.shell.screenshot.open()
            || self.shell.menu.open
            || self.shell.context.is_some()
            || self.shell.flyout.is_some() && !self.picking_icon()
            || self.shell.edit.is_some()
            || self.shell.widgets.focus.is_some()
            || self.shell.overview.open
            || self.shell.switcher.is_some()
    }

    fn on_key<I: InputBackend>(&mut self, event: I::KeyboardKeyEvent) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let pressed = event.state() == KeyState::Pressed;
        let locked = self.shell.lock.is_some();
        let recording = self.settings_focused()
            && self
                .shell
                .settings
                .as_ref()
                .is_some_and(|window| window.prefs.recording_shortcut());
        let settings_keys = self.settings_focused();
        let confirming = self.shell.confirm.is_some();
        let captured = locked
            || self.shell.confirm.is_some()
            || self.settings_focused()
            || self.shell_has_keys();
        let switching = self.shell.switcher.as_ref().map(|switcher| switcher.hold);
        let mut released = false;
        let trashable = keyboard.current_focus().is_none() && self.shell.desktop.has_selection();
        let code = event.key_code();
        // The assistant's own keys also pass here.
        let shielded = self.input_forced() && event.device().id() != Hand.id();
        let (filtered, modifiers_changed) =
            keyboard.input_intercept(self, code, event.state(), |state, modifiers, key| {
                let sym = key.modified_sym().raw();
                if pressed && state.session.is_some() {
                    if (Keysym::XF86_Switch_VT_1.raw()..=Keysym::XF86_Switch_VT_12.raw())
                        .contains(&sym)
                    {
                        let vt = sym - Keysym::XF86_Switch_VT_1.raw() + 1;
                        return FilterResult::Intercept(Shortcut::Switch(vt as i32));
                    }
                    if !locked
                        && modifiers.ctrl
                        && modifiers.alt
                        && matches!(
                            key.modified_sym(),
                            Keysym::BackSpace | Keysym::Terminate_Server
                        )
                    {
                        return FilterResult::Intercept(Shortcut::Quit);
                    }
                }
                // Has to work over anything, even a menu or a question.
                if pressed
                    && state.services.development.serving()
                    && let Some(raw) = key.raw_syms().first()
                    && shortcuts::find(shortcuts::mask(modifiers), raw.raw())
                        == Some(Command::Disconnect)
                {
                    return FilterResult::Intercept(Shortcut::Cut);
                }
                // What the user types does not mix with a forced action.
                if shielded && pressed {
                    return FilterResult::Intercept(Shortcut::Shielded);
                }
                if let Some(action) = media_key(key.modified_sym()) {
                    return if pressed {
                        FilterResult::Intercept(Shortcut::Hardware(action))
                    } else {
                        FilterResult::Forward
                    };
                }
                let raw = key
                    .raw_syms()
                    .first()
                    .copied()
                    .unwrap_or(key.modified_sym());
                let mods = shortcuts::mask(modifiers);
                if matches!(raw, Keysym::Super_L | Keysym::Super_R) {
                    if pressed {
                        state.super_armed = mods & !shortcuts::SUPER == 0;
                    } else {
                        state.super_tapped = std::mem::take(&mut state.super_armed);
                    }
                } else if pressed {
                    state.super_armed = false;
                }
                if let Some(hold) = switching {
                    released = mods & hold == 0;
                }
                if !locked
                    && !confirming
                    && pressed
                    && captured
                    && !recording
                    && switching.is_none()
                    && (mods & shortcuts::SUPER != 0
                        || raw == Keysym::Print
                        || settings_keys && mods & 3 != 0)
                    && let Some(shortcut) = state.shortcut(mods, raw.raw())
                {
                    return FilterResult::Intercept(shortcut);
                }
                if locked || (pressed && captured) {
                    return FilterResult::Intercept(Shortcut::Key(key.modified_sym(), raw, mods));
                }
                if !pressed {
                    return FilterResult::Forward;
                }
                if trashable && mods == 0 && raw == Keysym::Delete {
                    return FilterResult::Intercept(Shortcut::Trash);
                }
                match state.shortcut(mods, raw.raw()) {
                    Some(shortcut) => FilterResult::Intercept(shortcut),
                    None => FilterResult::Forward,
                }
            });
        let swallowed = if pressed {
            if matches!(filtered, FilterResult::Intercept(_)) {
                self.taken.keys.insert(code);
            }
            false
        } else {
            self.taken.keys.remove(&code) && !modifiers_changed
        };
        if !pressed {
            self.services
                .global_shortcuts
                .release(code.raw(), event.time_msec());
        }
        let shortcut = match filtered {
            FilterResult::Intercept(shortcut) => Some(shortcut),
            FilterResult::Forward => {
                if !swallowed {
                    keyboard.input_forward(
                        self,
                        code,
                        event.state(),
                        SERIAL_COUNTER.next_serial(),
                        event.time_msec(),
                        modifiers_changed,
                    );
                }
                None
            }
        };
        let shortcut = match shortcut {
            Some(Shortcut::Key(key, raw, mods))
                if pressed && !recording && mods & !shortcuts::SHIFT == 0 =>
            {
                let written = self.taken.accents.write(key);
                written.map(|key| Shortcut::Key(key, raw, mods))
            }
            shortcut => shortcut,
        };
        if std::mem::take(&mut self.super_tapped) && !locked && !confirming && !recording {
            self.run_command(Command::Menu);
        }
        match shortcut {
            Some(Shortcut::Hardware(Hardware::Sound(action))) => audio::set(action),
            Some(Shortcut::Hardware(Hardware::Player(action))) => media::control(action),
            Some(Shortcut::Hardware(Hardware::Brightness { up })) => self.step_brightness(up),
            Some(Shortcut::Cut) => self.cut_assistants(),
            Some(Shortcut::Shielded) => {}
            Some(Shortcut::Trash) => self.trash_selected(),
            Some(Shortcut::Key(key, ..)) if locked => {
                if pressed {
                    self.key_lock(key);
                }
            }
            Some(Shortcut::Key(key, _, mods)) if self.shell.screenshot.open() => {
                if pressed {
                    self.screenshot_key(key, mods);
                }
            }
            Some(Shortcut::Run(command)) => {
                self.run_shortcut(&keyboard, |lume| lume.run_command(command));
            }
            Some(Shortcut::Global(mods, sym)) => {
                self.services
                    .global_shortcuts
                    .press(code.raw(), (mods, sym), event.time_msec());
            }
            Some(Shortcut::Launch(index)) => {
                self.run_shortcut(&keyboard, |lume| lume.launch(index));
            }
            Some(Shortcut::Action(index, exec)) => {
                self.run_shortcut(&keyboard, |lume| lume.launch_line(index, &exec));
            }
            Some(Shortcut::Key(key, _, mods)) if switching.is_some() => {
                if pressed {
                    match key {
                        Keysym::Tab | Keysym::ISO_Left_Tab => {
                            self.step_switcher(mods & shortcuts::SHIFT != 0);
                        }
                        Keysym::Left => self.step_switcher(true),
                        Keysym::Right => self.step_switcher(false),
                        Keysym::Return => self.finish_switch(),
                        Keysym::Escape => self.shell.switcher = None,
                        _ => {}
                    }
                }
            }
            Some(Shortcut::Key(key, ..)) if confirming => {
                if pressed {
                    match key {
                        Keysym::Return | Keysym::KP_Enter => self.accept_by_key(),
                        Keysym::Escape => self.revert_changes(),
                        _ => {}
                    }
                }
            }
            Some(Shortcut::Key(key, raw, mods)) if self.shell.overview.open => {
                if pressed {
                    match key {
                        Keysym::Escape => self.toggle_overview(),
                        Keysym::Left => self.step_desktop(-1),
                        Keysym::Right => self.step_desktop(1),
                        _ => {
                            if let Some(command) = shortcuts::find(mods, raw.raw()) {
                                self.run_command(command);
                            }
                        }
                    }
                }
            }
            Some(Shortcut::Key(Keysym::Escape, ..)) if self.shell.paste.is_some() => {
                self.shell.paste = None;
            }
            Some(Shortcut::Key(key, ..)) if self.shell.context.is_some() => {
                if key == Keysym::Escape {
                    self.shell.context = None;
                }
            }
            Some(Shortcut::Key(key, ..)) if self.shell.edit.is_some() => self.key_edit(key),
            // An open menu or flyout is above the settings window, so it types first.
            Some(Shortcut::Key(key, raw, mods))
                if settings_keys && !self.shell.menu.open && self.shell.flyout.is_none() =>
            {
                self.key_prefs(key, raw, mods);
            }
            Some(Shortcut::Key(key, ..))
                if self
                    .shell
                    .flyout
                    .as_ref()
                    .is_some_and(|flyout| flyout.kind == Kind::Launcher) =>
            {
                self.key_launcher(key);
            }
            Some(Shortcut::Key(key, ..)) if self.shell.flyout.is_some() => self.key_flyout(key),
            Some(Shortcut::Key(key, ..)) if !self.shell.menu.open => self.key_note(key),
            Some(Shortcut::Key(key, ..)) => {
                let (ctrl, shift) = self.modifiers();
                let (app, edit) = self.shell.menu.key(key, ctrl, shift);
                self.after_edit(edit);
                if let Some(app) = app {
                    self.launch(app)
                }
            }
            Some(Shortcut::Switch(vt)) => {
                if let Some(session) = &mut self.session
                    && let Err(error) = session.change_vt(vt)
                {
                    eprintln!("failed to switch terminal: {error}");
                }
            }
            Some(Shortcut::Quit) => self.ask_to_leave(),
            None => {}
        }
        if released {
            self.finish_switch();
        }
        if !holding(&keyboard) {
            self.return_focus(&keyboard);
        }
    }

    fn pointer_over_settings(&mut self, position: Point<f64, Logical>) -> bool {
        !self.over_panel(position)
            && !self.over_menu(position)
            && matches!(self.hit(position), Some(Hit::Client(window, ..)) if self.owns_settings(&window))
    }

    pub fn overlay_at(&self, position: Point<f64, Logical>) -> bool {
        self.over_panel(position)
            || self
                .popup_areas()
                .iter()
                .any(|area| area.to_f64().contains(position))
            || self
                .preview_area()
                .is_some_and(|area| area.to_f64().contains(position))
            || self.over_edit(position)
            || self.over_menu(position)
            || self
                .flyout_area()
                .is_some_and(|area| area.to_f64().contains(position))
            || self
                .context_area()
                .is_some_and(|area| area.to_f64().contains(position))
    }

    pub fn on_motion(&mut self, location: Point<f64, Logical>, time: u32) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        if self.shell.overview.open {
            self.overview_motion(location);
            pointer.motion(
                self,
                None,
                &MotionEvent {
                    location,
                    serial: SERIAL_COUNTER.next_serial(),
                    time,
                },
            );
            pointer.frame(self);
            return;
        }
        self.drag_context(location);
        let row = self.context_row(location);
        if let Some(context) = &mut self.shell.context {
            context.hover = row;
        }
        if let Some(area) = self.menu_area()
            && area.to_f64().contains(location)
        {
            let local = location.to_i32_floor::<i32>() - area.loc;
            self.shell.menu.hover(local.x, local.y);
        }
        self.reveal_panels(location);
        self.drag_panel(location);
        self.edit_motion(location);
        self.drag_widget(location);
        self.drag_band(location);
        self.drag_desktop_icons(location);
        self.drag_menu_app(location);
        self.shell.panels.hover = self.spot_at(location).map(|(spot, _)| spot);
        self.hover_flyout(location);
        self.hover_settings(location);
        let overlay = self.overlay_at(location);
        let hit = if overlay { None } else { self.hit(location) };
        let under = match &hit {
            Some(Hit::Client(_, surface, point)) => Some((surface.clone(), *point)),
            _ => None,
        };
        pointer.motion(
            self,
            under,
            &MotionEvent {
                location,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
        pointer.frame(self);

        if pointer.is_grabbed() {
            return;
        }
        if settings::FOCUS.get() == 1
            && let Some(Hit::Client(window, ..)) = &hit
            && self.focused_window().as_ref() != Some(window)
        {
            self.focus(Some(window.clone()));
        }
        self.shell.button_hover = match &hit {
            Some(Hit::Button(window, button)) => {
                surface_of(window).map(|surface| (surface, *button))
            }
            _ => None,
        };
        self.refresh_pointer();
    }

    fn on_press(&mut self, position: Point<f64, Logical>, event: &ButtonEvent, serial: Serial) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let secondary = event.button == BTN_RIGHT;
        if self.shell.overview.open {
            self.overview_press(position);
            return;
        }
        if self.click_paste(position) {
            return;
        }
        if self.shell.context.is_none() && self.click_preview(position) {
            return;
        }
        self.shell.panels.preview = None;
        if self.click_indicator(position) || self.click_mark(position) {
            return;
        }
        if self.shell.confirm.is_some() {
            self.click_confirm(position);
            return;
        }
        self.leave_note();
        if !self.icon_selected_at(position) {
            self.shell.desktop.deselect();
        }

        if let Some(area) = self.context_area() {
            if area.to_f64().contains(position) {
                self.click_context(position);
                return;
            }
            self.shell.context = None;
        }
        if self.shell.edit.is_some() && self.edit_press(position, secondary) {
            return;
        }
        if !secondary && self.click_popup(position) {
            return;
        }
        if let Some(area) = self.flyout_area() {
            if area.to_f64().contains(position) {
                if secondary {
                    if self.press_field(position) {
                        self.offer_paste(position.to_i32_round());
                    }
                    return;
                }
                self.click_flyout(position);
                return;
            }
            if !self.over_panel(position) {
                self.close_flyout();
            }
        }
        if self.over_panel(position) {
            if secondary {
                self.context_panel(position);
            } else {
                self.press_panel(position);
            }
            return;
        }
        if let Some(area) = self.menu_area() {
            if area.to_f64().contains(position) {
                let local = position.to_i32_floor::<i32>() - area.loc;
                let font = self.shell.art.font.as_ref();
                if self.shell.menu.click_search(font, local.x, local.y) {
                    if secondary {
                        self.offer_paste(position.to_i32_round());
                    }
                    return;
                }
                match self.shell.menu.click(local.x, local.y, secondary) {
                    Some(Choice::Launch(app)) => {
                        let id = self.shell.menu.id(app).to_string();
                        self.press_menu_app(id, position);
                    }
                    Some(Choice::Power(action)) => self.run_power(action),
                    Some(Choice::Options(app)) => {
                        let id = self.shell.menu.id(app).to_string();
                        self.open_context(Target::App(id), position.to_i32_round(), false);
                    }
                    None => {}
                }
                return;
            }
            if !self.over_panel(position) {
                self.shell.menu.open = false;
            }
        }
        match self.hit(position) {
            Some(Hit::Button(window, button)) => {
                self.focus(Some(window.clone()));
                match button {
                    Button::Minimize => {
                        if let Some(surface) = surface_of(&window) {
                            self.minimize(&surface);
                        }
                    }
                    Button::Maximize => self.toggle_maximize(&window),
                    Button::Close => self.begin_close(window),
                }
            }
            Some(Hit::Title(window)) => {
                self.focus(Some(window.clone()));
                if secondary {
                    self.open_context(Target::Window(window), position.to_i32_round(), false);
                    return;
                }
                let Some(surface) = surface_of(&window) else {
                    return;
                };
                if self.is_double_click(&surface, position) {
                    self.title_action(&window);
                    return;
                }
                pointer.button(self, event);
                let start = GrabStartData {
                    focus: None,
                    button: event.button,
                    location: position,
                };
                self.start_move(window, start, serial);
                pointer.frame(self);
            }
            Some(Hit::Edge(window, edges)) => {
                self.focus(Some(window.clone()));
                pointer.button(self, event);
                let start = GrabStartData {
                    focus: None,
                    button: event.button,
                    location: position,
                };
                self.start_resize(window, edges, start, serial);
                pointer.frame(self);
            }
            Some(Hit::Client(window, ..)) if self.owns_settings(&window) => {
                self.focus(Some(window));
                self.click_settings(position, secondary);
            }
            hit => {
                let window = match hit {
                    Some(Hit::Client(window, ..)) => Some(window),
                    _ => None,
                };
                let desktop = window.is_none();
                self.focus(window);
                if desktop && let Some(index) = self.desktop_icon_at(position) {
                    if secondary {
                        self.select_for_menu(index);
                        if let Some(path) = self.desktop_entry_path(index) {
                            self.open_context(Target::File(path), position.to_i32_round(), false);
                        }
                    } else {
                        self.press_desktop_icon(index, position);
                    }
                    return;
                }
                if desktop && let Some(id) = self.widget_at(position) {
                    if secondary {
                        self.open_context(Target::Widget(id), position.to_i32_round(), false);
                    } else {
                        self.press_widget(id, position);
                    }
                    return;
                }
                if desktop && secondary {
                    self.open_context(Target::Desktop, position.to_i32_round(), false);
                    return;
                }
                if desktop {
                    self.start_band(position);
                }
                pointer.button(self, event);
                pointer.frame(self);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dead_key_joins_the_next_letter() {
        let mut accents = Accents::default();
        assert_eq!(accents.write(Keysym::a), Some(Keysym::a));
        if !matches!(accents.state, Some(Some(_))) {
            // No tables on this system.
            return;
        }
        assert_eq!(accents.write(Keysym::dead_tilde), None);
        assert_eq!(accents.write(Keysym::a), Some(Keysym::atilde));
        assert_eq!(accents.write(Keysym::dead_acute), None);
        // Shift between them changes nothing.
        assert_eq!(accents.write(Keysym::Shift_L), Some(Keysym::Shift_L));
        assert_eq!(accents.write(Keysym::E), Some(Keysym::Eacute));
        assert_eq!(accents.write(Keysym::Return), Some(Keysym::Return));
    }
}
