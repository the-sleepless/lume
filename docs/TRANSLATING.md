# Translating Lume

The interface is written in English; each other language is one gettext file in `po/`: Portuguese (`pt.po`), Spanish (`es.po`), French (`fr.po`) and German (`de.po`).

## Improving a translation

Edit the `msgstr` lines. Keep every `{}` of the `msgid`, in the same order, and prefer short text: panels, buttons and rows have fixed widths.

## Adding a language

1. Copy `po/pt.po` to `po/<code>.po` (the two-letter code of the locale) and translate every `msgstr`.
2. Add the code to `LANGUAGES` in `src/i18n.rs` and raise the array length.
3. Run `cargo test`: it fails on missing or unknown text and on lost `{}`.
4. Run Lume with that locale and look at the settings, the menus and the lock screen.

The bundled font covers Latin, Greek and Cyrillic. Other scripts need their font installed (`noto-fonts-cjk` for Chinese, Japanese and Korean).

## Adding interface text

Text drawn with `Canvas::text` is translated by itself: add its `msgid` to every file. A composed phrase uses `i18n::fill` with `{}` places. Content that is not Lume's (window titles, file names, notifications, typed text) is drawn with `Canvas::raw`.
