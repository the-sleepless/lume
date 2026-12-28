//! How an assistant writes in any application, whatever the user's keyboard is.
//! The field takes the text whole when its application allows it, as from an
//! input method. Otherwise it is typed: on Wayland with a keymap made of its
//! characters, and on X11 with the keys that the user's keyboard has.

use std::collections::HashMap;

use smithay::input::keyboard::{Keysym, xkb};

use crate::core::hands::Step;

const SHIFT: u32 = 42;
const ALTGR: u32 = 100;
pub const RETURN: u32 = 28;
pub const TAB: u32 = 15;
/// Bytes of a text that a field takes at a time: the protocol allows 4000.
const PART: usize = 1000;

/// Where letters, digits and signs are on an American keyboard. A combination
/// such as Ctrl+C is looked for there when the user's layout has other letters,
/// as applications themselves do.
const AMERICAN: [(&str, u32); 4] = [
    ("1234567890-=", 2),
    ("qwertyuiop[]", 16),
    ("asdfghjkl;'`", 30),
    ("\\zxcvbnm,./", 43),
];

pub fn american(sym: Keysym) -> Option<u32> {
    let letter = char::from_u32(xkb::keysym_to_utf32(sym))?.to_ascii_lowercase();
    AMERICAN.iter().find_map(|(row, first)| {
        let at = row.chars().position(|other| other == letter)?;
        Some(first + at as u32)
    })
}

/// A key and what is held with it.
type Stroke = (u32, &'static [u32]);

/// What each key of a layout writes. Dead keys are left out: X11 applications
/// compose accents apart from the other keys, and fast typing came out of order.
pub struct Keys {
    letters: HashMap<char, Stroke>,
}

impl Keys {
    /// Tries every key with Shift and AltGr, as whoever types would.
    pub fn of(keymap: &xkb::Keymap, layout: u32) -> Self {
        const HELD: [&[u32]; 4] = [&[], &[SHIFT], &[ALTGR], &[SHIFT, ALTGR]];
        let mut keys = Self {
            letters: HashMap::new(),
        };
        for held in HELD {
            let mut state = xkb::State::new(keymap);
            state.update_mask(0, 0, 0, 0, 0, layout);
            for code in held {
                state.update_key((code + 8).into(), xkb::KeyDirection::Down);
            }
            // The main block, and the key beside the left Shift.
            for code in (2..=13)
                .chain(16..=27)
                .chain(30..=41)
                .chain(43..=53)
                .chain([57, 86, 89])
            {
                let sym = state.key_get_one_sym((code + 8).into());
                let stroke = (code, held);
                if let Some(letter) = char::from_u32(xkb::keysym_to_utf32(sym))
                    && !letter.is_control()
                {
                    keys.letters.entry(letter).or_insert(stroke);
                }
            }
        }
        keys
    }

    fn stroke(&self, letter: char) -> Option<Stroke> {
        match letter {
            '\n' => Some((RETURN, &[])),
            '\t' => Some((TAB, &[])),
            letter => self.letters.get(&letter).copied(),
        }
    }

    /// The steps that type a text, or nothing if some character has no key.
    pub fn typing(&self, text: &str) -> Option<Vec<Step>> {
        let mut steps = Vec::new();
        for letter in text.chars() {
            let (code, held) = self.stroke(letter)?;
            steps.extend(held.iter().map(|code| Step::Key(*code, true)));
            steps.extend([Step::Key(code, true), Step::Key(code, false)]);
            steps.extend(held.iter().rev().map(|code| Step::Key(*code, false)));
        }
        Some(steps)
    }
}

/// The steps that put a text in a field that takes it whole. New lines and tabs
/// stay keys: they do things, such as sending a message.
pub fn inserting(text: &str) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut part = String::new();
    let flush = |part: &mut String, steps: &mut Vec<Step>| {
        if !part.is_empty() {
            steps.push(Step::Insert(std::mem::take(part)));
        }
    };
    for letter in text.chars() {
        let key = match letter {
            '\n' => RETURN,
            '\t' => TAB,
            _ => {
                part.push(letter);
                if part.len() >= PART {
                    flush(&mut part, &mut steps);
                }
                continue;
            }
        };
        flush(&mut part, &mut steps);
        steps.extend([Step::Key(key, true), Step::Key(key, false)]);
    }
    flush(&mut part, &mut steps);
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keymap(layout: &str) -> xkb::Keymap {
        xkb::Keymap::new_from_names(
            &xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
            "",
            "",
            layout,
            "",
            None,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .unwrap()
    }

    /// What the steps write on this layout.
    fn written(map: &xkb::Keymap, steps: &[Step]) -> Vec<u32> {
        let mut state = xkb::State::new(map);
        let mut syms = Vec::new();
        for step in steps {
            let Step::Key(code, down) = step else {
                panic!("{step:?}");
            };
            let code = (code + 8).into();
            if *down {
                let sym = state.key_get_one_sym(code).raw();
                if !(0xffe1..=0xffee).contains(&sym) && sym != 0xfe03 {
                    syms.push(sym);
                }
            }
            let way = if *down {
                xkb::KeyDirection::Down
            } else {
                xkb::KeyDirection::Up
            };
            state.update_key(code, way);
        }
        syms
    }

    #[test]
    fn each_layout_types_what_it_has() {
        for (layout, text) in [
            ("br", "ç plain {ok}? @#/"),
            ("us", "plain {ok}? @#/"),
            ("fr", "a1 & é ç {ok} @#"),
            ("de", "äöüß z y {@}"),
            ("ru", "привет, мир"),
        ] {
            let map = keymap(layout);
            let keys = Keys::of(&map, 0);
            let steps = keys
                .typing(text)
                .unwrap_or_else(|| panic!("{layout}: {text}"));
            let expected: Vec<u32> = text
                .chars()
                .map(|letter| xkb::utf32_to_keysym(letter as u32).raw())
                .collect();
            assert_eq!(written(&map, &steps), expected, "{layout}");
        }
        assert!(Keys::of(&keymap("br"), 0).typing("ã").is_none());
        assert!(Keys::of(&keymap("us"), 0).typing("日").is_none());
        assert!(Keys::of(&keymap("ru"), 0).typing("abc").is_none());
    }

    #[test]
    fn a_second_layout_is_its_own() {
        let map = keymap("us,ru");
        assert!(Keys::of(&map, 1).typing("мир").is_some());
        assert!(Keys::of(&map, 0).typing("мир").is_none());
    }

    #[test]
    fn whole_text_keeps_its_lines() {
        let steps = inserting("olá\nmundo");
        assert_eq!(steps.first(), Some(&Step::Insert("olá".into())));
        assert_eq!(steps.last(), Some(&Step::Insert("mundo".into())));
        assert_eq!(steps.len(), 4);
        let long = "ã".repeat(3000);
        assert!(inserting(&long).iter().all(|step| match step {
            Step::Insert(part) => part.len() <= PART + 4,
            _ => false,
        }));
    }

    #[test]
    fn combinations_fall_back_on_american_places() {
        assert_eq!(american(Keysym::c), Some(46));
        assert_eq!(american(Keysym::slash), Some(53));
        assert_eq!(american(Keysym::F5), None);
    }
}
