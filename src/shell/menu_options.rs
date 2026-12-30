//! The window that configures the application menu, apart from Settings:
//! what is changed there applies at once, to the menu it was opened from.

use crate::{
    services::{apps::CATEGORIES, settings},
    shell::{
        flyout::{Action, Painter},
        theme::{dim, text},
    },
    state::Lume,
};

/// The sections that can be turned off, by the name they are saved with. All
/// applications stay, or there would be no way to reach some of them.
pub const SECTIONS: usize = CATEGORIES.len() + 1;
const HIDDEN: &str = "menu-hidden";

fn section(index: usize) -> &'static str {
    match index {
        0 => "Favorites",
        index => CATEGORIES[index - 1].0,
    }
}

pub fn shown(name: &str) -> bool {
    !settings::text(HIDDEN)
        .split(';')
        .any(|hidden| hidden == name)
}

/// Changes what the window shows of itself, so that it is painted again.
pub fn stamp() -> String {
    format!(
        "{}{}{}{}{}",
        settings::MENU_VIEW.get(),
        settings::MENU_SIZE.get(),
        settings::MENU_PLACE.get(),
        settings::MENU_NEW.get(),
        settings::text(HIDDEN)
    )
}

const CHOICES: [(&str, &settings::Setting); 3] = [
    ("Applications shown as", &settings::MENU_VIEW),
    ("Menu size", &settings::MENU_SIZE),
    ("Menu position", &settings::MENU_PLACE),
];
const CHOICES_TOP: i32 = 58;
const CHOICE: i32 = 64;
const SWITCHES_TOP: i32 = CHOICES_TOP + CHOICE * CHOICES.len() as i32 + 4;
const SECTIONS_TOP: i32 = SWITCHES_TOP + 70;
const ROW: i32 = 32;

pub const SIZE: (i32, i32) = (360, SECTIONS_TOP + ROW * SECTIONS as i32 + 12);

pub fn paint(p: &mut Painter, width: i32) {
    p.header("Application menu", "apps", width);
    for (at, (title, setting)) in CHOICES.into_iter().enumerate() {
        let top = CHOICES_TOP + at as i32 * CHOICE;
        p.text(title, 18, top + 16, width - 18, dim());
        let options: Vec<_> = setting
            .options
            .iter()
            .enumerate()
            .map(|(value, &name)| (name, Action::MenuChoice(at, value), setting.get() == value))
            .collect();
        p.choice((16, top + 24, width - 32, 34), &options);
    }
    let new = settings::MENU_NEW.get() == 1;
    p.toggle(
        (18, SWITCHES_TOP, width - 30, ROW),
        "Highlight new apps",
        new,
        Action::MenuNew,
    );
    p.divider(18, SWITCHES_TOP + ROW + 6, width - 36);
    p.text("Sections", 18, SECTIONS_TOP - 8, width - 18, text());
    for index in 0..SECTIONS {
        let name = section(index);
        p.toggle(
            (18, SECTIONS_TOP + index as i32 * ROW, width - 30, ROW),
            name,
            shown(name),
            Action::MenuSection(index),
        );
    }
}

impl Lume {
    pub fn configure_menu(&mut self, action: Action) {
        match action {
            Action::MenuChoice(at, value) => {
                if let Some((_, setting)) = CHOICES.get(at) {
                    setting.set(value);
                }
            }
            Action::MenuNew => settings::MENU_NEW.set(1 - settings::MENU_NEW.get()),
            Action::MenuSection(index) if index < SECTIONS => {
                let name = section(index);
                let mut hidden: Vec<String> = settings::text(HIDDEN)
                    .split(';')
                    .filter(|other| !other.is_empty() && *other != name)
                    .map(str::to_string)
                    .collect();
                if shown(name) {
                    hidden.push(name.to_string());
                }
                settings::set_text(HIDDEN, &hidden.join(";"));
            }
            _ => return,
        }
        self.shell.menu.restyle();
        self.persist();
    }
}
