use crate::core::framegen;
use crate::i18n;
use crate::services::development::{self, INJECTION, PERMISSIONS};
use crate::services::filters::{self, Rule};
use crate::services::updates;
use crate::shell::development::dangerous;
use crate::shell::theme::Font;

use crate::{
    services::apps,
    services::audio::{Level, Target},
    services::global_shortcuts,
    services::rules,
    services::settings::{self, Setting},
    services::shortcuts,
    services::status::Status,
    services::system,
    services::themes,
    shell::flyout::POWER,
    shell::icons::Icons,
    shell::input::{Input, Style},
    shell::prefs::{Act, Field, Knob, Menu, PAGES, Prefs, index_of, installed, page, resettable},
    shell::theme::{self, Art, BODY, CAPTION, Canvas, TITLE, accent, dim, on_accent, soft, text},
    shell::wallpaper,
};

mod connections;
mod desktop_pages;
mod device_pages;
mod framegen_pages;
mod inject_view;
mod model;
mod system_pages;
mod toast;
mod view;
mod view_rows;

use connections::*;
use desktop_pages::*;
use device_pages::*;
use framegen_pages::*;
use inject_view::*;
use model::*;
use system_pages::*;
pub use toast::*;
use view::*;

const SIDE: i32 = 248;
/// Below this width, as on half a small screen, the sidebar and the margins
/// give room to the controls.
const NARROW: i32 = 640;
/// Where the page starts to scroll, under its title.
const DROPDOWN_ROWS: usize = 7;
const TOP: i32 = 64;
const MARGIN: i32 = 28;

/// The widths of the sidebar and of the margins beside a page.
fn columns(width: i32) -> (i32, i32) {
    if width < NARROW {
        (200, 16)
    } else {
        (SIDE, MARGIN)
    }
}
const ROW: i32 = 54;
/// A row whose control goes under its texts.
const TALL_ROW: i32 = 98;
/// Width of drop-downs and sliders, so that controls line up.
const CONTROL: i32 = 224;
const SWATCH: i32 = 36;
const PAGE_ROW: i32 = 27;
/// Height of the search field above the pages.
const SEARCH: i32 = 48;

const SECTIONS: [(&str, &[usize]); 5] = [
    (
        "Personalization",
        &[page::APPEARANCE, page::DESKTOP, page::EFFECTS],
    ),
    (
        "Windows and tools",
        &[
            page::WINDOWS,
            page::SHORTCUTS,
            page::SCREENSHOT,
            page::APPLICATIONS,
            page::LAUNCHING,
        ],
    ),
    (
        "Devices",
        &[
            page::SCREEN,
            page::FRAMEGEN,
            page::SOUND,
            page::KEYBOARD,
            page::MOUSE,
        ],
    ),
    ("Connections", &[page::NETWORK, page::BLUETOOTH]),
    (
        "System",
        &[
            page::NOTIFICATIONS,
            page::POWER,
            page::LANGUAGE,
            page::ACCESSIBILITY,
            page::UPDATES,
            page::DEVELOPMENT,
            page::INJECTION,
            page::ABOUT,
        ],
    ),
];
const HEADER: i32 = 29;
const PROGRESS: i32 = 240;

/// Height of a section heading and of a page row. A low window trades the
/// headings for thin separators, so that every page stays reachable.
fn sidebar_rows(height: i32) -> (i32, i32) {
    let pages = SECTIONS.iter().map(|(_, pages)| pages.len()).sum::<usize>() as i32;
    let step = |header: i32| (height - SEARCH - SECTIONS.len() as i32 * header) / pages;
    if step(HEADER) >= 22 {
        (HEADER, step(HEADER).min(PAGE_ROW))
    } else {
        (4, step(4).clamp(16, PAGE_ROW))
    }
}

fn rows(page: usize, prefs: &Prefs, status: &Status, screen: &str) -> Vec<Row> {
    match page {
        page::DESKTOP => desktop_rows(prefs),
        page::NETWORK => network_rows(prefs),
        page::BLUETOOTH => bluetooth_rows(prefs),
        page::NOTIFICATIONS => notification_rows(prefs),
        page::FRAMEGEN => framegen_rows(prefs, screen),
        page::UPDATES => update_rows(prefs),
        page::DEVELOPMENT => development_rows(prefs),
        page::INJECTION => injection_rows(prefs),
        page::ACCESSIBILITY => accessibility_rows(),
        page::SCREENSHOT => screenshot_rows(prefs),
        page::EFFECTS => effects_rows(prefs),
        page::APPEARANCE => appearance_rows(prefs),
        page::SCREEN => screen_rows(prefs, screen),
        page::KEYBOARD => keyboard_rows(prefs),
        page::MOUSE => mouse_rows(prefs),
        page::SHORTCUTS => shortcuts_rows(prefs),
        page::WINDOWS => windows_rows(prefs),
        page::APPLICATIONS => applications_rows(prefs),
        page::LAUNCHING => launching_rows(prefs),
        page::SOUND => sound_rows(prefs, status),
        page::POWER => power_rows(prefs, status),
        page::LANGUAGE => language_rows(prefs),
        _ => about_rows(prefs),
    }
}

pub struct Painted {
    pub canvas: Canvas,
    pub hits: Vec<(Area, Act)>,
    pub tracks: Vec<(Knob, i32, i32)>,
}

pub fn paint(
    art: &mut Art,
    prefs: &mut Prefs,
    hover: Option<Act>,
    status: &Status,
    screen: &str,
    (width, height): (i32, i32),
) -> Painted {
    let bold = art.font.as_ref().map(Font::strong);
    let mut view = View {
        values: prefs.staged.clone(),
        max_scale: prefs
            .cache
            .capabilities
            .max_scale
            .max(settings::SCALE.min + settings::SCALE.step),
        canvas: Canvas::new(width, height),
        font: art.font.as_ref(),
        bold: bold.as_ref(),
        icons: &mut art.icons,
        slides: &mut art.slides,
        hover,
        confirm: prefs.confirm.clone(),
        hits: Vec::new(),
        tracks: Vec::new(),
        drag: prefs.drag.map(|drag| drag.0),
        order: Vec::new(),
        thumbnails: &prefs.thumbnails,
        focus: prefs.focus,
        trash: prefs.trash,
    };
    let (side, margin) = columns(width);
    view.canvas
        .rounded((0, 0, width, height), 0, theme::ground());
    view.canvas
        .rounded((0, 0, side, height), 0, theme::surface());
    view.canvas.upright(side, 0, height);

    let content = (width - side - margin * 2).clamp(240, 700);
    let x = side + (width - side - content) / 2;
    let search = apps::fold(prefs.search.text());

    const BAR: i32 = 64;
    let pending = prefs.pending();
    let bottom = if pending > 0 { height - BAR } else { height };
    view.canvas.clip = (TOP, bottom);
    let mut y = TOP - prefs.scroll;
    if search.is_empty() {
        y = view.rows(rows(prefs.page, prefs, status, screen), x, y, content);
        if resettable(prefs.page) {
            view.link(x + 2, y + 6, "Restore defaults", Act::ResetPage(prefs.page));
            y += 34;
        }
    } else {
        let mut found = 0;
        for page in (0..PAGES.len()).filter(|&page| page != page::ABOUT) {
            let mut matches: Vec<Row> = rows(page, prefs, status, screen)
                .into_iter()
                .filter(|item| {
                    !matches!(item.control, Control::Heading | Control::Note)
                        && apps::fold(&format!(
                            "{} {}",
                            i18n::tr(&item.title),
                            i18n::tr(&item.detail)
                        ))
                        .contains(&search)
                })
                .collect();
            if apps::fold(i18n::tr(PAGES[page].0)).contains(&search) && matches.is_empty() {
                matches.push(row(
                    i18n::fill("Open {}", &[i18n::tr(PAGES[page].0)]),
                    "",
                    Control::Buttons(vec![("Open".into(), Act::Page(page))]),
                ));
            }
            if matches.is_empty() {
                continue;
            }
            found += matches.len();
            y += view.row(heading(PAGES[page].0), x, y, content);
            y = view.rows(matches, x, y, content);
        }
        if found == 0 {
            y += view.row(note("No setting found."), x, y, content);
        }
    }
    let overflow = (y + prefs.scroll + 16 - bottom).max(0);
    prefs.overflow = overflow;
    if overflow > 0 {
        let track = bottom - TOP;
        let thumb = (track * track / (track + overflow)).max(32);
        let at = TOP + (track - thumb) * prefs.scroll.min(overflow) / overflow;
        view.canvas
            .rounded((width - 8, at, 4, thumb), 2, theme::faint());
    }
    view.canvas.clip = (0, height);

    if pending > 0 {
        view.canvas.divider(side + 1, bottom, width - side - 1);
        let top = bottom + 15;
        let apply_width = view.button_width("Apply") + 36;
        let mut at = x + content - apply_width;
        view.button((at, top, apply_width, 34), "Apply", Act::Apply, true);
        let discard = view.button_width("Discard") + 8;
        at -= discard + 8;
        view.button((at, top, discard, 34), "Discard", Act::Discard, false);
        view.write("Unapplied changes", x, top + 22, at - 12, dim());
    }

    let header = if search.is_empty() {
        PAGES[prefs.page].0
    } else {
        "Results"
    };
    view.title(header, TITLE, x, 42, x + content);

    let field = (12, 6, side - 24, 34);
    let style = Style {
        search: true,
        focused: prefs.focus == Some(Field::Search),
        secret: false,
    };
    prefs
        .search
        .paint(&mut view.canvas, view.font, field, "Search", style);
    view.hit(field, Act::Focus(Field::Search));

    let (header, step) = sidebar_rows(height);
    let mut top = SEARCH;
    for (section, pages) in SECTIONS {
        if header == HEADER {
            view.caption(section, 23, top + 21, side - 12);
        } else {
            view.canvas.divider(23, top + header / 2, side - 46);
        }
        top += header;
        for &index in pages {
            let (name, icon) = PAGES[index];
            let area = (12, top, side - 24, step);
            let act = Act::Page(index);
            let current = index == prefs.page && prefs.search.is_empty();
            if current {
                view.canvas.selected(area, 7);
            } else if view.hover.as_ref() == Some(&act) {
                view.canvas.rounded(area, 7, soft());
            }
            let color = if current { text() } else { dim() };
            view.canvas
                .glyph(icon, (23, top + (step - 18) / 2), 18, color);
            view.write(name, 51, top + step / 2 + 5, area.0 + area.2, text());
            view.hit(area, act);
            top += step;
        }
    }

    if let Some(dropdown) = &prefs.dropdown {
        let anchor = view
            .hits
            .iter()
            .find(|(_, act)| *act == Act::Open(dropdown.menu))
            .map_or((width / 2 - CONTROL / 2, TOP, CONTROL, 34), |(area, _)| {
                *area
            });
        view.hits.clear();
        view.tracks.clear();
        view.hit((0, 0, width, height), Act::Dismiss);
        let matches = dropdown.matches();
        // A short list needs no search; typing still narrows it.
        let searched = dropdown.items.len() > DROPDOWN_ROWS || !dropdown.query.is_empty();
        let head = if searched { 48 } else { 6 };
        let line_height = 36;
        let wanted = matches.len().clamp(1, DROPDOWN_ROWS) as i32;
        let (ax, ay, aw, ah) = anchor;
        let below = height - (ay + ah + 4) - 8;
        let above = ay - 4 - 8;
        let fits = |room: i32| ((room - head - 6) / line_height).max(0);
        // Under its field, or over it when there is more room there.
        let downward = fits(below) >= wanted || below >= above;
        let visible = wanted
            .min(fits(if downward { below } else { above }))
            .max(1);
        let box_width = aw.max(260).min(width - 16);
        let box_height = head + visible * line_height + 6;
        let bx = (ax + aw - box_width).clamp(8, (width - box_width - 8).max(8));
        let by = if downward {
            ay + ah + 4
        } else {
            ay - 4 - box_height
        };
        view.canvas
            .glow((bx, by, box_width, box_height), 12, 10, theme::shade(110));
        view.canvas
            .rounded((bx, by, box_width, box_height), 12, theme::raised());
        view.canvas
            .ring((bx, by, box_width, box_height), 12, 1, theme::edge());
        if searched {
            let query = (bx + 6, by + 6, box_width - 12, 34);
            let style = Style {
                search: true,
                focused: true,
                secret: false,
            };
            dropdown
                .query
                .paint(&mut view.canvas, view.font, query, "Type to search", style);
            view.hit(query, Act::Focus(Field::Dropdown));
            view.canvas.divider(bx + 10, by + head - 3, box_width - 20);
        }
        let display = |index: usize, prefix: &str| {
            prefs.cache.displays.get(index).map(|(name, _, current)| {
                let chosen = prefs.read(&format!("{prefix}-{name}"));
                if chosen.is_empty() && prefix == "mode" {
                    current.clone()
                } else {
                    chosen
                }
            })
        };
        let current: Vec<String> = match dropdown.menu {
            Menu::Layout => prefs
                .layouts()
                .iter()
                .map(|(l, v)| format!("{l}:{v}"))
                .collect(),
            Menu::Icons => vec![prefs.read(settings::ICON_THEME)],
            Menu::Cursors => vec![prefs.read(settings::CURSOR_THEME)],
            Menu::Gtk => vec![prefs.read(settings::GTK_THEME)],
            Menu::Language => vec![prefs.read(settings::LANGUAGE)],
            Menu::Region => vec![prefs.read(settings::REGION)],
            Menu::Timezone => vec![prefs.read(settings::TIMEZONE)],
            Menu::Program
            | Menu::Shortcut
            | Menu::Framegen
            | Menu::OfflineGame
            | Menu::Arguments
            | Menu::Injection => Vec::new(),
            Menu::FramegenFps => vec![prefs.read(settings::FRAMEGEN_FPS_KIND.key)],
            Menu::FramegenQuality => vec![prefs.read(settings::FRAMEGEN_QUALITY.key)],
            Menu::Output => vec![status.sound.output.clone()],
            Menu::Input => vec![status.sound.input.clone()],
            Menu::Profile(index) => display(index, "profile").into_iter().collect(),
            Menu::Mode(index) => display(index, "mode").into_iter().collect(),
        };
        let first = dropdown
            .first
            .min(matches.len().saturating_sub(visible as usize));
        for (line, &index) in matches
            .iter()
            .skip(first)
            .take(visible as usize)
            .enumerate()
        {
            let top = by + head + line as i32 * line_height;
            if line > 0 {
                view.canvas.divider(bx + 14, top - 1, box_width - 28);
            }
            let area = (bx + 6, top + 1, box_width - 12, line_height - 2);
            let act = Act::Pick(index);
            let chosen = current.contains(&dropdown.items[index].1);
            if chosen {
                view.canvas.selected(area, 8);
            } else if view.hover.as_ref() == Some(&act) {
                view.canvas.rounded(area, 8, soft());
            }
            let color = text();
            let mut left = area.0 + 14;
            if let Some(icon) = dropdown.icons.get(index) {
                let at = (area.0 + 10, area.1 + (line_height - 2 - 24) / 2);
                if let Some(pixmap) = view.icons.get(icon, 24) {
                    view.canvas.pixmap(pixmap, at);
                } else {
                    view.canvas.rounded((at.0, at.1, 24, 24), 7, soft());
                }
                left += 30;
            }
            view.write(
                &dropdown.items[index].0,
                left,
                area.1 + line_height / 2 + 4,
                area.0 + area.2 - 8,
                color,
            );
            view.hit(area, act);
        }
        if matches.is_empty() {
            view.write(
                "Nothing found",
                bx + 20,
                by + head + 23,
                bx + box_width,
                dim(),
            );
        }
        // Where the list is cut, say so.
        if matches.len() > visible as usize {
            let track = box_height - head - 12;
            let thumb = (track * visible / matches.len() as i32).max(24);
            let at = by
                + head
                + 6
                + (track - thumb) * first as i32 / (matches.len() as i32 - visible).max(1);
            view.canvas
                .rounded((bx + box_width - 5, at, 3, thumb), 1, theme::faint());
        }
        if let Some(dropdown) = &mut prefs.dropdown {
            dropdown.rows = visible as usize;
        }
    }

    if let Some(dialog) = &mut prefs.inject {
        view.injection_window(dialog, (width, height));
    }

    if prefs.dropdown.is_some() {
        view.order.retain(|(_, act)| matches!(act, Act::Pick(_)));
    }
    let focused = prefs
        .cursor
        .as_ref()
        .and_then(|cursor| view.order.iter().find(|(_, act)| act == cursor))
        .map(|(area, _)| *area);
    if let Some((x, y, w, h)) = focused {
        let color = text();
        view.canvas.rounded((x - 4, y - 4, w + 8, 2), 1, color);
        view.canvas.rounded((x - 4, y + h + 2, w + 8, 2), 1, color);
        view.canvas.rounded((x - 4, y - 4, 2, h + 8), 1, color);
        view.canvas.rounded((x + w + 2, y - 4, 2, h + 8), 1, color);
        if std::mem::take(&mut prefs.follow) && x > side && prefs.dropdown.is_none() {
            let wanted = if y < TOP {
                prefs.scroll + y - TOP - 12
            } else if y + h > bottom {
                prefs.scroll + y + h - bottom + 12
            } else {
                prefs.scroll
            };
            if wanted.clamp(0, prefs.overflow) != prefs.scroll {
                prefs.scroll = wanted.clamp(0, prefs.overflow);
                prefs.revision += 1;
            }
        }
    }
    prefs.order = view.order.iter().map(|(_, act)| act.clone()).collect();

    Painted {
        canvas: view.canvas,
        hits: view.hits,
        tracks: view.tracks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_refresh_rate_of_a_mode() {
        let mode = |form: &str| i18n::fill(form, &["1366", "768", "60"]);
        let shown = format!("HDMI-A-1|{}", mode("{} × {} at {} Hz"));
        assert_eq!(refresh_of(&shown), Some(60.0));
        assert_eq!(refresh_of("none"), None);
    }

    #[test]
    fn every_page_has_an_icon() {
        for (name, icon) in PAGES {
            assert!(crate::shell::glyphs::exists(icon), "{name}");
        }
    }

    #[test]
    fn every_page_fits_the_sidebar_of_a_low_window() {
        let pages = SECTIONS.iter().map(|(_, pages)| pages.len()).sum::<usize>() as i32;
        for height in [440, 500, 600, 800] {
            let (header, step) = sidebar_rows(height);
            assert!(
                SEARCH + SECTIONS.len() as i32 * header + pages * step <= height,
                "{height}"
            );
        }
    }
}
