//! The "Auto inject" page and the window that checks a library.

use super::*;
use crate::services::autoinject::{self, Kind};
use crate::shell::prefs::Dialog;

pub(super) fn injection_rows(prefs: &Prefs) -> Vec<Row> {
    let mut list = vec![row("", "", Control::Tabs(prefs.inject_system))];
    if prefs.inject_system {
        system_rows(prefs, &mut list);
    } else {
        own_rows(prefs, &mut list);
    }
    list
}

/// What the system loads by itself: shown, never changed.
fn system_rows(prefs: &Prefs, list: &mut Vec<Row>) {
    let libraries = autoinject::system();
    if libraries.is_empty() {
        list.push(note("The system loads no library of its own."));
        return;
    }
    list.push(note(
        "Part of the system, loaded when Lume opens the application. Nothing here can be changed.",
    ));
    for (app, path) in libraries {
        let file = path.file_name().unwrap_or_default().to_string_lossy();
        list.push(app_row(
            &app,
            apps::name(&app),
            file.into_owned(),
            Control::Shipped(!prefs.cache.refused.contains(&app)),
        ));
    }
}

fn own_rows(prefs: &Prefs, list: &mut Vec<Row>) {
    list.push(note(
        "Loads a library into an application every time it opens.",
    ));
    if !development::supported() {
        list.push(note("This page needs Lume installed as a package."));
        return;
    }
    let on = autoinject::on();
    list.push(row(
        "Auto inject .so",
        "Asks for the administrator password to turn on",
        Control::Switch(on, Act::InjectSwitch(!on)),
    ));
    let libraries = autoinject::libraries();
    if !libraries.is_empty() {
        list.push(heading("Applications with a library"));
        for (app, file) in libraries {
            let active =
                on && !prefs.cache.broken.contains(&app) && !prefs.cache.refused.contains(&app);
            list.push(app_row(
                &app,
                apps::name(&app),
                file,
                Control::Library(active, Act::InjectRemove(app.clone())),
            ));
        }
    }
    if on {
        list.push(heading("Add"));
        list.push(row(
            "Application",
            "",
            Control::Select("Choose an application…".into(), Menu::Injection),
        ));
    }
}

const LINE: i32 = 20;
const PAD: i32 = 24;

/// Breaks a line so that none is wider than `width`.
fn wrapped(font: Option<&Font>, text: &str, width: i32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        let longer = if line.is_empty() {
            word.to_string()
        } else {
            format!("{line} {word}")
        };
        if !line.is_empty() && theme::width_at(font, CAPTION, &longer) > width {
            lines.push(std::mem::replace(&mut line, word.to_string()));
        } else {
            line = longer;
        }
    }
    lines.push(line);
    lines
}

impl View<'_> {
    /// The status of a library and the button that removes it, ending at `right`.
    pub(super) fn library(&mut self, active: bool, remove: Act, right: i32, middle: i32) {
        let button = self.button_width("Remove") + 24;
        self.button(
            (right - button, middle - 16, button, 32),
            "Remove",
            remove,
            false,
        );
        let (label, color) = if active {
            ("Active", theme::good())
        } else {
            ("Failed", theme::alarm())
        };
        let end = right - button - 16;
        self.state_label(label, color, end, middle);
    }

    /// The status of a library of the system, which has no button.
    pub(super) fn shipped(&mut self, loads: bool, right: i32, middle: i32) {
        let (label, color) = if loads {
            ("Active", theme::good())
        } else {
            ("Refused", theme::alarm())
        };
        self.state_label(label, color, right, middle);
    }

    fn state_label(&mut self, label: &str, color: [u8; 4], end: i32, middle: i32) {
        let at = end - self.width(label);
        self.write(label, at, middle + 5, end + 1, color);
        self.canvas.rounded((at - 14, middle - 4, 8, 8), 4, color);
    }

    /// The tabs of the page, drawn like a row of choices. Returns its height.
    pub(super) fn injection_tabs(&mut self, system: bool, x: i32, y: i32) -> i32 {
        let names = [("Applications", false), ("Advanced", true)];
        let widths = names.map(|(name, _)| theme::text_width(self.bold.or(self.font), name) + 30);
        self.canvas.track((x, y, widths[0] + widths[1] + 6, 34));
        let mut at = x + 3;
        for ((name, value), wide) in names.into_iter().zip(widths) {
            let area = (at, y + 3, wide, 28);
            let act = Act::InjectTab(value);
            let chosen = system == value;
            if chosen {
                self.canvas.chosen(area);
            } else if self.hover.as_ref() == Some(&act) {
                self.canvas.rounded(area, 7, soft());
            }
            let font = if chosen {
                self.bold.or(self.font)
            } else {
                self.font
            };
            if let Some(font) = font {
                let label = theme::text_width(Some(font), name);
                let color = if chosen { theme::on_chosen() } else { dim() };
                let place = (at + (wide - label) / 2, y + 22);
                self.canvas.text(font, name, place, at + wide, color);
            }
            self.hit(area, act);
            at += wide;
        }
        46
    }

    pub(super) fn injection_window(&mut self, dialog: &mut Dialog, (width, height): (i32, i32)) {
        self.hits.clear();
        self.tracks.clear();
        self.order.clear();
        self.canvas
            .rounded((0, 0, width, height), 0, theme::shade(150));
        let (wide, tall) = (540.min(width - 32), 600.min(height - 24));
        let (x, y) = ((width - wide) / 2, (height - tall) / 2);
        self.canvas.rounded((x, y, wide, tall), 12, theme::ground());
        self.canvas.ring((x, y, wide, tall), 12, 1, theme::edge());
        let (left, right) = (x + PAD, x + wide - PAD);

        if let Some(pixmap) = self.icons.get(&dialog.icon, 48) {
            self.canvas.pixmap(pixmap, (left, y + PAD));
        }
        self.title(&dialog.name.clone(), TITLE, left + 64, y + PAD + 33, right);

        let field = (left, y + 92, wide - PAD * 2 - 60, 34);
        self.canvas.rounded(field, 8, theme::well());
        self.canvas.ring(field, 8, 1, theme::line());
        let (shown, color) = if dialog.path.is_empty() {
            (i18n::tr("No library chosen").to_string(), dim())
        } else {
            (dialog.path.clone(), text())
        };
        if let Some(font) = self.font {
            self.canvas.raw(
                font,
                &shown,
                (left + 12, y + 114),
                field.0 + field.2 - 10,
                color,
            );
        }
        self.button((right - 50, y + 92, 50, 34), "…", Act::InjectChoose, false);
        self.caption(
            "Choose the .so library that the application loads when it opens.",
            left,
            y + 146,
            right,
        );

        let bar = (left, y + 162, wide - PAD * 2);
        self.canvas
            .rounded((bar.0, bar.1, bar.2, 4), 2, theme::groove());
        let filled = bar.2 * dialog.progress as i32 / 100;
        let color = if dialog.failed {
            theme::alarm()
        } else {
            theme::fill()
        };
        self.canvas.rounded((bar.0, bar.1, filled, 4), 2, color);

        let (status, color) = if dialog.failed {
            ("This cannot be applied", theme::alarm())
        } else if dialog.passed.is_some() {
            ("Compatible, you can apply", theme::good())
        } else if dialog.checking.is_some() {
            ("Checking…", text())
        } else {
            ("", text())
        };
        if let Some(font) = self.bold.or(self.font) {
            self.canvas
                .sized(font, BODY, status, (left, y + 190), right, color);
        }

        let log = (left, y + 202, wide - PAD * 2, tall - 202 - 100);
        self.canvas.rounded(log, 8, theme::well());
        self.canvas.ring(log, 8, 1, theme::line());
        let room = log.2 - 40;
        let mut lines: Vec<(Kind, String)> = Vec::new();
        for (kind, line) in &dialog.lines {
            let mark = match kind {
                Kind::Step => "› ",
                Kind::Passed => "✓ ",
                Kind::Failed => "✗ ",
                Kind::Advice => "",
            };
            let whole = format!("{mark}{line}");
            for part in wrapped(self.font, &whole, room) {
                lines.push((*kind, part));
            }
        }
        let rows = ((log.3 - 16) / LINE).max(1) as usize;
        dialog.rows = rows;
        dialog.total = lines.len();
        dialog.scroll = dialog.scroll.min(lines.len().saturating_sub(rows));
        let first = lines.len().saturating_sub(rows + dialog.scroll);
        if let Some(font) = self.font {
            for (at, (kind, line)) in lines.iter().skip(first).take(rows).enumerate() {
                let color = match kind {
                    Kind::Step => dim(),
                    Kind::Passed | Kind::Advice => text(),
                    Kind::Failed => theme::alarm(),
                };
                let baseline = log.1 + 22 + at as i32 * LINE;
                self.canvas.written(
                    font,
                    CAPTION,
                    line,
                    (log.0 + 14, baseline),
                    log.0 + log.2 - 12,
                    color,
                );
            }
        }
        if lines.len() > rows {
            let track = log.3 - 12;
            let thumb = (track * rows as i32 / lines.len() as i32).max(24);
            let at =
                log.1 + 6 + (track - thumb) * first as i32 / (lines.len() - rows).max(1) as i32;
            self.canvas
                .rounded((log.0 + log.2 - 8, at, 3, thumb), 1, theme::faint());
        }
        let hint = if dialog.checking.is_some() {
            "Apply stays blocked until the check ends."
        } else {
            ""
        };
        self.caption(hint, left, y + tall - 76, right);

        let bottom = y + tall - PAD - 34;
        let apply = self.button_width("Apply") + 48;
        let area = (right - apply, bottom, apply, 34);
        if dialog.ready() {
            self.button(area, "Apply", Act::InjectApply, true);
        } else {
            self.canvas.button(area, 9, false);
            let at = area.0 + (apply - self.width("Apply")) / 2;
            self.write("Apply", at, bottom + 22, right, theme::faint());
        }
        let label = if dialog.failed { "Close" } else { "Cancel" };
        let cancel = self.button_width(label) + 48;
        self.button(
            (right - apply - cancel - 12, bottom, cancel, 34),
            label,
            Act::InjectCancel,
            false,
        );
    }
}
