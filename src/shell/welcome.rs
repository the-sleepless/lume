//! What the first session says about the system. `confirm` owns the dialog;
//! this paints it.

use crate::i18n;
use crate::shell::theme::{self, BODY, CAPTION, Canvas, Font, dim, key, on_accent, text};

pub const SIZE: (i32, i32) = (804, 584);
pub const CLOSE: (i32, i32, i32, i32) = (SIZE.0 - 46, 16, 30, 30);
pub const BUTTON: (i32, i32, i32, i32) = (SIZE.0 - 212, SIZE.1 - 58, 188, 38);

const MARGIN: i32 = 28;
const COLUMN: i32 = 392;
const RIGHT: i32 = MARGIN + COLUMN + 28;

const UPDATES: [(&str, &str); 3] = [
    (
        "Settings > Updates",
        "Zzzyra, Lume and programs, or: sudo zzzyra-update",
    ),
    ("sudo pacman -Syu", "Every other package of the system."),
    ("sleep-aur install <name>", "Programs from the AUR."),
];

const PERFORMANCE: [&str; 3] = [
    "Lume is written in Rust and draws only when something changes.",
    "The installer suggests the Zen kernel and compressed memory (zram).",
    "Game mode and Windows compatibility are installation options.",
];

const SHORTCUTS: [(&str, &str); 10] = [
    ("Super", "Application menu"),
    ("Ctrl+Alt+Enter", "Open the terminal"),
    ("Super+E", "Open files"),
    ("Super+I", "Open settings"),
    ("Super+D", "Show the desktop"),
    ("Super+W", "Overview"),
    ("Super+T", "Automatic tiling on or off"),
    ("Alt+Tab", "Switch windows"),
    ("Print", "Take a screenshot"),
    ("Super+L", "Leave to the login screen"),
];

/// Writes translated text in as many lines as it needs and returns the
/// baseline after it.
fn paragraph(
    canvas: &mut Canvas,
    font: &Font,
    value: &str,
    (x, mut baseline): (i32, i32),
    right: i32,
    color: [u8; 4],
) -> i32 {
    for line in font.wrap(i18n::tr(value), BODY, right - x) {
        canvas.raw(font, &line, (x, baseline), right, color);
        baseline += 20;
    }
    baseline
}

pub fn paint(canvas: &mut Canvas, font: &Font) {
    let strong = font.strong();
    let right = SIZE.0 - MARGIN;
    canvas.sized(
        &strong,
        theme::TITLE,
        "Welcome to Zzzyra",
        (MARGIN, 46),
        CLOSE.0 - 8,
        text(),
    );
    canvas.text(
        font,
        "A Linux system made for games and performance, with nothing you did not ask for.",
        (MARGIN, 72),
        right,
        dim(),
    );
    canvas.glyph("close", (CLOSE.0 + 6, CLOSE.1 + 6), 18, dim());
    canvas.divider(MARGIN, 90, right - MARGIN);

    let end = MARGIN + COLUMN;
    canvas.text(&strong, "Keeping it up to date", (MARGIN, 118), end, text());
    let mut y = 132;
    for (command, what) in UPDATES {
        canvas.rounded((MARGIN, y, COLUMN, 28), 7, key());
        canvas.text(&strong, command, (MARGIN + 12, y + 19), end - 8, text());
        y = paragraph(canvas, font, what, (MARGIN + 2, y + 46), end, dim()) - 2;
    }
    y += 24;
    canvas.text(&strong, "Made for performance", (MARGIN, y), end, text());
    y += 26;
    for line in PERFORMANCE {
        canvas.rounded((MARGIN + 2, y - 8, 6, 6), 3, theme::accent());
        y = paragraph(canvas, font, line, (MARGIN + 18, y), end, text()) + 6;
    }

    canvas.upright(RIGHT - 14, 106, 396);
    canvas.text(&strong, "Shortcuts", (RIGHT, 118), right, text());
    let mut y = 144;
    for (keys, action) in SHORTCUTS {
        canvas.raw(&strong, keys, (RIGHT, y), RIGHT + 126, text());
        canvas.text(font, action, (RIGHT + 132, y), right, dim());
        y += 25;
    }
    y += 16;
    canvas.text(&strong, "About", (RIGHT, y), right, text());
    y = paragraph(
        canvas,
        font,
        "Created by the-sleepless.",
        (RIGHT, y + 24),
        right,
        text(),
    );
    canvas.raw(
        font,
        "github.com/the-sleepless/zzzyra",
        (RIGHT, y),
        right,
        dim(),
    );

    let bottom = SIZE.1 - 72;
    canvas.divider(MARGIN, bottom, right - MARGIN);
    canvas.sized(
        font,
        CAPTION,
        "Free software, GPL-3.0-or-later, without warranty.",
        (MARGIN, SIZE.1 - 34),
        BUTTON.0 - 16,
        dim(),
    );
    canvas.primary(BUTTON, 9, false);
    let label = "Continue";
    let start = BUTTON.0 + (BUTTON.2 - theme::text_width(Some(&strong), label)) / 2;
    canvas.text(
        &strong,
        label,
        (start, BUTTON.1 + 24),
        BUTTON.0 + BUTTON.2,
        on_accent(),
    );
}
