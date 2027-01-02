use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use crate::core::wake::wake;
use crate::services::settings;
use cosmic_text::{
    Align, Attrs, Buffer, Ellipsize, EllipsizeHeightLimit, Family, FontSystem, Metrics, Shaping,
    SwashCache, SwashContent, Weight, Wrap,
    fontdb::{Database, Source},
};

/// Regular, strong and thin of each style: the default look is set in Noto
/// Sans, Graphite in Overpass, with Noto when it is missing.
const BEACON: [&[&str]; 3] = [
    &["/usr/share/fonts/noto/NotoSans-Regular.ttf"],
    &["/usr/share/fonts/noto/NotoSans-Bold.ttf"],
    &["/usr/share/fonts/noto/NotoSans-Light.ttf"],
];
const GRAPHITE: [&[&str]; 3] = [
    &[
        "/usr/share/fonts/TTF/overpass-regular.ttf",
        "/usr/share/fonts/noto/NotoSans-Regular.ttf",
    ],
    &[
        "/usr/share/fonts/TTF/overpass-semibold.ttf",
        "/usr/share/fonts/noto/NotoSans-Bold.ttf",
    ],
    &[
        "/usr/share/fonts/TTF/overpass-light.ttf",
        "/usr/share/fonts/noto/NotoSans-Light.ttf",
    ],
];
const STRONG: usize = 1;
const THIN: usize = 2;

/// Shaped lines kept, several pages of text.
const SHAPED: usize = 4096;

/// Text, family, weight, size, width and wrapping: all that changes a layout.
type Layout = (String, Arc<str>, u16, u32, Option<u32>, bool);

struct Engine {
    system: FontSystem,
    /// Shaping costs far more than drawing, and pages are repainted whole.
    shaped: HashMap<Layout, Rc<Buffer>>,
    glyphs: SwashCache,
    loading: Option<mpsc::Receiver<Database>>,
}

type Face = (Arc<str>, Weight);

#[derive(Clone)]
pub struct Font {
    engine: Rc<RefCell<Engine>>,
    /// The faces of each style, so that changing it needs no reload.
    faces: Rc<[[Face; 3]; 2]>,
    weight: usize,
}

fn locale() -> String {
    ["LC_ALL", "LC_CTYPE", "LANG"]
        .into_iter()
        .find_map(|key| std::env::var(key).ok().filter(|value| !value.is_empty()))
        .and_then(|value| value.split('.').next().map(|name| name.replace('_', "-")))
        .filter(|name| name != "C" && name != "POSIX")
        .unwrap_or_else(|| "en-US".into())
}

fn add(database: &mut Database, paths: &[&str]) -> Option<Face> {
    paths.iter().find_map(|&path| {
        let data = std::fs::read(path)
            .map_err(|error| eprintln!("font {path} unavailable: {error}"))
            .ok()?;
        let id = *database
            .load_font_source(Source::Binary(Arc::new(data)))
            .first()?;
        let face = database.face(id)?;
        let family = face.families.first()?.0.as_str();
        Some((Arc::from(family), face.weight))
    })
}

/// The font of the interface. Its three weights are read at once; every other
/// installed font, needed for other scripts and emoji, is indexed in a thread so
/// that login does not wait for it.
pub fn load() -> Option<Font> {
    let mut database = Database::new();
    let mut style = |paths: [&[&str]; 3]| {
        let face = add(&mut database, paths[0])?;
        let strong = add(&mut database, paths[1]).unwrap_or_else(|| face.clone());
        let thin = add(&mut database, paths[2]).unwrap_or_else(|| face.clone());
        Some([face, strong, thin])
    };
    let beacon = style(BEACON);
    let graphite = style(GRAPHITE);
    let faces = match (beacon, graphite) {
        (Some(beacon), Some(graphite)) => [beacon, graphite],
        (Some(one), None) | (None, Some(one)) => [one.clone(), one],
        (None, None) => return None,
    };
    let mut full = database.clone();
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(1));
        full.load_system_fonts();
        let _ = send.send(full);
        wake();
    });
    let engine = Rc::new(RefCell::new(Engine {
        system: FontSystem::new_with_locale_and_db(locale(), database),
        shaped: HashMap::new(),
        glyphs: SwashCache::new(),
        loading: Some(receive),
    }));
    Some(Font {
        engine,
        faces: Rc::new(faces),
        weight: 0,
    })
}

impl Font {
    fn face(&self) -> &Face {
        &self.faces[usize::from(!settings::beacon())][self.weight]
    }

    /// For titles, names and what is chosen.
    pub fn strong(&self) -> Self {
        Self {
            weight: STRONG,
            ..self.clone()
        }
    }

    /// For very large text, such as the clock of the lock screen.
    pub fn thin(&self) -> Self {
        Self {
            weight: THIN,
            ..self.clone()
        }
    }

    /// True once, when the installed fonts have been indexed and text painted
    /// before that may change.
    pub fn loaded(&self) -> bool {
        let mut engine = self.engine.borrow_mut();
        let Some(Ok(database)) = engine.loading.as_ref().map(mpsc::Receiver::try_recv) else {
            return false;
        };
        engine.system = FontSystem::new_with_locale_and_db(locale(), database);
        engine.glyphs = SwashCache::new();
        engine.shaped.clear();
        engine.loading = None;
        true
    }

    fn shape(
        &self,
        system: &mut FontSystem,
        shaped: &mut HashMap<Layout, Rc<Buffer>>,
        text: &str,
        size: f32,
        width: Option<f32>,
        wrap: Wrap,
    ) -> Rc<Buffer> {
        let key = (
            text.to_string(),
            self.face().0.clone(),
            self.face().1.0,
            size.to_bits(),
            width.map(f32::to_bits),
            wrap == Wrap::None,
        );
        if let Some(buffer) = shaped.get(&key) {
            return buffer.clone();
        }
        let mut buffer = Buffer::new(system, Metrics::new(size, size * 1.3));
        buffer.set_wrap(wrap);
        if width.is_some() && wrap == Wrap::None {
            buffer.set_ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)));
        }
        buffer.set_size(width, None);
        let attrs = Attrs::new()
            .family(Family::Name(&self.face().0))
            .weight(self.face().1);
        buffer.set_text(text, &attrs, Shaping::Advanced, Some(Align::Left));
        buffer.shape_until_scroll(system, false);
        if shaped.len() >= SHAPED {
            shaped.clear();
        }
        let buffer = Rc::new(buffer);
        shaped.insert(key, buffer.clone());
        buffer
    }

    pub fn width(&self, text: &str, size: f32) -> f32 {
        let mut engine = self.engine.borrow_mut();
        let Engine { system, shaped, .. } = &mut *engine;
        let buffer = self.shape(system, shaped, &single_line(text), size, None, Wrap::None);
        buffer
            .layout_runs()
            .map(|run| run.line_w)
            .fold(0.0, f32::max)
    }

    /// Where the caret before byte `at` is drawn. Prefix widths are wrong for
    /// right-to-left text, so it is read from the layout of the whole line.
    pub fn caret(&self, text: &str, at: usize, size: f32) -> f32 {
        let mut engine = self.engine.borrow_mut();
        let Engine { system, shaped, .. } = &mut *engine;
        let buffer = self.shape(system, shaped, &single_line(text), size, None, Wrap::None);
        let Some(run) = buffer.layout_runs().next() else {
            return 0.0;
        };
        if let Some(glyph) = run.glyphs.iter().find(|g| g.start <= at && at < g.end) {
            let part = (at - glyph.start) as f32 / (glyph.end - glyph.start) as f32;
            let part = if glyph.level.is_rtl() {
                1.0 - part
            } else {
                part
            };
            return glyph.x + glyph.w * part;
        }
        match run.glyphs.iter().max_by_key(|g| g.end) {
            Some(last) if last.level.is_rtl() => last.x,
            Some(last) => last.x + last.w,
            None => 0.0,
        }
    }

    /// Breaks text into lines no wider than `width`, at words where possible.
    pub fn wrap(&self, text: &str, size: f32, width: i32) -> Vec<String> {
        let mut engine = self.engine.borrow_mut();
        let Engine { system, shaped, .. } = &mut *engine;
        let buffer = self.shape(
            system,
            shaped,
            text,
            size,
            Some(width.max(1) as f32),
            Wrap::WordOrGlyph,
        );
        buffer
            .layout_runs()
            .map(|run| {
                let start = run.glyphs.iter().map(|glyph| glyph.start).min();
                let end = run.glyphs.iter().map(|glyph| glyph.end).max();
                match (start, end) {
                    (Some(start), Some(end)) => run.text[start..end].to_string(),
                    _ => String::new(),
                }
            })
            .collect()
    }

    /// Draws one line starting at `x` on `baseline`, ending in "…" when it does
    /// not fit in `width`. `pixel` receives position, color and coverage.
    pub fn draw(
        &self,
        text: &str,
        size: f32,
        (x, baseline): (i32, i32),
        width: i32,
        color: [u8; 4],
        mut pixel: impl FnMut(i32, i32, [u8; 4], f32),
    ) {
        if width <= 0 {
            return;
        }
        let mut engine = self.engine.borrow_mut();
        let Engine {
            system,
            glyphs,
            shaped,
            ..
        } = &mut *engine;
        let buffer = self.shape(
            system,
            shaped,
            &single_line(text),
            size,
            Some(width as f32),
            Wrap::None,
        );
        let Some(run) = buffer.layout_runs().next() else {
            return;
        };
        for glyph in run.glyphs {
            let placed = glyph.physical((x as f32, baseline as f32), 1.0);
            let Some(image) = glyphs.get_image(system, placed.cache_key) else {
                continue;
            };
            let (left, top) = (
                placed.x + image.placement.left,
                placed.y - image.placement.top,
            );
            let columns = image.placement.width as usize;
            if columns == 0 {
                continue;
            }
            let at = |index: usize| {
                (
                    left + (index % columns) as i32,
                    top + (index / columns) as i32,
                )
            };
            match image.content {
                SwashContent::Color => {
                    for (index, rgba) in image.data.as_chunks::<4>().0.iter().enumerate() {
                        let (column, row) = at(index);
                        pixel(
                            column,
                            row,
                            [rgba[0], rgba[1], rgba[2], rgba[3]],
                            color[3] as f32 / 255.0,
                        );
                    }
                }
                _ => {
                    for (index, coverage) in image.data.iter().enumerate() {
                        let (column, row) = at(index);
                        pixel(column, row, color, *coverage as f32 / 255.0);
                    }
                }
            }
        }
    }
}

fn single_line(text: &str) -> std::borrow::Cow<'_, str> {
    if text.contains(['\n', '\r']) {
        text.replace(['\n', '\r'], " ").into()
    } else {
        text.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_wraps_and_is_cut_to_the_given_width() {
        let Some(font) = load() else {
            return;
        };
        let text = "a long line of words that does not fit\n\nand a second paragraph";
        let lines = font.wrap(text, 14.0, 90);
        assert!(lines.len() > 3);
        assert!(lines.contains(&String::new()));
        assert!(
            lines
                .iter()
                .all(|line| font.width(line.trim_end(), 14.0) <= 90.0)
        );
        let mut right = 0;
        font.draw(text, 14.0, (0, 20), 90, [255; 4], |x, _, _, coverage| {
            if coverage > 0.0 {
                right = right.max(x);
            }
        });
        assert!(right > 40 && right < 92, "{right}");
    }

    #[test]
    fn the_caret_follows_the_reading_direction() {
        let Some(font) = load() else {
            return;
        };
        let latin = "abc";
        assert!(font.caret(latin, 0, 14.0) < font.caret(latin, 1, 14.0));
        assert!((font.caret(latin, 3, 14.0) - font.width(latin, 14.0)).abs() < 1.0);
        let hebrew = "\u{5d0}\u{5d1}\u{5d2}";
        assert!(font.caret(hebrew, 0, 14.0) > font.caret(hebrew, 2, 14.0));
        assert!(font.caret(hebrew, hebrew.len(), 14.0) < 1.0);
    }

    #[test]
    fn the_weights_of_the_interface_differ() {
        let Some(font) = load() else {
            return;
        };
        let width = |font: &Font| font.width("Lume is a lighthouse", 14.0);
        assert!(width(&font.strong()) >= width(&font));
        assert!(width(&font.thin()) <= width(&font.strong()));
    }
}
