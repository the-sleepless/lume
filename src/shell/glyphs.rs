//! Lume's own icons for the system: a 24 px grid, a 1.7 px stroke and round
//! ends, painted in one color. Applications keep the icon theme.

use std::{cell::RefCell, collections::HashMap};

use crate::shell::icons;

const GLYPHS: &[(&str, &str)] = &[
    (
        "lume-moon",
        r##"<g transform="rotate(-18 12 12) translate(2.4 -0.8) scale(0.256)"><path fill="#fff" fill-rule="evenodd" stroke="none" d="M62 14A38 38 0 1 0 62 86A46 46 0 0 1 62 14ZM19 50a5 5 0 1 0 10 0a5 5 0 1 0-10 0ZM29.5 70a3.5 3.5 0 1 0 7 0a3.5 3.5 0 1 0-7 0ZM29 31a3 3 0 1 0 6 0a3 3 0 1 0-6 0Z"/></g>"##,
    ),
    (
        "crop",
        r##"<path d="M7.4 3.8v12.8h12.8M3.8 7.4h12.8v12.8"/>"##,
    ),
    (
        "grid",
        r##"<rect x="4.4" y="4.4" width="6.4" height="6.4" rx="1.8"/><rect x="13.2" y="4.4" width="6.4" height="6.4" rx="1.8"/><rect x="4.4" y="13.2" width="6.4" height="6.4" rx="1.8"/><rect x="13.2" y="13.2" width="6.4" height="6.4" rx="1.8"/>"##,
    ),
    (
        "network",
        r##"<rect x="8.8" y="4" width="6.4" height="5" rx="1.3"/><rect x="3.8" y="15" width="6.4" height="5" rx="1.3"/><rect x="13.8" y="15" width="6.4" height="5" rx="1.3"/><path d="M12 9v3M7 15v-1.4A1.6 1.6 0 0 1 8.6 12h6.8a1.6 1.6 0 0 1 1.6 1.6V15"/>"##,
    ),
    (
        "network-off",
        r##"<path d="M10.6 9h3.3a1.3 1.3 0 0 0 1.3-1.3V5.3A1.3 1.3 0 0 0 13.9 4h-3.8a1.3 1.3 0 0 0-1.3 1.3v1.9M17 15v-1.4a1.6 1.6 0 0 0-1.6-1.6h-1.8M9.6 12h-1A1.6 1.6 0 0 0 7 13.6V15M20.2 16.9v-.6a1.3 1.3 0 0 0-1.3-1.3h-.6M4 4l16 16"/><rect x="3.8" y="15" width="6.4" height="5" rx="1.3"/><path d="M13.8 16.4v2.3a1.3 1.3 0 0 0 1.3 1.3h2.2"/>"##,
    ),
    (
        "clipboard",
        r##"<path d="M9 5.4H7.8a2.3 2.3 0 0 0-2.3 2.3v10.5a2.3 2.3 0 0 0 2.3 2.3h8.4a2.3 2.3 0 0 0 2.3-2.3V7.7a2.3 2.3 0 0 0-2.3-2.3H15"/><rect x="9" y="3.4" width="6" height="3.9" rx="1.4"/><path d="M9 12h6M9 15.6h3.8"/>"##,
    ),
    (
        "bell-body",
        r##"<path d="M6.2 16.6V11a5.8 5.8 0 0 1 11.6 0v5.6l1.3 1.5H4.9z"/>"##,
    ),
    ("bell-tongue", r##"<path d="M10 20.8a2.3 2.3 0 0 0 4 0"/>"##),
    (
        "bell",
        r##"<path d="M6.2 16.6V11a5.8 5.8 0 0 1 11.6 0v5.6l1.3 1.5H4.9zM10 20.8a2.3 2.3 0 0 0 4 0"/>"##,
    ),
    (
        "volume",
        r##"<path d="M4 9.6h3.2L11.6 6v12l-4.4-3.6H4zM14.8 9.4a3.8 3.8 0 0 1 0 5.2M17.4 6.9a7.4 7.4 0 0 1 0 10.2"/>"##,
    ),
    (
        "volume-low",
        r##"<path d="M4 9.6h3.2L11.6 6v12l-4.4-3.6H4zM14.8 9.4a3.8 3.8 0 0 1 0 5.2"/>"##,
    ),
    (
        "mute",
        r##"<path d="M4 9.6h3.2L11.6 6v12l-4.4-3.6H4zM15.4 9.8l4.6 4.6M20 9.8l-4.6 4.6"/>"##,
    ),
    (
        "mic",
        r##"<rect x="9" y="3.6" width="6" height="10.6" rx="3"/><path d="M5.8 11.4a6.2 6.2 0 0 0 12.4 0M12 17.6v2.8"/>"##,
    ),
    (
        "mic-off",
        r##"<path d="M15 9.4V6.6a3 3 0 0 0-5.8-1M9 9.2v2a3 3 0 0 0 4.4 2.7M5.8 11.4a6.2 6.2 0 0 0 9.6 5.2M18 13a6 6 0 0 0 .2-1.6M12 17.6v2.8M4.4 4.4l15.2 15.2"/>"##,
    ),
    (
        "power",
        r##"<path d="M12 3.8v7.6M7.3 6.6a7.7 7.7 0 1 0 9.4 0"/>"##,
    ),
    (
        "search",
        r##"<circle cx="10.8" cy="10.8" r="6.2"/><path d="M15.4 15.4l4.4 4.4"/>"##,
    ),
    (
        "zoom-in",
        r##"<circle cx="10.8" cy="10.8" r="6.2"/><path d="M15.4 15.4l4.4 4.4M10.8 8.2v5.2M8.2 10.8h5.2"/>"##,
    ),
    (
        "zoom-out",
        r##"<circle cx="10.8" cy="10.8" r="6.2"/><path d="M15.4 15.4l4.4 4.4M8.2 10.8h5.2"/>"##,
    ),
    (
        "lock",
        r##"<rect x="5.4" y="10.6" width="13.2" height="9.6" rx="2.4"/><path d="M8.4 10.6V8a3.6 3.6 0 0 1 7.2 0v2.6"/>"##,
    ),
    (
        "leave",
        r##"<path d="M13.4 4.4H7.2A2.2 2.2 0 0 0 5 6.6v10.8a2.2 2.2 0 0 0 2.2 2.2h6.2M10.4 12h9.2M16.2 8.4l3.6 3.6-3.6 3.6"/>"##,
    ),
    (
        "moon",
        r##"<path d="M19.6 14.4A8 8 0 0 1 9.6 4.4a8 8 0 1 0 10 10z"/>"##,
    ),
    (
        "restart",
        r##"<path d="M19.6 12a7.6 7.6 0 1 1-2.5-5.6M19.8 3.8v4.4h-4.4"/>"##,
    ),
    (
        "star",
        r##"<path d="M12 4.2l2.4 4.9 5.4.8-3.9 3.8.9 5.4-4.8-2.6-4.8 2.6.9-5.4L4.2 9.9l5.4-.8z"/>"##,
    ),
    (
        "apps",
        r##"<path stroke-width="3" d="M6 6h.01M12 6h.01M18 6h.01M6 12h.01M12 12h.01M18 12h.01M6 18h.01M12 18h.01M18 18h.01"/>"##,
    ),
    (
        "media",
        r##"<rect x="4" y="5" width="16" height="14" rx="3"/><path d="M10.4 9.4v5.2l4.4-2.6z"/>"##,
    ),
    (
        "code",
        r##"<path d="M8.4 7.8L4.2 12l4.2 4.2M15.6 7.8l4.2 4.2-4.2 4.2M13.4 5.6l-2.8 12.8"/>"##,
    ),
    (
        "sliders",
        r##"<path d="M4.4 7.6h7.8M16.8 7.6h2.8M4.4 16.4h2.8M11.8 16.4h7.8"/><circle cx="14.5" cy="7.6" r="2.3"/><circle cx="9.5" cy="16.4" r="2.3"/>"##,
    ),
    (
        "game",
        r##"<path d="M8.2 7.2h7.6a4.4 4.4 0 0 1 4.3 3.7l.7 4.1a2.4 2.4 0 0 1-4.3 1.8l-1.4-1.8H8.9l-1.4 1.8A2.4 2.4 0 0 1 3.2 15l.7-4.1a4.4 4.4 0 0 1 4.3-3.7zM8.7 9.6v3M7.2 11.1h3M15.2 10.2h.01M16.9 12h.01"/>"##,
    ),
    (
        "document",
        r##"<path d="M7.6 4h5.8l4.8 4.8v9.2a2 2 0 0 1-2 2H7.6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2zM13.2 4.2V9h4.8M8.8 12.8h6.2M8.8 16h4"/>"##,
    ),
    (
        "tool",
        r##"<path d="M19.6 8.2a4.5 4.5 0 0 1-6.1 4.4l-5.8 5.8a1.7 1.7 0 0 1-2.5-2.5l5.8-5.8a4.5 4.5 0 0 1 5.4-5.9l-2.7 2.7.5 2 2 .5 2.7-2.7a4.5 4.5 0 0 1 .7 1.5z"/>"##,
    ),
    (
        "terminal",
        r##"<rect x="3.8" y="5" width="16.4" height="14" rx="2.6"/><path d="M7.6 9.6l2.6 2.4-2.6 2.4M12.6 14.6h4"/>"##,
    ),
    (
        "folder",
        r##"<path d="M3.9 17.2V7.4a2 2 0 0 1 2-2h3.6l2 2.2h6.6a2 2 0 0 1 2 2v7.6a2 2 0 0 1-2 2H5.9a2 2 0 0 1-2-2z"/>"##,
    ),
    (
        "overview",
        r##"<rect x="3.8" y="5.6" width="10.4" height="8.4" rx="1.9"/><path d="M17 9.4h1.4a1.8 1.8 0 0 1 1.8 1.8v5.4a1.8 1.8 0 0 1-1.8 1.8h-6.8A1.8 1.8 0 0 1 9.8 17"/>"##,
    ),
    (
        "capture",
        r##"<path d="M4.4 8.4V6.6a2.2 2.2 0 0 1 2.2-2.2h1.8M15.6 4.4h1.8a2.2 2.2 0 0 1 2.2 2.2v1.8M19.6 15.6v1.8a2.2 2.2 0 0 1-2.2 2.2h-1.8M8.4 19.6H6.6a2.2 2.2 0 0 1-2.2-2.2v-1.8"/><circle cx="12" cy="12" r="3"/>"##,
    ),
    ("plus", r##"<path d="M12 5.4v13.2M5.4 12h13.2"/>"##),
    ("minus", r##"<path d="M5.4 12h13.2"/>"##),
    (
        "eye",
        r##"<path d="M3.4 12S6.4 6.4 12 6.4 20.6 12 20.6 12 17.6 17.6 12 17.6 3.4 12 3.4 12z"/><circle cx="12" cy="12" r="2.5"/>"##,
    ),
    (
        "eye-off",
        r##"<path d="M9.4 6.8a7.8 7.8 0 0 1 2.6-.4c5.6 0 8.6 5.6 8.6 5.6a15 15 0 0 1-2.2 2.9M6.6 8a13.4 13.4 0 0 0-3.2 4s3 5.6 8.6 5.6a8 8 0 0 0 3.8-.9M4.6 4.6l14.8 14.8"/>"##,
    ),
    (
        "image",
        r##"<rect x="4" y="5" width="16" height="14" rx="2.6"/><circle cx="9" cy="9.8" r="1.5"/><path d="M4.6 17l4.8-4.2 3.2 2.6 3-2.6 4 3.4"/>"##,
    ),
    (
        "display",
        r##"<rect x="3.6" y="4.8" width="16.8" height="11" rx="2.2"/><path d="M8.8 19.6h6.4M12 15.8v3.8"/>"##,
    ),
    (
        "contrast",
        r##"<circle cx="12" cy="12" r="7.8"/><path fill="#fff" stroke="none" d="M12 4.2a7.8 7.8 0 0 1 0 15.6z"/>"##,
    ),
    (
        "sparkle",
        r##"<path d="M11 5l1.5 4.5L17 11l-4.5 1.5L11 17l-1.5-4.5L5 11l4.5-1.5zM18 15.6v4M16 17.6h4"/>"##,
    ),
    (
        "frames",
        r##"<rect x="3.6" y="8.4" width="12" height="10" rx="2.2"/><path d="M8.4 5h9.4a2.6 2.6 0 0 1 2.6 2.6V14"/>"##,
    ),
    (
        "desktop",
        r##"<rect x="3.6" y="4.8" width="16.8" height="14.4" rx="2.4"/><path d="M9 16h6"/>"##,
    ),
    (
        "window",
        r##"<rect x="3.6" y="5" width="16.8" height="14" rx="2.4"/><path d="M3.6 9.4h16.8"/>"##,
    ),
    (
        "window-new",
        r##"<path d="M20.4 11V7.4A2.4 2.4 0 0 0 18 5H6a2.4 2.4 0 0 0-2.4 2.4v9.2A2.4 2.4 0 0 0 6 19h5.6M3.6 9.4h16.8M17.8 14.4v5.6M15 17.2h5.6"/>"##,
    ),
    (
        "key",
        r##"<rect x="4" y="4" width="16" height="16" rx="3.6"/><path d="M9.6 8.6v6.8M14.6 8.6l-5 4.2M11.4 11.4l3.4 4"/>"##,
    ),
    (
        "keyboard",
        r##"<rect x="3" y="6.4" width="18" height="11.2" rx="2.4"/><path d="M6.8 10.2h.01M10.3 10.2h.01M13.8 10.2h.01M17.3 10.2h.01M8.4 14h7.2"/>"##,
    ),
    (
        "mouse",
        r##"<rect x="7" y="3.8" width="10" height="16.4" rx="5"/><path d="M12 7.4v3"/>"##,
    ),
    (
        "bluetooth",
        r##"<path d="M7.4 8.4l9.2 7.2-4.6 4.2V4.2l4.6 4.2-9.2 7.2"/>"##,
    ),
    (
        "bolt",
        r##"<path d="M13.2 3.8L6 13.4h5l-.8 6.8 7.4-9.6h-5.2z"/>"##,
    ),
    (
        "flag",
        r##"<path d="M6 20.4V4.4M6 5.4h11.6l-2.6 3.9 2.6 3.9H6"/>"##,
    ),
    (
        "globe",
        r##"<circle cx="12" cy="12" r="7.8"/><path d="M4.2 12h15.6M12 4.2c2.4 2.2 3.5 4.8 3.5 7.8s-1.1 5.6-3.5 7.8c-2.4-2.2-3.5-4.8-3.5-7.8S9.6 6.4 12 4.2z"/>"##,
    ),
    (
        "access",
        r##"<circle cx="12" cy="12" r="8"/><circle fill="#fff" stroke="none" cx="12" cy="8" r="1.2"/><path d="M8.2 10.8l3.8.9 3.8-.9M12 11.7v2.6l-2 3.3M12 14.3l2 3.3"/>"##,
    ),
    (
        "user",
        r##"<circle cx="12" cy="8.6" r="3.6"/><path d="M5.2 19.4c.6-3.4 3.3-5.2 6.8-5.2s6.2 1.8 6.8 5.2"/>"##,
    ),
    (
        "assistant",
        r##"<rect x="5" y="8" width="14" height="10.6" rx="3"/><path d="M12 8V4.6M9.4 12.4v1.6M14.6 12.4v1.6M2.8 12v3M21.2 12v3"/>"##,
    ),
    (
        "update",
        r##"<path d="M19.2 9.6A7.8 7.8 0 0 0 5 9M4.8 14.4A7.8 7.8 0 0 0 19 15M19.6 5v4.6H15M4.4 19v-4.6H9"/>"##,
    ),
    (
        "info",
        r##"<circle cx="12" cy="12" r="7.8"/><path d="M12 11.2v4.6M12 8.2h.01"/>"##,
    ),
    (
        "warning",
        r##"<path d="M12 5l7.8 13.4H4.2zM12 10.2v3.6M12 16h.01"/>"##,
    ),
    (
        "close",
        r##"<path d="M6.8 6.8l10.4 10.4M17.2 6.8L6.8 17.2"/>"##,
    ),
    ("minimize", r##"<path d="M6.6 12.6h10.8"/>"##),
    (
        "maximize",
        r##"<rect x="6.6" y="6.6" width="10.8" height="10.8" rx="2"/>"##,
    ),
    (
        "restore",
        r##"<rect x="5.8" y="9.2" width="9" height="9" rx="1.8"/><path d="M9.4 6h6.4a2.2 2.2 0 0 1 2.2 2.2v6.4"/>"##,
    ),
    ("left", r##"<path d="M14 6.6L8.6 12l5.4 5.4"/>"##),
    ("right", r##"<path d="M10 6.6l5.4 5.4-5.4 5.4"/>"##),
    ("down", r##"<path d="M6.6 9.6l5.4 5.4 5.4-5.4"/>"##),
    (
        "arrow-left",
        r##"<path d="M19 12H5.6M10.8 6.8L5.6 12l5.2 5.2"/>"##,
    ),
    (
        "arrow-right",
        r##"<path d="M5 12h13.4M13.2 6.8l5.2 5.2-5.2 5.2"/>"##,
    ),
    (
        "arrow-up",
        r##"<path d="M12 19V5.6M6.8 10.8L12 5.6l5.2 5.2"/>"##,
    ),
    (
        "arrow-down",
        r##"<path d="M12 5v13.4M6.8 13.2l5.2 5.2 5.2-5.2"/>"##,
    ),
    ("check", r##"<path d="M5.6 12.6l4.2 4.2 8.6-9.4"/>"##),
    (
        "battery",
        r##"<rect x="2.8" y="7.6" width="16" height="9" rx="2.4"/><path d="M21.4 10.8v2.6"/>"##,
    ),
    (
        "pencil",
        r##"<path d="M5 19l.9-4L15.4 5.5a1.9 1.9 0 0 1 2.7 0l.4.4a1.9 1.9 0 0 1 0 2.7L9 18.1zM13.6 7.3l3.1 3.1"/>"##,
    ),
    (
        "trash",
        r##"<path d="M5 7.4h14M9.4 7.2V5.8A1.6 1.6 0 0 1 11 4.2h2a1.6 1.6 0 0 1 1.6 1.6v1.4M6.8 7.4l.7 10.5a2 2 0 0 0 2 1.9h5a2 2 0 0 0 2-1.9l.7-10.5M10.4 11.2v4.8M13.6 11.2v4.8"/>"##,
    ),
    (
        "pin",
        r##"<path d="M8.8 4.4h6.4M9.8 4.4v5.2L7 13.2h10l-2.8-3.6V4.4M12 13.2v6.4"/>"##,
    ),
    (
        "unpin",
        r##"<path d="M9.4 4.4h5.8M14.2 4.4v5.2l2.8 3.6h-.8M9.8 9.6L7 13.2h6.2M12 13.2v6.4M4.6 4.6l14.8 14.8"/>"##,
    ),
    (
        "undo",
        r##"<path d="M8.6 5L4.8 8.8l3.8 3.8M5.2 8.8h8.6a5 5 0 0 1 0 10H9"/>"##,
    ),
    (
        "open",
        r##"<path d="M13.6 4.8h5.6v5.6M18.8 5.2l-7.6 7.6M16.8 13.6v3.6a2 2 0 0 1-2 2H6.8a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2h3.6"/>"##,
    ),
    (
        "clock",
        r##"<circle cx="12" cy="12" r="7.8"/><path d="M12 7.4V12l3.2 1.9"/>"##,
    ),
    (
        "more",
        r##"<path stroke-width="3" d="M6 12h.01M12 12h.01M18 12h.01"/>"##,
    ),
    (
        "spacer",
        r##"<path d="M4.4 6.4v11.2M19.6 6.4v11.2M8 12h8M10.2 9.8L8 12l2.2 2.2M13.8 9.8L16 12l-2.2 2.2"/>"##,
    ),
    (
        "pulse",
        r##"<path d="M3.8 12.4h3.6l2.4-6.2 4 11.6 2.4-5.4h4"/>"##,
    ),
    (
        "note",
        r##"<path d="M6.6 4.6h10.8a2 2 0 0 1 2 2v7.2l-5.6 5.6H6.6a2 2 0 0 1-2-2V6.6a2 2 0 0 1 2-2zM13.8 19.2v-3.4a2 2 0 0 1 2-2h3.4M8.4 9h7.2M8.4 12.4h3.4"/>"##,
    ),
    (
        "music",
        r##"<path d="M9.6 16.8V6.8l8.8-1.8v10"/><circle cx="7.2" cy="16.8" r="2.4"/><circle cx="16" cy="15" r="2.4"/>"##,
    ),
];

thread_local! {
    static MASKS: RefCell<HashMap<(&'static str, i32), Vec<u8>>> = RefCell::default();
}

/// Hands over how much of each pixel the icon covers, in a square `side` pixels
/// wide. Every size is drawn once.
pub fn mask(name: &str, side: i32, paint: impl FnOnce(&[u8])) {
    let Some((name, shape)) = GLYPHS.iter().find(|(glyph, _)| *glyph == name) else {
        debug_assert!(false, "there is no icon named {name}");
        return;
    };
    MASKS.with_borrow_mut(|masks| {
        paint(
            masks
                .entry((name, side))
                .or_insert_with(|| draw(shape, side)),
        );
    });
}

fn draw(shape: &str, side: i32) -> Vec<u8> {
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">{shape}</svg>"##
    );
    let drawn = icons::render(svg.as_bytes(), side as u32);
    drawn.map_or_else(Vec::new, |picture| {
        picture.pixels().iter().map(|pixel| pixel.alpha()).collect()
    })
}

#[cfg(test)]
#[cfg(test)]
pub fn exists(name: &str) -> bool {
    GLYPHS.iter().any(|(glyph, _)| *glyph == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_drawn_and_stays_off_the_border() {
        let mut names: Vec<_> = GLYPHS.iter().map(|(name, _)| name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), GLYPHS.len());
        for (name, _) in GLYPHS {
            mask(name, 48, |mask| {
                assert_eq!(mask.len(), 48 * 48, "{name} is not valid");
                assert!(mask.iter().any(|alpha| *alpha > 200), "{name} is empty");
                let border = (0..48).any(|at| {
                    [at, 47 * 48 + at, at * 48, at * 48 + 47]
                        .iter()
                        .any(|pixel| mask[*pixel] > 0)
                });
                assert!(!border, "{name} touches the border");
            });
        }
    }
}
