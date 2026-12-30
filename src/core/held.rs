//! What the user touches while an assistant needs the keyboard or the pointer:
//! while it has priority, or while their keyboard is lent. Keys wait and then
//! reach what they would have, in order; the pointer is ignored.

use std::collections::HashSet;

use smithay::{
    backend::input::{
        ButtonState, InputBackend, InputEvent, KeyState, KeyboardKeyEvent, PointerButtonEvent,
    },
    input::keyboard::{Keysym, xkb},
};

use crate::{
    core::wake::wake,
    services::shortcuts::{self, Command},
    state::Lume,
};

#[derive(Default)]
pub struct Held {
    keys: Vec<(u32, bool)>,
    /// Those the user already had down, let go for the assistant: they are
    /// pressed again only if still down when their turn comes.
    down: HashSet<u32>,
    /// The modifiers as the user has them, to know a shortcut that cannot wait.
    state: Option<xkb::State>,
    /// The buttons of the pointer that the user has down.
    buttons: HashSet<u32>,
}

impl Held {
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    fn keep(&mut self, code: u32, down: bool) {
        // Down and up again while waiting: it was part of their typing, which
        // was already there.
        if !down && self.down.remove(&code) {
            if let Some(at) = self.keys.iter().position(|key| *key == (code, true)) {
                self.keys.remove(at);
            }
            return;
        }
        self.keys.push((code, down));
    }

    fn take(&mut self) -> Vec<(u32, bool)> {
        self.down.clear();
        self.state = None;
        std::mem::take(&mut self.keys)
    }
}

impl Lume {
    /// Whether the keys of the user have to wait.
    pub fn holds_keys(&mut self) -> bool {
        self.assistants.loan.is_some() || self.front_has_priority() || self.behind_has_priority()
    }

    /// Whether the pointer of the user is ignored.
    fn ignores_pointer(&self) -> bool {
        self.front_has_priority() || self.drags_under_pointer()
    }

    /// An event of a device of the user.
    pub fn user_input<I: InputBackend>(&mut self, event: InputEvent<I>) {
        match &event {
            InputEvent::DeviceAdded { .. } | InputEvent::DeviceRemoved { .. } => {
                return self.process_input_event(event);
            }
            InputEvent::Keyboard { event: key } => {
                let code = key.key_code().raw() - 8;
                let down = key.state() == KeyState::Pressed;
                if self.holds_keys() && !self.hold_key(code, down) {
                    self.assistants.theirs = Some(std::time::Instant::now());
                    return;
                }
            }
            InputEvent::PointerButton { event: button } => {
                let code = button.button_code();
                if button.state() == ButtonState::Pressed {
                    if self.ignores_pointer() {
                        return;
                    }
                    self.assistants.held.buttons.insert(code);
                } else {
                    // A release still goes, or the button would stay held.
                    self.assistants.held.buttons.remove(&code);
                    if self.ignores_pointer() {
                        return self.process_input_event(event);
                    }
                }
            }
            _ if self.ignores_pointer() => return,
            _ => {}
        }
        // What waited goes first, unless it still has to wait.
        if !self.holds_keys() {
            self.give_back();
        }
        self.user_acted(&event);
        self.process_input_event(event);
    }

    /// Keeps a key for later. Returns whether it cannot wait: what was held is
    /// then given back, and the key goes on its way.
    fn hold_key(&mut self, code: u32, down: bool) -> bool {
        if self.assistants.held.state.is_none() {
            self.assistants.held.state = self.user_keys();
        }
        let serving = self.services.development.serving();
        let Some(state) = &mut self.assistants.held.state else {
            self.assistants.held.keep(code, down);
            return false;
        };
        let keycode = xkb::Keycode::new(code + 8);
        let direction = match down {
            true => xkb::KeyDirection::Down,
            false => xkb::KeyDirection::Up,
        };
        state.update_key(keycode, direction);
        if down && urgent(state, keycode, serving) {
            // Their release must not be dropped as part of what was typed.
            self.assistants.held.down.clear();
            self.give_back();
            return true;
        }
        self.assistants.held.keep(code, down);
        false
    }

    /// Lets go of what the user has down, so that it does not mix with what the
    /// assistant does next: a held Shift would turn its click into another.
    pub fn let_go_of_user(&mut self) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        // Or letting Super go would open the menu.
        self.super_armed = false;
        let pressed: Vec<u32> = keyboard
            .pressed_keys()
            .iter()
            .map(|code| code.raw() - 8)
            .collect();
        for code in pressed {
            self.type_again(code, false);
            if self.assistants.held.state.is_none() {
                self.assistants.held.state = self.user_keys();
            }
            if let Some(state) = &mut self.assistants.held.state {
                state.update_key(xkb::Keycode::new(code + 8), xkb::KeyDirection::Down);
            }
            self.assistants.held.down.insert(code);
            self.assistants.held.keys.push((code, true));
        }
        for button in std::mem::take(&mut self.assistants.held.buttons) {
            self.press_again(button, false);
        }
        wake();
    }

    /// The keys that waited, as if the user pressed them now.
    pub fn give_back(&mut self) {
        for (code, down) in self.assistants.held.take() {
            self.type_again(code, down);
        }
    }

    /// Once nothing needs them to wait any more.
    pub fn advance_held(&mut self) {
        if !self.assistants.held.is_empty() && !self.holds_keys() {
            self.give_back();
        }
    }
}

/// Switching terminals, and leaving or cutting what the assistant does, are the
/// user's way out, so they never wait.
fn urgent(state: &xkb::State, code: xkb::Keycode, serving: bool) -> bool {
    let sym = state.key_get_one_sym(code);
    if (Keysym::XF86_Switch_VT_1.raw()..=Keysym::XF86_Switch_VT_12.raw()).contains(&sym.raw()) {
        return true;
    }
    let active = |name: &str| state.mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE);
    let mods = [
        (xkb::MOD_NAME_SHIFT, shortcuts::SHIFT),
        (xkb::MOD_NAME_CTRL, shortcuts::CTRL),
        (xkb::MOD_NAME_ALT, shortcuts::ALT),
        (xkb::MOD_NAME_LOGO, shortcuts::SUPER),
    ]
    .into_iter()
    .filter(|(name, _)| active(name))
    .fold(0, |all, (_, bit)| all | bit);
    let quits = mods & (shortcuts::CTRL | shortcuts::ALT) == shortcuts::CTRL | shortcuts::ALT
        && matches!(sym, Keysym::BackSpace | Keysym::Terminate_Server);
    let layout = state.key_get_layout(code);
    let keymap = state.get_keymap();
    let raw = keymap.key_get_syms_by_level(code, layout, 0);
    let cuts = serving
        && raw
            .first()
            .is_some_and(|raw| shortcuts::find(mods, raw.raw()) == Some(Command::Disconnect));
    quits || cuts
}

#[cfg(test)]
mod tests {
    use super::Held;

    #[test]
    fn a_key_let_go_while_waiting_is_not_pressed_again() {
        let mut held = Held::default();
        // Two were down when the assistant began: one is let go meanwhile.
        for code in [30, 42] {
            held.down.insert(code);
            held.keys.push((code, true));
        }
        held.keep(30, false);
        held.keep(31, true);
        held.keep(31, false);
        assert_eq!(held.take(), [(42, true), (31, true), (31, false)]);
        assert!(held.is_empty());
    }
}
