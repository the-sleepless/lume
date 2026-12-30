//! The pointer and the keyboard of an assistant. Events go through the same
//! path as those of the devices, one step for each frame, so that the user sees
//! them and can take over at any moment.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use smithay::{
    backend::input::{
        Axis, AxisRelativeDirection, AxisSource, ButtonState, Device, DeviceCapability, Event,
        InputBackend, InputEvent, KeyState, KeyboardKeyEvent, Keycode, PointerAxisEvent,
        PointerButtonEvent, PointerMotionEvent, UnusedEvent,
    },
    desktop::Window,
    input::keyboard::{Keysym, xkb},
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    utils::{Logical, Point},
    wayland::text_input::TextInputSeat,
};

use crate::{
    core::{
        loan::AROUND,
        typing::{Keys, RETURN, TAB, american, inserting},
        wake::wake,
        xwayland::{Focus, surface_of},
    },
    services::development::Request,
    state::Lume,
};

/// After the user touched something, the assistant waits this long.
const THEIRS: Duration = Duration::from_millis(1500);
/// Frames that a visible move takes.
const GLIDE: u32 = 3;
/// Those of a drag, which some applications only notice after several.
const DRAG: u32 = 10;
/// The most time for windows to react before the answer tells what changed.
const SETTLE: Duration = Duration::from_millis(25);
/// GTK 4 answers before it does what an element was asked to do, 250 ms later.
/// A key sent meanwhile would pass in front of the click.
const PRESSED: Duration = Duration::from_millis(300);
/// After a window opens, drawing and then nothing for this long is its reaction.
const QUIET: Duration = Duration::from_millis(80);
/// For a window that just opened to draw what it has.
const FIRST: Duration = Duration::from_secs(1);
const ANOTHER: &str = "another window came to the front, so this stopped half way. Look before \
                       going on";
pub const BUSY: &str = "the user is using the mouse or keyboard. Wait a little, or ask them";
const SECRET_FIELD: &str = "passwords are only for the user to type";
const LONGEST_TEXT: usize = 4000;
const SHIFT: u32 = 42;
/// Keys that write in any keyboard. Typed characters take their places, because
/// some applications also look at where a key is.
const PLACES: [std::ops::RangeInclusive<u32>; 4] = [2..=11, 16..=27, 30..=41, 43..=53];
/// Keys sent in one frame, so that a long text can be stopped.
pub const BURST: usize = 60;
/// How long an application may take to say that its field takes text.
const FIELD: Duration = Duration::from_millis(250);
/// A paste is read a little after the keys.
const PASTE: Duration = Duration::from_millis(500);
/// A text that the user interrupts has to end some time.
const LONG: Duration = Duration::from_secs(60);
/// A turn of the camera, unless a time is given, and the longest of it and of
/// keys that are held, in seconds.
const LOOK: f64 = 0.3;
const HELD: f64 = 10.0;
/// The most a mouse moves in one look, in its own counts.
const FAR: f64 = 100_000.0;

/// Where events of assistants come from.
pub struct Assistant;

#[derive(PartialEq, Eq, Hash)]
pub struct Hand;

impl Device for Hand {
    fn id(&self) -> String {
        "assistant".into()
    }

    fn name(&self) -> String {
        "Assistant".into()
    }

    fn has_capability(&self, capability: DeviceCapability) -> bool {
        matches!(
            capability,
            DeviceCapability::Keyboard | DeviceCapability::Pointer
        )
    }

    fn usb_id(&self) -> Option<(u32, u32)> {
        None
    }

    fn syspath(&self) -> Option<std::path::PathBuf> {
        None
    }
}

/// An event with the time it happened, in microseconds.
pub struct Moment<T>(u64, T);

impl<T> Event<Assistant> for Moment<T> {
    fn time(&self) -> u64 {
        self.0
    }

    fn device(&self) -> Hand {
        Hand
    }
}

pub struct Key(u32, bool);
pub struct Button(u32, bool);
pub struct Turn(Axis, f64);
/// A movement of the mouse, as a mouse tells it.
pub struct Motion(f64, f64);

impl PointerMotionEvent<Assistant> for Moment<Motion> {
    fn delta_x(&self) -> f64 {
        self.1.0
    }

    fn delta_y(&self) -> f64 {
        self.1.1
    }

    fn delta_x_unaccel(&self) -> f64 {
        self.1.0
    }

    fn delta_y_unaccel(&self) -> f64 {
        self.1.1
    }
}

impl KeyboardKeyEvent<Assistant> for Moment<Key> {
    fn key_code(&self) -> Keycode {
        // xkb counts from 8.
        (self.1.0 + 8).into()
    }

    fn state(&self) -> KeyState {
        if self.1.1 {
            KeyState::Pressed
        } else {
            KeyState::Released
        }
    }

    fn count(&self) -> u32 {
        1
    }
}

impl PointerButtonEvent<Assistant> for Moment<Button> {
    fn button_code(&self) -> u32 {
        self.1.0
    }

    fn state(&self) -> ButtonState {
        if self.1.1 {
            ButtonState::Pressed
        } else {
            ButtonState::Released
        }
    }
}

impl PointerAxisEvent<Assistant> for Moment<Turn> {
    fn amount(&self, axis: Axis) -> Option<f64> {
        (axis == self.1.0).then_some(self.1.1 * 15.0)
    }

    fn amount_v120(&self, axis: Axis) -> Option<f64> {
        (axis == self.1.0).then_some(self.1.1 * 120.0)
    }

    fn source(&self) -> AxisSource {
        AxisSource::Wheel
    }

    fn relative_direction(&self, _axis: Axis) -> AxisRelativeDirection {
        AxisRelativeDirection::Identical
    }
}

impl InputBackend for Assistant {
    type Device = Hand;
    type KeyboardKeyEvent = Moment<Key>;
    type PointerAxisEvent = Moment<Turn>;
    type PointerButtonEvent = Moment<Button>;
    type PointerMotionEvent = Moment<Motion>;
    type PointerMotionAbsoluteEvent = UnusedEvent;
    type GestureSwipeBeginEvent = UnusedEvent;
    type GestureSwipeUpdateEvent = UnusedEvent;
    type GestureSwipeEndEvent = UnusedEvent;
    type GesturePinchBeginEvent = UnusedEvent;
    type GesturePinchUpdateEvent = UnusedEvent;
    type GesturePinchEndEvent = UnusedEvent;
    type GestureHoldBeginEvent = UnusedEvent;
    type GestureHoldEndEvent = UnusedEvent;
    type TouchDownEvent = UnusedEvent;
    type TouchUpEvent = UnusedEvent;
    type TouchMotionEvent = UnusedEvent;
    type TouchCancelEvent = UnusedEvent;
    type TouchFrameEvent = UnusedEvent;
    type TabletToolAxisEvent = UnusedEvent;
    type TabletToolProximityEvent = UnusedEvent;
    type TabletToolTipEvent = UnusedEvent;
    type TabletToolButtonEvent = UnusedEvent;
    type SwitchToggleEvent = UnusedEvent;
    type SpecialEvent = ();
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Glides from where the pointer is, in so many frames.
    Move(Point<f64, Logical>, u32),
    Button(u32, bool),
    Turn(bool, f64),
    /// Moves the mouse by so much, over so long, wherever the cursor is.
    Look(f64, f64, Duration),
    Key(u32, bool),
    Keymap(String),
    /// Writes a text the best way for the field in front.
    Write(String),
    /// Waits for the field to say that it takes text, until this moment.
    Field(String, Instant),
    /// Gives text to the field, as an input method does.
    Insert(String),
    /// Puts back what was in the clipboard.
    Unpaste,
    /// Back to the user's keyboard.
    Restore,
    Wait(Duration),
}

/// What an assistant is doing, with the request it answers in the end.
pub struct Gesture {
    request: Request,
    steps: VecDeque<Step>,
    glide: Option<(Point<f64, Logical>, u32)>,
    /// When a look began, and how much of it was moved.
    look: Option<(Instant, f64, f64)>,
    until: Option<Instant>,
    /// What is pressed, to let go of if it stops half way.
    keys: Vec<u32>,
    buttons: Vec<u32>,
    foreign: bool,
    /// The application was told of an input method, which has to leave.
    entered: bool,
    /// The only window that may get what is written.
    target: Option<Window>,
    /// The keyboard is with the user again, for a while.
    paused: bool,
    drained: bool,
    before: Windows,
}

impl Gesture {
    /// Whether it can stop here and go on later: nothing is pressed, and what
    /// is left are keys.
    fn can_pause(&self) -> bool {
        let keys = |step: &Step| matches!(step, Step::Key(..) | Step::Wait(_));
        self.keys.is_empty()
            && self.buttons.is_empty()
            && !self.foreign
            && self.steps.len() > BURST
            && self.steps.iter().all(keys)
    }
}

/// An answer that waits for windows to react.
pub struct Settling {
    request: Request,
    /// Where something was done, when it was not the window in front.
    behind: Option<u32>,
    before: Windows,
    since: Instant,
    until: Instant,
    /// Waits for a window to open.
    opening: bool,
    /// Takes all its time, however quiet the window is.
    whole: bool,
}

impl Settling {
    pub fn cancelled(&self) -> bool {
        self.request.ticket.cancelled()
    }

    /// Whether the window in front, which last drew at `drawn`, has reacted.
    fn done(&self, drawn: Option<Instant>, now: Instant) -> bool {
        let quiet = drawn.is_some_and(|drawn| drawn > self.since && now >= drawn + QUIET);
        now >= self.until || quiet && !self.opening && !self.whole
    }
}

/// The windows there were, to tell what changed.
pub type Windows = (Option<u64>, Vec<(u64, String)>);

/// The steps of `ctrl+shift+t`: a list of names, the last one the key.
pub fn combination(
    text: &str,
    find: impl Fn(Keysym, bool) -> Option<(u32, bool)>,
) -> Result<Vec<Step>, String> {
    let mut parts: Vec<&str> = text.split('+').map(str::trim).collect();
    // "ctrl++" is the plus key.
    if text.ends_with('+') {
        parts.truncate(parts.len().saturating_sub(2));
        parts.push("plus");
    }
    let key = parts.pop().filter(|key| !key.is_empty()).ok_or("no key")?;
    let mut held = Vec::new();
    for part in parts {
        held.push(match part.to_lowercase().as_str() {
            "ctrl" | "control" => 29,
            "shift" => SHIFT,
            "alt" => 56,
            "super" | "meta" | "win" => 125,
            "altgr" => 100,
            other => {
                return Err(format!(
                    "{other} cannot be held: use ctrl, shift, alt or super"
                ));
            }
        });
    }
    let name = match key.to_lowercase().as_str() {
        "enter" => "Return".to_string(),
        "esc" => "Escape".to_string(),
        "backspace" => "BackSpace".to_string(),
        "del" => "Delete".to_string(),
        "pageup" => "Prior".to_string(),
        "pagedown" => "Next".to_string(),
        "ctrl" | "control" => "Control_L".to_string(),
        "alt" => "Alt_L".to_string(),
        "super" | "meta" | "win" => "Super_L".to_string(),
        "shift" => "Shift_L".to_string(),
        // Shift is held by name, not by writing a capital letter.
        letter if letter.chars().count() == 1 => letter.to_string(),
        _ => key.to_string(),
    };
    let sym = match name.chars().collect::<Vec<_>>().as_slice() {
        [letter] => xkb::utf32_to_keysym(*letter as u32),
        _ => xkb::keysym_from_name(&name, xkb::KEYSYM_CASE_INSENSITIVE),
    };
    if held.contains(&29) && held.contains(&56) && (0xffbe..=0xffc9).contains(&sym.raw()) {
        return Err("another terminal of the system would hide this session".into());
    }
    let commanding = held.iter().any(|code| *code != SHIFT);
    let (code, shifted) = find(sym, commanding).ok_or(format!(
        "this keyboard has no key {key}: to write it, use text"
    ))?;
    // Where digits need Shift, as in French, Ctrl+1 is still without it.
    let digit = commanding && key.chars().all(|c| c.is_ascii_digit());
    if shifted && !digit && !held.contains(&SHIFT) {
        held.push(SHIFT);
    }
    let press = held.iter().map(|code| Step::Key(*code, true));
    let release = held.iter().rev().map(|code| Step::Key(*code, false));
    Ok(press
        .chain([Step::Key(code, true), Step::Key(code, false)])
        .chain(release)
        .collect())
}

/// The steps that write a text on any keyboard: each part of it brings a keymap
/// with its own characters.
pub fn writing(text: &str) -> Vec<Step> {
    let places: Vec<u32> = PLACES.into_iter().flatten().collect();
    let mut steps = Vec::new();
    let mut rest: Vec<char> = text.chars().collect();
    while !rest.is_empty() {
        let mut known: Vec<char> = Vec::new();
        let mut keys = Vec::new();
        for &letter in &rest {
            let code = match letter {
                '\n' => RETURN,
                '\t' => TAB,
                letter => {
                    let index = known.iter().position(|other| *other == letter);
                    let index = index.unwrap_or(known.len());
                    if index == places.len() {
                        break;
                    }
                    if index == known.len() {
                        known.push(letter);
                    }
                    places[index]
                }
            };
            keys.push(code);
        }
        rest.drain(..keys.len());
        let pairs: Vec<_> = places.iter().copied().zip(known).collect();
        steps.push(Step::Keymap(keymap(&pairs)));
        for code in keys {
            steps.extend([Step::Key(code, true), Step::Key(code, false)]);
        }
    }
    steps.push(Step::Restore);
    steps
}

fn keymap(pairs: &[(u32, char)]) -> String {
    let mut codes = format!("<RTRN> = {}; <TAB> = {};", RETURN + 8, TAB + 8);
    let mut symbols = "key <RTRN> { [ Return ] }; key <TAB> { [ Tab ] };".to_string();
    for (code, letter) in pairs {
        codes.push_str(&format!("<K{code}> = {};", code + 8));
        symbols.push_str(&format!("key <K{code}> {{ [ U{:04X} ] }};", *letter as u32));
    }
    format!(
        "xkb_keymap {{ xkb_keycodes \"lume\" {{ minimum = 8; maximum = 255; {codes} }}; \
         xkb_types \"lume\" {{ include \"complete\" }}; \
         xkb_compatibility \"lume\" {{ include \"complete\" }}; \
         xkb_symbols \"lume\" {{ {symbols} }}; }};"
    )
}

fn point(value: &Value) -> Option<Point<f64, Logical>> {
    let numbers = value.as_array().filter(|list| list.len() == 2)?;
    Some((numbers[0].as_f64()?, numbers[1].as_f64()?).into())
}

fn seconds(value: &Value, otherwise: f64) -> Result<Duration, String> {
    let seconds = match value {
        Value::Null => otherwise,
        value => value
            .as_f64()
            .filter(|seconds| (0.0..=HELD).contains(seconds))
            .ok_or(format!("from 0 to {HELD} seconds"))?,
    };
    Ok(Duration::from_secs_f64(seconds))
}

/// The keys of several combinations pressed together, with `inside` done while
/// they are down.
pub fn holding(combined: Vec<Step>, inside: Vec<Step>) -> Vec<Step> {
    let (mut down, mut up): (Vec<Step>, Vec<Step>) = combined
        .into_iter()
        .partition(|step| matches!(step, Step::Key(_, true)));
    up.reverse();
    down.extend(inside);
    down.extend(up);
    down
}

fn button_of(arguments: &Value) -> Result<u32, String> {
    match arguments["button"].as_str().unwrap_or("left") {
        "left" => Ok(0x110),
        "right" => Ok(0x111),
        "middle" => Ok(0x112),
        _ => Err("button is left, right or middle".into()),
    }
}

fn glide(to: Point<f64, Logical>) -> Step {
    Step::Move(to, GLIDE)
}

/// A click at `at`, or where the pointer is.
pub fn click(at: Option<Point<f64, Logical>>, button: u32, times: u64) -> Vec<Step> {
    let mut steps: Vec<Step> = at.map(glide).into_iter().collect();
    for _ in 0..times.clamp(1, 3) {
        steps.extend([Step::Button(button, true), Step::Button(button, false)]);
    }
    steps
}

pub fn pointer_steps(arguments: &Value) -> Result<Vec<Step>, String> {
    let at = match &arguments["at"] {
        Value::Null => None,
        value => Some(point(value).ok_or("at is [x, y]")?),
    };
    let button = button_of(arguments)?;
    Ok(match arguments["action"].as_str().unwrap_or_default() {
        "move" => vec![glide(at.ok_or("move needs at")?)],
        "look" => {
            let by = point(&arguments["by"])
                .filter(|by| by.x.abs() <= FAR && by.y.abs() <= FAR)
                .ok_or("look needs by: [right, down], in counts of a mouse")?;
            let over = seconds(&arguments["seconds"], LOOK)?;
            vec![Step::Look(by.x, by.y, over)]
        }
        "click" => click(at, button, 1),
        "double" => click(at, button, 2),
        "drag" => {
            let to = point(&arguments["to"]).ok_or("drag needs to: [x, y]")?;
            let mut steps: Vec<Step> = at.map(glide).into_iter().collect();
            steps.extend([
                Step::Button(button, true),
                Step::Move(to, DRAG),
                Step::Button(button, false),
            ]);
            steps
        }
        "scroll" => {
            let by = arguments["by"]
                .as_i64()
                .filter(|by| (-50..=50).contains(by));
            let by = by.ok_or("scroll needs by: steps of the wheel, down is positive")?;
            let across = arguments["across"].as_bool().unwrap_or(false);
            let step = if by < 0 { -1.0 } else { 1.0 };
            at.map(glide)
                .into_iter()
                .chain((0..by.unsigned_abs()).map(|_| Step::Turn(across, step)))
                .collect()
        }
        _ => return Err("action is move, click, double, drag, scroll or look".into()),
    })
}

impl Lume {
    /// Whether the action in front goes on whatever the user touches.
    pub fn front_has_priority(&self) -> bool {
        self.assistants
            .gesture
            .as_ref()
            .is_some_and(|gesture| gesture.request.priority)
    }

    /// A device of the user was used.
    pub fn user_acted<I: InputBackend>(&mut self, event: &InputEvent<I>) {
        if !matches!(
            event,
            InputEvent::DeviceAdded { .. } | InputEvent::DeviceRemoved { .. }
        ) {
            self.assistants.theirs = Some(Instant::now());
            self.user_comes(matches!(event, InputEvent::Keyboard { .. }));
            // Before their event does anything: what was held must not follow it.
            if let Some(mut gesture) = self.assistants.gesture.take() {
                self.let_go(&mut gesture);
                self.end_loan();
                gesture
                    .request
                    .refuse("the user took the mouse or keyboard, so this stopped half way");
            }
        }
    }

    pub fn user_is_busy(&self) -> bool {
        self.assistants
            .theirs
            .is_some_and(|since| since.elapsed() < THEIRS)
    }

    /// The key of the user's keyboard that gives a symbol, and whether it needs
    /// Shift. For a combination, `commanding`, a letter that the layout does not
    /// have is taken from the user's other layouts or from its American place.
    fn key_for(&mut self, sym: Keysym, commanding: bool) -> Option<(u32, bool)> {
        let keyboard = self.seat.get_keyboard()?;
        let found = keyboard.with_xkb_state(self, |context| {
            let held = context.xkb().lock().ok()?;
            let active = held.active_layout().0;
            // SAFETY: neither reference outlives this closure.
            let keymap = unsafe { held.keymap() };
            let others = (0..keymap.num_layouts()).filter(|layout| commanding && *layout != active);
            let places = [active]
                .into_iter()
                .chain(others)
                .flat_map(|layout| [(layout, 0), (layout, 1)]);
            places.into_iter().find_map(|(layout, level)| {
                (keymap.min_keycode().raw()..=keymap.max_keycode().raw())
                    .find(|code| {
                        let syms = keymap.key_get_syms_by_level((*code).into(), layout, level);
                        syms == [sym]
                    })
                    .and_then(|code| Some((code.checked_sub(8)?, level == 1)))
            })
        });
        found.or_else(|| Some((american(sym).filter(|_| commanding)?, false)))
    }

    /// The steps of a request, or why it cannot be done.
    pub fn plan(&mut self, request: &Request) -> Result<Vec<Step>, String> {
        let arguments = &request.arguments;
        match request.tool.as_str() {
            "pointer" => {
                let steps = pointer_steps(arguments)?;
                match arguments["keys"].as_str() {
                    Some(keys) if arguments["action"] == "look" => {
                        Ok(holding(self.press(keys)?, steps))
                    }
                    Some(_) => Err("keys only go with look".into()),
                    None => Ok(steps),
                }
            }
            "keys" => {
                let keys = arguments["keys"].as_str().ok_or("keys is needed")?;
                if arguments["hold"].is_null() {
                    return self.press(keys);
                }
                let time = seconds(&arguments["hold"], 0.0)?;
                Ok(holding(self.press(keys)?, vec![Step::Wait(time)]))
            }
            "text" => {
                let text = arguments["text"].as_str().ok_or("text is needed")?;
                self.write_steps(text)
            }
            _ => Err("there is no such tool".into()),
        }
    }

    /// The steps of combinations with spaces between them.
    pub fn press(&mut self, keys: &str) -> Result<Vec<Step>, String> {
        let mut steps = Vec::new();
        for combined in keys.split_whitespace().take(50) {
            let lume = std::cell::RefCell::new(&mut *self);
            steps.extend(combination(combined, |sym, commanding| {
                lume.borrow_mut().key_for(sym, commanding)
            })?);
        }
        Ok(steps)
    }

    pub fn write_steps(&self, text: &str) -> Result<Vec<Step>, String> {
        if text.chars().count() > LONGEST_TEXT {
            return Err(format!("at most {LONGEST_TEXT} characters at a time"));
        }
        if text
            .chars()
            .any(|c| c.is_control() && !"\n\t\r".contains(c))
        {
            return Err("text has control characters: use keys".into());
        }
        Ok(vec![Step::Write(
            text.replace("\r\n", "\n").replace('\r', "\n"),
        )])
    }

    /// How to write in what has the keyboard now.
    fn ways_to_write(&mut self, gesture: &mut Gesture, text: String) -> Vec<Step> {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return Vec::new();
        };
        match keyboard.current_focus() {
            _ if self.shell_has_keys() => writing(&text),
            None => writing(&text),
            Some(Focus::X11(_)) => self.write_x11(text),
            Some(Focus::Wayland(_)) => {
                let input = self.seat.text_input();
                let mut speaks = input.field().is_some();
                input.with_focused_text_input(|_, _| speaks = true);
                if !speaks {
                    return writing(&text);
                }
                if input.field().is_none() {
                    // An input method of the user already did this.
                    input.enter();
                    gesture.entered = true;
                }
                vec![Step::Field(text, Instant::now() + FIELD)]
            }
        }
    }

    /// X11 applications hear of another keymap too late, so only the keys of the
    /// user's are used, and what these do not have is pasted.
    fn write_x11(&mut self, text: String) -> Vec<Step> {
        let keyboard = self.seat.get_keyboard();
        let typed = keyboard.and_then(|keyboard| {
            keyboard.with_xkb_state(self, |context| {
                let held = context.xkb().lock().ok()?;
                // SAFETY: neither reference outlives this closure.
                let keymap = unsafe { held.keymap() };
                Keys::of(keymap, held.active_layout().0).typing(&text)
            })
        });
        if let Some(steps) = typed {
            return steps;
        }
        self.lend_clipboard(text);
        let mut steps = self.press("ctrl+v").unwrap_or_default();
        steps.extend([Step::Wait(PASTE), Step::Unpaste]);
        steps
    }

    /// The ids and titles of the windows, and which one is in front.
    pub fn windows_now(&mut self) -> Windows {
        let focused = self.focused_window();
        let open = self.windows.open.clone();
        let mut list = Vec::new();
        let mut front = None;
        for window in &open {
            let id = u64::from(self.assistants.known.id(window));
            if focused.as_ref() == Some(window) {
                front = Some(id);
            }
            list.push((id, crate::shell::decor::title_and_app(window).0));
        }
        (front, list)
    }

    /// Does the steps and answers the request with what changed.
    /// With a `target`, no key goes to another window.
    pub fn begin_gesture(&mut self, request: Request, steps: Vec<Step>, target: Option<Window>) {
        if self.assistants.gesture.is_some() {
            return request.refuse("another action is still going on");
        }
        // During a loan, what the user types is kept for them.
        if request.priority {
            self.let_go_of_user();
        } else if self.assistants.loan.is_none() && self.user_is_busy() {
            return request.refuse(BUSY);
        }
        let before = match &self.assistants.loan {
            Some(loan) => loan.before.clone(),
            None => self.windows_now(),
        };
        self.assistants.gesture = Some(Gesture {
            request,
            steps: self.around(steps).into(),
            glide: None,
            look: None,
            until: None,
            keys: Vec::new(),
            buttons: Vec::new(),
            foreign: false,
            entered: false,
            target,
            paused: false,
            drained: false,
            before,
        });
        wake();
    }

    pub fn advance_gesture(&mut self) {
        let Some(mut gesture) = self.assistants.gesture.take() else {
            return;
        };
        let stop = if !self.services.development.serving() {
            Some("the server was turned off")
        } else {
            self.private_in_sight()
        };
        if let Some(reason) = stop {
            self.let_go(&mut gesture);
            return gesture.request.refuse(reason);
        }
        wake();
        if gesture.until.is_some_and(|until| Instant::now() < until) {
            self.assistants.gesture = Some(gesture);
            return;
        }
        gesture.until = None;
        if gesture.paused {
            // The user got their keyboard back in the middle of a long text.
            let window = gesture.target.clone();
            let waited = gesture.request.since.elapsed();
            if self.user_is_busy() || self.user_holds() {
                if waited > LONG {
                    self.let_go(&mut gesture);
                    return gesture.request.refuse(BUSY);
                }
                self.assistants.gesture = Some(gesture);
                return;
            }
            if let Some(window) = window
                && let Err(error) = self.lend(&gesture.request, &window, false)
            {
                self.let_go(&mut gesture);
                return gesture.request.refuse(&error);
            }
            gesture.paused = false;
            gesture.until = Some(Instant::now() + AROUND);
            self.assistants.gesture = Some(gesture);
            return;
        }
        if !gesture.request.priority
            && self.is_missed()
            && gesture.target.is_some()
            && gesture.can_pause()
        {
            if gesture.drained {
                (gesture.paused, gesture.drained) = (true, false);
                self.end_loan();
            } else {
                // The window still has to get the last keys.
                gesture.drained = true;
                gesture.until = Some(Instant::now() + AROUND);
            }
            self.assistants.gesture = Some(gesture);
            return;
        }
        let mut burst = 0;
        while let Some(step) = gesture.steps.pop_front() {
            burst += 1;
            let writes = matches!(
                step,
                Step::Key(_, true) | Step::Write(_) | Step::Field(..) | Step::Insert(_)
            );
            if writes
                && let Some(target) = &gesture.target
                && !self.is_front(target)
            {
                self.let_go(&mut gesture);
                return gesture.request.refuse(ANOTHER);
            }
            let pause = match self.do_step(&mut gesture, step) {
                Ok(pause) => pause,
                Err(reason) => {
                    self.let_go(&mut gesture);
                    return gesture.request.refuse(reason);
                }
            };
            if pause || burst >= BURST {
                self.assistants.gesture = Some(gesture);
                return;
            }
        }
        self.let_go(&mut gesture);
        let lent = self
            .assistants
            .loan
            .as_ref()
            .map(|loan| loan.window.clone());
        self.end_loan();
        match lent {
            Some(window) => self.settle_behind(gesture.request, gesture.before, &window),
            None => self.settle(gesture.request, gesture.before, None),
        }
    }

    /// A button of the user, as if they pressed or let it go now.
    pub fn press_again(&mut self, button: u32, down: bool) {
        let time = self.start_time.elapsed().as_micros() as u64;
        let event = Moment(time, Button(button, down));
        self.process_input_event::<Assistant>(InputEvent::PointerButton { event });
    }

    /// A key of the user that waited, as if they pressed it now.
    pub fn type_again(&mut self, code: u32, down: bool) {
        let time = self.start_time.elapsed().as_micros() as u64;
        let event = Moment(time, Key(code, down));
        self.process_input_event::<Assistant>(InputEvent::Keyboard { event });
    }

    /// Does a step, or a part of it. Returns whether the rest waits for the
    /// next frame, or why it cannot go on.
    fn do_step(&mut self, gesture: &mut Gesture, step: Step) -> Result<bool, &'static str> {
        let time = self.start_time.elapsed().as_micros() as u64;
        match step {
            Step::Move(to, frames) => {
                let Some(pointer) = self.seat.get_pointer() else {
                    return Ok(false);
                };
                let (from, done) = gesture
                    .glide
                    .take()
                    .unwrap_or((pointer.current_location(), 0));
                let done = done + 1;
                let part = f64::from(done) / f64::from(frames);
                // Slower at both ends, as a hand.
                let part = part * part * (3.0 - 2.0 * part);
                let at = Point::from((
                    from.x + (to.x - from.x) * part,
                    from.y + (to.y - from.y) * part,
                ));
                self.on_motion(at, (time / 1000) as u32);
                if done < frames {
                    gesture.glide = Some((from, done));
                    gesture.steps.push_front(step);
                }
                return Ok(true);
            }
            Step::Button(button, down) => {
                if down {
                    gesture.buttons.push(button);
                } else {
                    gesture.buttons.retain(|held| *held != button);
                }
                let event = Moment(time, Button(button, down));
                self.process_input_event::<Assistant>(InputEvent::PointerButton { event });
                return Ok(true);
            }
            Step::Turn(across, amount) => {
                let axis = if across {
                    Axis::Horizontal
                } else {
                    Axis::Vertical
                };
                let event = Moment(time, Turn(axis, amount));
                self.process_input_event::<Assistant>(InputEvent::PointerAxis { event });
                return Ok(true);
            }
            Step::Key(code, down) => {
                if down {
                    gesture.keys.push(code);
                } else {
                    gesture.keys.retain(|held| *held != code);
                }
                let event = Moment(time, Key(code, down));
                self.process_input_event::<Assistant>(InputEvent::Keyboard { event });
            }
            Step::Look(x, y, over) => {
                let (since, moved_x, moved_y) =
                    gesture.look.take().unwrap_or((Instant::now(), 0.0, 0.0));
                let part = match over.is_zero() {
                    true => 1.0,
                    false => (since.elapsed().as_secs_f64() / over.as_secs_f64()).min(1.0),
                };
                let motion = Motion(x * part - moved_x, y * part - moved_y);
                if motion.0 != 0.0 || motion.1 != 0.0 {
                    let event = Moment(time, motion);
                    self.process_input_event::<Assistant>(InputEvent::PointerMotion { event });
                }
                if part < 1.0 {
                    gesture.look = Some((since, x * part, y * part));
                    gesture.steps.push_front(step);
                }
                return Ok(true);
            }
            Step::Keymap(keymap) => {
                if let Some(keyboard) = self.seat.get_keyboard() {
                    gesture.foreign = true;
                    if let Err(error) = keyboard.set_keymap_from_string(self, keymap) {
                        eprintln!("assistant: {error:?}");
                        gesture.steps.clear();
                    }
                }
            }
            Step::Restore => self.restore_keymap(gesture),
            Step::Write(text) => {
                for step in self.ways_to_write(gesture, text).into_iter().rev() {
                    gesture.steps.push_front(step);
                }
            }
            Step::Field(text, until) => {
                let steps = match self.seat.text_input().field() {
                    Some(true) => return Err(SECRET_FIELD),
                    Some(false) => inserting(&text),
                    None if Instant::now() < until => vec![Step::Field(text, until)],
                    None => {
                        self.leave_field(gesture);
                        writing(&text)
                    }
                };
                let waiting = matches!(steps.first(), Some(Step::Field(..)));
                for step in steps.into_iter().rev() {
                    gesture.steps.push_front(step);
                }
                return Ok(waiting);
            }
            Step::Insert(text) => {
                // The focus may have gone to another field meanwhile.
                let input = self.seat.text_input();
                if input.field() == Some(true) {
                    return Err(SECRET_FIELD);
                }
                if !input.insert(&text) {
                    return Err("the field closed half way, and part of the text is in it");
                }
            }
            Step::Unpaste => self.return_clipboard(),
            Step::Wait(time) => {
                gesture.until = Some(Instant::now() + time);
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn drop_cancelled_gesture(&mut self) {
        // A loan ends with it, in `advance_loan`.
        if let Some(mut gesture) = self
            .assistants
            .gesture
            .take_if(|gesture| gesture.request.ticket.cancelled())
        {
            self.let_go(&mut gesture);
        }
    }

    fn leave_field(&mut self, gesture: &mut Gesture) {
        if std::mem::take(&mut gesture.entered) {
            self.seat.text_input().leave();
        }
    }

    fn restore_keymap(&mut self, gesture: &mut Gesture) {
        if std::mem::take(&mut gesture.foreign) {
            self.apply_keyboard();
        }
    }

    /// Nothing stays pressed, however it ended.
    fn let_go(&mut self, gesture: &mut Gesture) {
        for code in std::mem::take(&mut gesture.keys) {
            let _ = self.do_step(gesture, Step::Key(code, false));
        }
        for button in std::mem::take(&mut gesture.buttons) {
            let _ = self.do_step(gesture, Step::Button(button, false));
        }
        self.restore_keymap(gesture);
        self.leave_field(gesture);
        self.return_clipboard();
    }

    /// Whether the keyboard is in this window, or in a popup of its program.
    pub fn is_front(&self, window: &Window) -> bool {
        if self.shell_has_keys() {
            return false;
        }
        if let Some(front) = self.focused_window() {
            return &front == window;
        }
        let client = |surface: WlSurface| surface.client().map(|client| client.id());
        let focused = self.focused_surface().and_then(client);
        focused.is_some() && focused == surface_of(window).and_then(client)
    }

    /// Answers with the windows that came, left or are in front, once they have
    /// reacted. With `opening`, waits up to that long for a window to open.
    pub fn settle(&mut self, request: Request, before: Windows, opening: Option<Duration>) {
        let since = Instant::now();
        self.assistants.settling.push(Settling {
            request,
            behind: None,
            before,
            since,
            until: since + opening.unwrap_or(SETTLE),
            opening: opening.is_some(),
            whole: false,
        });
        wake();
    }

    /// The same, for what was done in a window that is not in front.
    pub fn settle_behind(&mut self, request: Request, before: Windows, window: &Window) {
        let id = self.assistants.known.id(window);
        self.settle(request, before, None);
        if let Some(settling) = self.assistants.settling.last_mut() {
            settling.behind = Some(id);
        }
    }

    /// Gives the last answer the time for an element to do what it was asked.
    pub fn settle_pressed(&mut self) {
        if let Some(settling) = self.assistants.settling.last_mut() {
            settling.until = settling.since + PRESSED;
            settling.whole = true;
        }
    }

    /// A window drew, or a popup when it is none of them.
    pub fn assistants_saw(&mut self, window: Option<&Window>) {
        if !self.assistants.settling.is_empty() && window.is_none_or(|window| self.is_front(window))
        {
            self.assistants.drawn = Some(Instant::now());
        }
    }

    pub fn advance_settling(&mut self) {
        if self.assistants.settling.is_empty() {
            return;
        }
        wake();
        let now = self.windows_now();
        let clock = Instant::now();
        let drawn = self.assistants.drawn;
        let mut waiting = Vec::new();
        for mut settling in std::mem::take(&mut self.assistants.settling) {
            if settling.opening && settling.before.1.len() != now.1.len() {
                // It is there, and still has to draw.
                settling.opening = false;
                settling.since = clock;
                settling.until = clock + FIRST;
            }
            if settling.done(drawn, clock) {
                let mut told = changes(&settling.before, &now);
                if settling.opening {
                    told["note"] = "no new window yet: wait for it, or look at windows".into();
                }
                if let Some(id) = settling.behind {
                    told["window"] = id.into();
                }
                settling.request.answer(told);
            } else {
                waiting.push(settling);
            }
        }
        self.assistants.settling = waiting;
    }
}

fn changes(before: &Windows, now: &Windows) -> Value {
    let missing = |from: &Windows, other: &Windows| -> Vec<Value> {
        from.1
            .iter()
            .filter(|(id, _)| !other.1.iter().any(|(known, _)| known == id))
            .map(|(id, title)| json!({ "id": id, "title": title }))
            .collect()
    };
    let mut told = json!({ "done": true });
    for (name, list) in [
        ("opened", missing(now, before)),
        ("closed", missing(before, now)),
    ] {
        if !list.is_empty() {
            told[name] = list.into();
        }
    }
    if before.0 != now.0 {
        let title = now.1.iter().find(|(id, _)| Some(*id) == now.0);
        told["front"] = title.map_or(
            Value::Null,
            |(id, title)| json!({ "id": id, "title": title }),
        );
    }
    told
}

#[cfg(test)]
mod tests {
    use super::*;

    fn us(sym: Keysym, _: bool) -> Option<(u32, bool)> {
        Some(match sym {
            Keysym::t => (20, false),
            Keysym::question => (53, true),
            Keysym::plus => (13, true),
            Keysym::Return => (28, false),
            Keysym::F1 => (59, false),
            _ => return None,
        })
    }

    #[test]
    fn keys_held_together_wrap_what_is_done() {
        let pressed = |code| [Step::Key(code, true), Step::Key(code, false)];
        let both: Vec<Step> = pressed(17).into_iter().chain(pressed(30)).collect();
        let wait = Step::Wait(Duration::from_secs(1));
        let held = holding(both, vec![wait.clone()]);
        let expected = [
            Step::Key(17, true),
            Step::Key(30, true),
            wait,
            Step::Key(30, false),
            Step::Key(17, false),
        ];
        assert_eq!(held, expected);
    }

    #[test]
    fn combinations_press_and_release_in_order() {
        let steps = combination("Ctrl+Shift+T", us).unwrap();
        let expected = [
            (29, true),
            (42, true),
            (20, true),
            (20, false),
            (42, false),
            (29, false),
        ];
        assert_eq!(steps, expected.map(|(code, down)| Step::Key(code, down)));
        assert_eq!(combination("?", us).unwrap()[0], Step::Key(42, true));
        assert_eq!(combination("ctrl++", us).unwrap()[2], Step::Key(13, true));
        assert_eq!(combination("enter", us).unwrap().len(), 2);
        let french = |sym, _| (sym == Keysym::_1).then_some((2, true));
        assert_eq!(combination("ctrl+1", french).unwrap().len(), 4);
        assert_eq!(combination("1", french).unwrap().len(), 4);
        for wrong in ["", "ctrl+", "hyper+t", "ctrl+z", "ctrl+alt+f1"] {
            let result = combination(wrong, us);
            // "ctrl+" is the plus key without anything held.
            assert!(result.is_err() || wrong == "ctrl+", "{wrong}: {result:?}");
        }
    }

    #[test]
    fn any_text_has_keys_and_ends_with_the_users_keyboard() {
        let steps = writing("ação\n");
        let Step::Keymap(map) = &steps[0] else {
            panic!("no keymap");
        };
        assert!(map.contains("U00E7") && map.contains("U00E3"));
        let presses = steps
            .iter()
            .filter(|step| matches!(step, Step::Key(_, true)));
        assert_eq!(presses.count(), 5);
        assert_eq!(steps.last(), Some(&Step::Restore));
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let compiled = xkb::Keymap::new_from_string(
            &context,
            map.clone(),
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        );
        let state = xkb::State::new(&compiled.expect("a valid keymap"));
        let typed: String = steps
            .iter()
            .filter_map(|step| match step {
                Step::Key(code, true) => Some(state.key_get_utf8((code + 8).into())),
                _ => None,
            })
            .collect();
        assert_eq!(typed, "ação\r");
        // More characters than one keymap holds.
        let many: String = (0..120)
            .filter_map(|n| char::from_u32(0x4e00 + n))
            .collect();
        let maps = writing(&many);
        let maps = maps.iter().filter(|step| matches!(step, Step::Keymap(_)));
        assert!(maps.count() >= 3);
    }

    #[test]
    fn the_pointer_refuses_what_it_does_not_know() {
        assert!(pointer_steps(&json!({ "action": "move" })).is_err());
        assert!(pointer_steps(&json!({ "action": "scroll", "by": 999 })).is_err());
        assert!(pointer_steps(&json!({ "action": "click", "at": [1] })).is_err());
        let drag = pointer_steps(&json!({ "action": "drag", "at": [1, 2], "to": [3, 4] }));
        assert_eq!(drag.unwrap().len(), 4);
    }

    #[test]
    fn an_answer_waits_until_the_window_is_quiet() {
        let since = Instant::now();
        let request = Request::for_test();
        let mut settling = Settling {
            request,
            behind: None,
            before: (None, Vec::new()),
            since,
            until: since + SETTLE,
            opening: false,
            whole: false,
        };
        let after = |millis| since + Duration::from_millis(millis);
        assert!(!settling.done(None, after(20)));
        assert!(settling.done(None, after(25)));
        // A window that just opened gets longer, until it is quiet.
        settling.until = since + FIRST;
        // What it drew before the action does not count.
        assert!(!settling.done(Some(since), after(200)));
        assert!(!settling.done(Some(after(20)), after(90)));
        assert!(settling.done(Some(after(20)), after(101)));
        settling.opening = true;
        assert!(!settling.done(Some(after(20)), after(200)));
    }

    #[test]
    fn the_answer_tells_only_what_changed() {
        let before = (Some(1), vec![(1, "a".to_string())]);
        let after = (Some(2), vec![(1, "a".to_string()), (2, "b".to_string())]);
        assert_eq!(changes(&before, &before), json!({ "done": true }));
        let told = changes(&before, &after);
        assert_eq!(told["opened"][0]["title"], "b");
        assert_eq!(told["front"]["id"], 2);
    }
}
