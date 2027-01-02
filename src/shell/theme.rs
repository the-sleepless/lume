use crate::i18n;
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::atomic::{AtomicU32, Ordering},
};

use resvg::tiny_skia::Pixmap;
use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    utils::{Logical, Rectangle, Size, Transform},
};

use crate::shell::shadow::{self, Depth};
use crate::{
    services::settings,
    shell::{
        font, glyphs,
        icons::{Icons, Symbol},
    },
};

pub use crate::shell::font::Font;

/// Each accent: in the dark theme, then in the light one as a thin mark, as a
/// filled shape and as text.
const ACCENTS: [[[u8; 4]; 4]; 5] = [
    [
        [240, 179, 91, 255],
        [204, 130, 24, 255],
        [224, 154, 46, 255],
        [150, 88, 12, 255],
    ],
    [
        [96, 190, 178, 255],
        [20, 136, 128, 255],
        [44, 168, 158, 255],
        [16, 112, 106, 255],
    ],
    [
        [122, 172, 228, 255],
        [46, 116, 196, 255],
        [88, 152, 222, 255],
        [38, 96, 168, 255],
    ],
    [
        [142, 190, 128, 255],
        [74, 140, 70, 255],
        [112, 178, 104, 255],
        [56, 112, 56, 255],
    ],
    [
        [232, 138, 126, 255],
        [204, 84, 74, 255],
        [226, 116, 104, 255],
        [170, 66, 58, 255],
    ],
];

/// The accent of the default look: white on black, near black on white.
const PLAIN: [[u8; 4]; 4] = [
    [255, 255, 255, 255],
    [22, 22, 22, 255],
    [22, 22, 22, 255],
    [22, 22, 22, 255],
];

pub const INK: [u8; 4] = [24, 25, 28, 255];
pub const WHITE: [u8; 4] = [250, 252, 252, 255];

/// Sizes of text; `Canvas::text` writes the body.
pub const CAPTION: f32 = 12.5;
pub const BODY: f32 = 14.0;
pub const TITLE: f32 = 23.0;

pub fn pick(dark: [u8; 4], light: [u8; 4]) -> [u8; 4] {
    if settings::light() { light } else { dark }
}

/// A color of each style, dark and light.
fn styled(beacon: [[u8; 4]; 2], graphite: [[u8; 4]; 2]) -> [u8; 4] {
    let [dark, light] = if settings::beacon() { beacon } else { graphite };
    pick(dark, light)
}

/// Corners are square in the default look.
pub fn corner(radius: i32) -> i32 {
    if settings::beacon() { 0 } else { radius }
}

fn contrast() -> bool {
    settings::CONTRAST.get() == 1
}

fn hsv(hue: f32, saturation: f32, value: f32) -> [u8; 4] {
    let channel = |offset: f32| {
        let k = (offset + hue / 60.0) % 6.0;
        let amount = value - value * saturation * k.min(4.0 - k).clamp(0.0, 1.0);
        (amount * 255.0) as u8
    };
    [channel(5.0), channel(3.0), channel(1.0), 255]
}

fn luminance(color: [u8; 4]) -> f32 {
    let linear = |value: u8| {
        let value = value as f32 / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color[0]) + 0.7152 * linear(color[1]) + 0.0722 * linear(color[2])
}

pub fn ink_on(color: [u8; 4]) -> [u8; 4] {
    if luminance(color) > 0.2 { INK } else { WHITE }
}

/// Below this a text keeps 4.5 to 1 against white.
const READABLE: f32 = 0.18;

fn shades(index: usize, hue: i32) -> [[u8; 4]; 4] {
    if index == settings::WHITE_ACCENT {
        return PLAIN;
    }
    ACCENTS.get(index).copied().unwrap_or_else(|| {
        let hue = hue as f32;
        let text = (0..6)
            .map(|step| hsv(hue, 0.8, 0.55 - step as f32 * 0.04))
            .find(|color| luminance(*color) < READABLE);
        [
            hsv(hue, 0.5, 0.9),
            hsv(hue, 0.8, 0.74),
            hsv(hue, 0.68, 0.87),
            text.unwrap_or(INK),
        ]
    })
}

fn chosen() -> [[u8; 4]; 4] {
    shades(settings::ACCENT.get(), settings::HUE.get() as i32)
}

/// The accent as a filled shape, for any choice of the settings.
pub fn accent_of(index: usize, hue: i32) -> [u8; 4] {
    let [dark, _, fill, _] = shades(index, hue);
    pick(dark, fill)
}

/// What is lit: where the user is and what is on. Thin marks use this one,
/// filled shapes `fill` and letters `accent_text`.
pub fn accent() -> [u8; 4] {
    let [dark, mark, ..] = chosen();
    pick(dark, mark)
}

pub fn fill() -> [u8; 4] {
    accent_of(settings::ACCENT.get(), settings::HUE.get() as i32)
}

pub fn accent_text() -> [u8; 4] {
    let [dark, .., text] = chosen();
    pick(dark, text)
}

pub fn on_accent() -> [u8; 4] {
    ink_on(fill())
}

/// The glow around a lit mark.
pub fn halo() -> [u8; 4] {
    faded(fill(), if settings::light() { 115 } else { 140 })
}

pub fn focus() -> [u8; 4] {
    faded(accent_text(), 200)
}

pub fn faded([r, g, b, _]: [u8; 4], alpha: u8) -> [u8; 4] {
    [r, g, b, alpha]
}

pub fn text() -> [u8; 4] {
    styled(
        [[217, 217, 217, 255], [26, 26, 26, 255]],
        [[236, 237, 239, 255], [30, 32, 36, 255]],
    )
}

pub fn dim() -> [u8; 4] {
    if contrast() {
        pick([220, 222, 226, 255], [44, 46, 52, 255])
    } else {
        styled(
            [[140, 140, 140, 255], [94, 94, 94, 255]],
            [[162, 166, 173, 255], [92, 96, 104, 255]],
        )
    }
}

/// Marks that only have to be noticed, never read.
pub fn faint() -> [u8; 4] {
    faded(dim(), if contrast() { 200 } else { 115 })
}

/// Errors and what cannot be undone.
pub fn alarm() -> [u8; 4] {
    pick([242, 132, 114, 255], [185, 58, 39, 255])
}

pub fn alarm_soft() -> [u8; 4] {
    faded(alarm(), if settings::light() { 31 } else { 41 })
}

pub fn good() -> [u8; 4] {
    pick([124, 199, 154, 255], [44, 122, 75, 255])
}

/// Bars, title bars and side columns.
pub fn surface() -> [u8; 4] {
    styled(
        [[10, 10, 10, 255], [242, 242, 242, 255]],
        [[26, 27, 30, 255], [242, 242, 244, 255]],
    )
}

/// What is under the pointer or picked.
pub fn soft() -> [u8; 4] {
    match contrast() {
        true => pick([200, 203, 210, 84], [40, 44, 52, 66]),
        false => styled(
            [[255, 255, 255, 22], [0, 0, 0, 20]],
            [[200, 203, 210, 43], [40, 44, 52, 31]],
        ),
    }
}

pub fn ground() -> [u8; 4] {
    styled(
        [[0, 0, 0, 255], [255, 255, 255, 255]],
        [[17, 18, 20, 255], [255, 255, 255, 255]],
    )
}

/// Cards on `ground`.
pub fn raised() -> [u8; 4] {
    styled(
        [[10, 10, 10, 255], [247, 247, 247, 255]],
        [[36, 38, 42, 255], [247, 247, 248, 255]],
    )
}

/// Cards on glass.
pub fn pane() -> [u8; 4] {
    styled(
        [[255, 255, 255, 10], [0, 0, 0, 8]],
        [[200, 203, 210, 26], [255, 255, 255, 158]],
    )
}

pub fn line() -> [u8; 4] {
    match contrast() {
        true => pick([108, 112, 120, 255], [122, 126, 134, 255]),
        false => styled(
            [[38, 38, 38, 255], [217, 217, 217, 255]],
            [[200, 203, 210, 58], [40, 44, 52, 48]],
        ),
    }
}

/// The hairline that ends a window or a sheet of glass.
pub fn edge() -> [u8; 4] {
    match contrast() {
        true => line(),
        false => styled(
            [[60, 60, 60, 255], [176, 176, 176, 255]],
            [[200, 203, 210, 38], [40, 44, 52, 33]],
        ),
    }
}

/// Behind selected text.
pub fn marked() -> [u8; 4] {
    pick([92, 96, 106, 200], [170, 175, 186, 150])
}

/// Fields and the tracks a choice slides in.
pub fn well() -> [u8; 4] {
    styled(
        [[0, 0, 0, 255], [255, 255, 255, 255]],
        [[4, 4, 5, 107], [40, 44, 52, 15]],
    )
}

/// Buttons, and the chosen one of a row of choices.
pub fn key() -> [u8; 4] {
    styled(
        [[38, 38, 38, 255], [232, 232, 232, 255]],
        [[200, 203, 210, 43], [255, 255, 255, 255]],
    )
}

/// What is written on the chosen one of a row of choices.
pub fn on_chosen() -> [u8; 4] {
    if settings::beacon() {
        ink_on(text())
    } else {
        text()
    }
}

/// The empty part of a slider and a switch that is off.
pub fn groove() -> [u8; 4] {
    match contrast() {
        true => faded(dim(), 150),
        false => pick([200, 203, 210, 61], [40, 44, 52, 51]),
    }
}

pub fn knob() -> [u8; 4] {
    pick([244, 248, 249, 255], [255, 255, 255, 255])
}

/// The disc behind a user's initial.
pub const FACE: [u8; 4] = [86, 90, 100, 255];

pub fn shade(alpha: u8) -> [u8; 4] {
    pick([0, 0, 0, alpha], [30, 32, 36, alpha / 2])
}

/// Scale of the monitors in percent: shell art is painted in physical pixels so
/// that it stays sharp above 100%.
static DENSITY: AtomicU32 = AtomicU32::new(100);

pub fn density() -> f64 {
    DENSITY.load(Ordering::Relaxed) as f64 / 100.0
}

pub fn set_density(scale: f64) {
    DENSITY.store((scale * 100.0).round() as u32, Ordering::Relaxed);
}

/// A painted buffer and the logical size it covers on screen.
#[derive(Clone, Default)]
pub struct Sprite {
    pub buffer: MemoryRenderBuffer,
    pub size: Size<i32, Logical>,
    pub pixels: (i32, i32),
}

impl Sprite {
    /// The whole buffer. Without it smithay takes `size` as the area to read
    /// and crops denser buffers.
    pub fn source(&self) -> Rectangle<f64, Logical> {
        Rectangle::from_size((self.pixels.0 as f64, self.pixels.1 as f64).into())
    }

    pub fn sized(mut self, size: (i32, i32)) -> Self {
        self.size = size.into();
        self
    }
}

pub struct Art {
    pub slides: crate::shell::slides::Slides,
    pub font: Option<Font>,
    pub icons: Icons,
    cache: Recent<Sprite>,
}

impl Art {
    pub fn new() -> Self {
        Self {
            slides: Default::default(),
            font: font::load(),
            icons: Icons::new(),
            cache: Recent::new(CACHED),
        }
    }

    /// The shadow of something of this size, to be cut by `shadow::pieces`.
    pub fn shadow(&mut self, depth: Depth, size: Size<i32, Logical>) -> Sprite {
        let size = shadow::shape(size);
        let key = format!("shadow-{depth:?}-{size:?}");
        match self.cache.get(&key) {
            Some(picture) => picture,
            None => self.cache.put(key, shadow::picture(depth, size)),
        }
    }

    /// Drops a picture known to be stale, rather than waiting for it to age.
    pub fn forget(&mut self, key: &str) {
        self.cache.entries.remove(key);
    }

    pub fn reset(&mut self) {
        self.icons.follow();
        self.cache.clear();
    }

    pub fn rescanned(&mut self) -> bool {
        let fonts = self.font.as_ref().is_some_and(Font::loaded);
        let done = self.icons.rescanned() | fonts;
        if done {
            self.cache.clear();
        }
        done
    }

    pub fn cached(
        &mut self,
        key: String,
        (width, height): (i32, i32),
        paint: impl FnOnce(&mut Canvas, Option<&Font>, &mut Icons),
    ) -> Sprite {
        if let Some(buffer) = self.cache.get(&key) {
            return buffer;
        }
        let mut canvas = Canvas::new(width, height);
        paint(&mut canvas, self.font.as_ref(), &mut self.icons);
        self.cache.put(key, canvas.into_buffer())
    }
}

const CACHED: usize = 256;

struct Recent<T> {
    limit: usize,
    clock: u64,
    entries: HashMap<String, (u64, T)>,
}

impl<T: Clone> Recent<T> {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            clock: 0,
            entries: HashMap::new(),
        }
    }

    fn get(&mut self, key: &str) -> Option<T> {
        self.clock += 1;
        let (used, value) = self.entries.get_mut(key)?;
        *used = self.clock;
        Some(value.clone())
    }

    fn put(&mut self, key: String, value: T) -> T {
        if self.entries.len() >= self.limit {
            let mut ages: Vec<u64> = self.entries.values().map(|(used, _)| *used).collect();
            ages.sort_unstable();
            let oldest = ages[ages.len() / 4];
            self.entries.retain(|_, (used, _)| *used > oldest);
        }
        self.clock += 1;
        self.entries.insert(key, (self.clock, value.clone()));
        value
    }

    fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Pictures that are costly to paint and do not change between repaints.
const REMEMBERED: usize = 48;

thread_local! {
    static PICTURES: RefCell<HashMap<String, Rc<Canvas>>> = RefCell::default();
}

/// The picture painted for `key`, painting it the first time.
pub fn remembered(key: String, paint: impl FnOnce() -> Canvas) -> Rc<Canvas> {
    let key = format!("{key}-{}-{}", density(), settings::beacon());
    if let Some(picture) = PICTURES.with_borrow(|pictures| pictures.get(&key).cloned()) {
        return picture;
    }
    let picture = Rc::new(paint());
    PICTURES.with_borrow_mut(|pictures| {
        if pictures.len() >= REMEMBERED {
            pictures.clear();
        }
        pictures.insert(key, picture.clone());
    });
    picture
}

/// Drawn in logical coordinates; the pixels behind are `scale` times denser.
#[derive(Clone)]
pub struct Canvas {
    pub clip: (i32, i32),
    pixels: Vec<u8>,
    width: i32,
    height: i32,
    size: (i32, i32),
    scale: f32,
}

impl Canvas {
    pub fn new(width: i32, height: i32) -> Self {
        Self::at(width, height, density() as f32)
    }

    /// One pixel per unit, for pictures whose size is already in pixels.
    pub fn plain(width: i32, height: i32) -> Self {
        Self::at(width, height, 1.0)
    }

    fn at(width: i32, height: i32, scale: f32) -> Self {
        let size = (width.max(1), height.max(1));
        let physical = |value: i32| (value as f32 * scale).round() as i32;
        let (width, height) = (physical(size.0).max(1), physical(size.1).max(1));
        Self {
            clip: (0, size.1),
            pixels: vec![0; (width * height * 4) as usize],
            width,
            height,
            size,
            scale,
        }
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    fn physical(&self, value: i32) -> i32 {
        (value as f32 * self.scale).round() as i32
    }

    fn rows(&self) -> (i32, i32) {
        (
            self.physical(self.clip.0).max(0),
            self.physical(self.clip.1).min(self.height),
        )
    }

    /// Whether any of this band of the canvas is inside the clip.
    pub fn shows(&self, y: i32, height: i32) -> bool {
        let (top, bottom) = self.rows();
        self.physical(y + height) > top && self.physical(y) < bottom
    }

    /// The rows of something `height` pixels tall at `y` that the clip lets through.
    fn within(&self, y: i32, height: i32) -> std::ops::Range<i32> {
        let (top, bottom) = self.rows();
        (top - y).max(0)..(bottom - y).min(height)
    }

    pub fn pixel_size(&self) -> (i32, i32) {
        (self.width, self.height)
    }

    pub fn into_pixels(self) -> Vec<u8> {
        self.pixels
    }

    pub fn into_buffer(self) -> Sprite {
        let buffer = MemoryRenderBuffer::from_slice(
            &self.pixels,
            Fourcc::Abgr8888,
            (self.width, self.height),
            1,
            Transform::Normal,
            None,
        );
        Sprite {
            buffer,
            size: self.size.into(),
            pixels: (self.width, self.height),
        }
    }

    fn over(&mut self, x: i32, y: i32, source: [f32; 4]) {
        if x < 0 || x >= self.width || y >= self.height || y < 0 {
            return;
        }
        let (top, bottom) = self.rows();
        if y < top || y >= bottom {
            return;
        }
        let start = ((y * self.width + x) * 4) as usize;
        let keep = 1.0 - source[3] / 255.0;
        for (target, value) in self.pixels[start..start + 4].iter_mut().zip(source) {
            // Rounds, and stops at 255: `round` is a call for each value.
            *target = (value + *target as f32 * keep + 0.5) as u8;
        }
    }

    /// A light that is strongest at one edge and fades away from it and towards
    /// both ends. `place` turns a position, from 0 to 1 across and down, into
    /// how far it is along that edge and away from it.
    pub fn shine(&mut self, color: [u8; 4], place: impl Fn(f32, f32) -> (f32, f32)) {
        for y in 0..self.height {
            for x in 0..self.width {
                let (along, away) = place(
                    (x as f32 + 0.5) / self.width as f32,
                    (y as f32 + 0.5) / self.height as f32,
                );
                let ends = (along.min(1.0 - along) * 4.0).clamp(0.0, 1.0);
                let ends = ends * ends * (3.0 - 2.0 * ends);
                self.blend(x, y, color, (1.0 - away).powi(3) * ends * 0.85);
            }
        }
    }

    pub fn blend(&mut self, x: i32, y: i32, [r, g, b, a]: [u8; 4], coverage: f32) {
        if coverage <= 0.0 {
            return;
        }
        let (top, bottom) = self.rows();
        if a == 255 && coverage >= 1.0 && x >= 0 && x < self.width && y >= top && y < bottom {
            let start = ((y * self.width + x) * 4) as usize;
            self.pixels[start..start + 4].copy_from_slice(&[r, g, b, a]);
            return;
        }
        let alpha = a as f32 / 255.0 * coverage.min(1.0);
        self.over(
            x,
            y,
            [
                r as f32 * alpha,
                g as f32 * alpha,
                b as f32 * alpha,
                255.0 * alpha,
            ],
        );
    }

    pub fn rounded(
        &mut self,
        (x, y, width, height): (i32, i32, i32, i32),
        radius: i32,
        color: [u8; 4],
    ) {
        let (left, up) = (self.physical(x), self.physical(y));
        let width = self.physical(x + width) - left;
        let height = self.physical(y + height) - up;
        self.filled(
            (left, up, width, height),
            self.physical(corner(radius)),
            color,
        );
    }

    /// `rounded` in pixels.
    fn filled(&mut self, (x, y, width, height): (i32, i32, i32, i32), radius: i32, color: [u8; 4]) {
        let radius_f = radius as f32;
        let (top, bottom) = self.rows();
        for row in (top - y).max(0)..(bottom - y).min(height) {
            let dy = (radius_f - row as f32 - 0.5)
                .max(row as f32 + 0.5 - (height - radius) as f32)
                .max(0.0);
            let (start, end) = if dy == 0.0 {
                (0, width)
            } else {
                (radius.clamp(0, width), (width - radius).clamp(0, width))
            };
            self.span(x + start, x + end.max(start), y + row, color);
            if dy == 0.0 {
                continue;
            }
            for column in (0..start).chain(end.max(start)..width) {
                let dx = (radius_f - column as f32 - 0.5)
                    .max(column as f32 + 0.5 - (width - radius) as f32)
                    .max(0.0);
                let coverage = if dx == 0.0 {
                    1.0
                } else {
                    radius_f - dx.hypot(dy) + 0.5
                };
                self.blend(x + column, y + row, color, coverage);
            }
        }
    }

    fn span(&mut self, from: i32, to: i32, y: i32, [r, g, b, a]: [u8; 4]) {
        let (from, to) = (from.max(0), to.min(self.width));
        if from >= to || a == 0 {
            return;
        }
        let row = (y * self.width) as usize;
        let pixels = &mut self.pixels[(row + from as usize) * 4..(row + to as usize) * 4];
        if a == 255 {
            pixels.as_chunks_mut::<4>().0.fill([r, g, b, a]);
            return;
        }
        let alpha = a as f32 / 255.0;
        let source = [
            r as f32 * alpha,
            g as f32 * alpha,
            b as f32 * alpha,
            a as f32,
        ];
        let keep = 1.0 - alpha;
        let mut last = None;
        let mut mixed = [0; 4];
        for pixel in pixels.as_chunks_mut::<4>().0 {
            let under = [pixel[0], pixel[1], pixel[2], pixel[3]];
            if last != Some(under) {
                last = Some(under);
                mixed = std::array::from_fn(|i| {
                    (source[i] + under[i] as f32 * keep).round().min(255.0) as u8
                });
            }
            pixel.copy_from_slice(&mixed);
        }
    }

    /// Pixels in a hairline: whole, so that lines look alike at any scale.
    fn hairline(&self) -> i32 {
        (self.scale.round() as i32).max(1)
    }

    pub fn divider(&mut self, x: i32, y: i32, width: i32) {
        let (left, top) = (self.physical(x), self.physical(y));
        let width = self.physical(x + width) - left;
        self.filled((left, top, width, self.hairline()), 0, line());
    }

    pub fn upright(&mut self, x: i32, y: i32, height: i32) {
        let (left, top) = (self.physical(x), self.physical(y));
        let height = self.physical(y + height) - top;
        self.filled((left, top, self.hairline(), height), 0, line());
    }

    /// Paints around a rounded box by the distance to its edge in pixels,
    /// which is negative inside. `depth` says how far inside the coverage
    /// reaches, so that an outline does not visit the whole box.
    fn around(
        &mut self,
        (x, y, width, height): (i32, i32, i32, i32),
        radius: i32,
        reach: i32,
        depth: Option<i32>,
        color: [u8; 4],
        coverage: impl Fn(f32) -> f32,
    ) {
        let (left, top) = (self.physical(x), self.physical(y));
        let (width, height) = (
            self.physical(x + width) - left,
            self.physical(y + height) - top,
        );
        let radius = self.physical(corner(radius)).min(width / 2).min(height / 2) as f32;
        let (half_w, half_h) = (width as f32 / 2.0, height as f32 / 2.0);
        let (first, last) = self.rows();
        let inner = depth.map(|depth| radius as i32 + depth + 1);
        for row in (-reach).max(first - top)..(height + reach).min(last - top) {
            let gap = inner
                .filter(|&inner| row >= inner && row < height - inner)
                .map_or(0..0, |inner| inner..width - inner);
            let mut column = -reach;
            while column < width + reach {
                if gap.contains(&column) {
                    column = gap.end;
                    continue;
                }
                let dx = (column as f32 + 0.5 - half_w).abs() - half_w + radius;
                let dy = (row as f32 + 0.5 - half_h).abs() - half_h + radius;
                // Only the corners are round.
                let distance = if dx > 0.0 && dy > 0.0 {
                    dx.hypot(dy)
                } else {
                    dx.max(dy)
                } - radius;
                self.blend(left + column, top + row, color, coverage(distance));
                column += 1;
            }
        }
    }

    /// A line along the inside of the box, `width` hairlines thick.
    pub fn ring(&mut self, area: (i32, i32, i32, i32), radius: i32, width: i32, color: [u8; 4]) {
        let thick = (self.hairline() * width) as f32;
        self.around(area, radius, 0, Some(thick as i32 + 1), color, |distance| {
            (0.5 - distance).clamp(0.0, 1.0) - (0.5 - distance - thick).clamp(0.0, 1.0)
        });
    }

    /// Light or shadow that leaves the box and is gone after `reach`.
    pub fn glow(&mut self, area: (i32, i32, i32, i32), radius: i32, reach: i32, color: [u8; 4]) {
        let reach = self.physical(reach).max(1);
        self.around(area, radius, reach, None, color, |distance| {
            (1.0 - distance.max(0.0) / reach as f32).max(0.0).powi(2)
        });
    }

    /// Paints a mask of another size over the whole canvas.
    pub fn cover(&mut self, mask: &[f32], (width, height): (i32, i32), color: [u8; 4]) {
        let (across, down) = (
            width as f32 / self.width as f32,
            height as f32 / self.height as f32,
        );
        let at = |x: i32, y: i32| {
            let (x, y) = (x.clamp(0, width - 1), y.clamp(0, height - 1));
            mask[(y * width + x) as usize]
        };
        for row in 0..self.height {
            let y = (row as f32 + 0.5) * down - 0.5;
            let (top, fall) = (y.floor() as i32, y - y.floor());
            for column in 0..self.width {
                let x = (column as f32 + 0.5) * across - 0.5;
                let (left, slide) = (x.floor() as i32, x - x.floor());
                let mix = |y: i32| at(left, y) * (1.0 - slide) + at(left + 1, y) * slide;
                let coverage = mix(top) * (1.0 - fall) + mix(top + 1) * fall;
                self.blend(column, row, color, coverage);
            }
        }
    }

    /// A box blur of `radius` pixels, twice, which looks close to a soft lens.
    pub fn soften(&mut self, radius: i32) {
        let (width, height) = (self.width, self.height);
        for (across, down) in [(1, 0), (0, 1), (1, 0), (0, 1)] {
            let source = self.pixels.clone();
            for y in 0..height {
                for x in 0..width {
                    let mut sum = [0u32; 4];
                    for step in -radius..=radius {
                        let column = (x + step * across).clamp(0, width - 1);
                        let row = (y + step * down).clamp(0, height - 1);
                        let at = ((row * width + column) * 4) as usize;
                        for (total, value) in sum.iter_mut().zip(&source[at..at + 4]) {
                            *total += *value as u32;
                        }
                    }
                    let at = ((y * width + x) * 4) as usize;
                    let count = (radius * 2 + 1) as u32;
                    for (value, total) in self.pixels[at..at + 4].iter_mut().zip(sum) {
                        *value = (total / count) as u8;
                    }
                }
            }
        }
    }

    /// Makes a rounded box transparent again.
    /// Keeps the light of each pixel and drops its color.
    pub fn grey(&mut self) {
        for pixel in self.pixels.as_chunks_mut::<4>().0 {
            let [r, g, b, _] = *pixel;
            let light = (54 * u32::from(r) + 183 * u32::from(g) + 19 * u32::from(b)) >> 8;
            pixel[..3].fill(light as u8);
        }
    }

    pub fn erase(&mut self, area: (i32, i32, i32, i32), radius: i32) {
        let mut hole = self.clone();
        hole.pixels.fill(0);
        hole.rounded(area, radius, [255; 4]);
        for (pixel, hole) in self
            .pixels
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(hole.pixels.as_chunks::<4>().0)
        {
            let keep = 255 - hole[3] as u16;
            for value in pixel {
                *value = (*value as u16 * keep / 255) as u8;
            }
        }
    }

    /// A hairline just outside the box.
    pub fn outline(&mut self, area: (i32, i32, i32, i32), radius: i32, color: [u8; 4]) {
        let thick = self.hairline();
        self.around(area, radius, thick, Some(1), color, |distance| {
            (0.5 + thick as f32 - distance).clamp(0.0, 1.0) - (0.5 - distance).clamp(0.0, 1.0)
        });
    }

    pub fn card(&mut self, area: (i32, i32, i32, i32), radius: i32) {
        self.rounded(area, radius, raised());
        self.ring(area, radius, 1, edge());
    }

    /// A button at rest or under the pointer. White ones need an outline to be
    /// told from what is behind.
    pub fn button(&mut self, area: (i32, i32, i32, i32), radius: i32, hovered: bool) {
        self.rounded(area, radius, key());
        if hovered {
            self.rounded(area, radius, soft());
        }
        if settings::beacon() || settings::light() || contrast() {
            self.ring(area, radius, 1, edge());
        }
    }

    /// The button that does what the panel is for.
    pub fn primary(&mut self, area: (i32, i32, i32, i32), radius: i32, hovered: bool) {
        self.rounded(area, radius, fill());
        if hovered {
            self.rounded(area, radius, faded(WHITE, 48));
        }
    }

    /// Where a row of choices sits, and the raised one among them.
    pub fn track(&mut self, area: (i32, i32, i32, i32)) {
        self.rounded(area, 10, well());
        self.ring(area, 10, 1, line());
    }

    pub fn chosen(&mut self, area: (i32, i32, i32, i32)) {
        let (x, y, width, height) = area;
        if settings::beacon() {
            self.rounded(area, 0, text());
            return;
        }
        if settings::light() {
            self.glow((x, y + 1, width, height), 7, 3, shade(90));
        }
        self.rounded(area, 7, key());
    }

    /// A mark of the accent with its glow.
    pub fn lit(&mut self, area: (i32, i32, i32, i32), radius: i32) {
        if !settings::beacon() {
            self.glow(area, radius, 7, halo());
        }
        self.rounded(area, radius, accent());
    }

    pub fn slider(&mut self, (x, y, width): (i32, i32, i32), fraction: f32, hot: bool, lit: bool) {
        let filled = (width as f32 * fraction.clamp(0.0, 1.0)).round() as i32;
        self.rounded((x, y - 2, width, 4), 2, groove());
        if filled >= 4 {
            let color = if lit { fill() } else { dim() };
            self.rounded((x, y - 2, filled, 4), 2, color);
        }
        let center = x + filled;
        if hot {
            self.rounded((center - 13, y - 13, 26, 26), 13, soft());
        }
        self.knob((center - 8, y - 8, 16, 16));
    }

    pub fn progress(&mut self, (x, y, width): (i32, i32, i32), fraction: f32) {
        let filled = (width as f32 * fraction.clamp(0.0, 1.0)).round() as i32;
        self.rounded((x, y - 3, width, 6), 3, groove());
        if filled >= 6 {
            self.rounded((x, y - 3, filled, 6), 3, fill());
        }
    }

    /// A switch of 42 by 24, `on` from 0 to 1 while it moves.
    pub fn toggle(&mut self, (x, y): (i32, i32), on: f32, hovered: bool) {
        let area = (x, y, 42, 24);
        self.rounded(area, 12, groove());
        self.rounded(area, 12, faded(fill(), (255.0 * on) as u8));
        if hovered {
            self.rounded(area, 12, soft());
        }
        let knob_area = (x + 3 + (18.0 * on).round() as i32, y + 3, 18, 18);
        if settings::beacon() {
            let color = if on > 0.5 { on_accent() } else { dim() };
            self.rounded(knob_area, 0, color);
        } else {
            self.knob(knob_area);
        }
    }

    pub fn knob(&mut self, area: (i32, i32, i32, i32)) {
        let (x, y, width, height) = area;
        self.glow((x, y + 1, width, height), height / 2, 3, shade(120));
        self.rounded(area, height / 2, knob());
    }

    /// The row or tile where the user is.
    pub fn selected(&mut self, area: (i32, i32, i32, i32), radius: i32) {
        let (x, y, _, height) = area;
        self.rounded(area, radius, soft());
        self.lit((x, y + height / 4, 3, height - height / 4 * 2), 1);
    }

    /// Paints a symbol, or returns false when the icon theme does not have it.
    pub fn symbol(
        &mut self,
        icons: &mut Icons,
        symbol: &Symbol,
        at: (i32, i32),
        size: i32,
        color: [u8; 4],
    ) -> bool {
        match symbol {
            Symbol::Own(name) => self.glyph(name, at, size, color),
            Symbol::Theme(name) => match icons.get(name, size as u32) {
                Some(pixmap) => self.pixmap(pixmap, at),
                None => return false,
            },
        }
        true
    }

    /// One of Lume's own icons in one color; see `glyphs`.
    pub fn glyph(&mut self, name: &str, (x, y): (i32, i32), size: i32, color: [u8; 4]) {
        let (x, y) = (self.physical(x), self.physical(y));
        let side = self.physical(size);
        glyphs::mask(name, side, |mask| {
            for (index, coverage) in mask.iter().enumerate() {
                let (column, row) = (index as i32 % side, index as i32 / side);
                self.blend(x + column, y + row, color, *coverage as f32 / 255.0);
            }
        });
    }

    pub fn line(&mut self, from: (f32, f32), to: (f32, f32), color: [u8; 4]) {
        let scale = self.scale;
        let (from, to) = (
            (from.0 * scale, from.1 * scale),
            (to.0 * scale, to.1 * scale),
        );
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let length = (dx * dx + dy * dy).max(0.001);
        for y in (from.1.min(to.1) as i32 - 2)..=(from.1.max(to.1) as i32 + 2) {
            for x in (from.0.min(to.0) as i32 - 2)..=(from.0.max(to.0) as i32 + 2) {
                let (px, py) = (x as f32 + 0.5 - from.0, y as f32 + 0.5 - from.1);
                let along = ((px * dx + py * dy) / length).clamp(0.0, 1.0);
                let distance = (px - dx * along).hypot(py - dy * along);
                self.blend(x, y, color, (scale + 0.3 - distance).clamp(0.0, 1.0));
            }
        }
    }

    pub fn image(
        &mut self,
        data: &[u8],
        (width, height): (u32, u32),
        (x, y, to_width, to_height): (i32, i32, i32, i32),
    ) {
        let (left, top) = (self.physical(x), self.physical(y));
        let (to_width, to_height) = (
            self.physical(x + to_width) - left,
            self.physical(y + to_height) - top,
        );
        for row in self.within(top, to_height) {
            for column in 0..to_width {
                let source_x = column as u32 * width / to_width as u32;
                let source_y = row as u32 * height / to_height as u32;
                let at = ((source_y * width + source_x) * 4) as usize;
                let Some(&[r, g, b, a]) = data.get(at..at + 4) else {
                    continue;
                };
                if a == 0 {
                    continue;
                }
                let straight = |c: u8| (c as u16 * 255 / a as u16).min(255) as u8;
                let color = [straight(r), straight(g), straight(b), a];
                self.blend(left + column, top + row, color, 1.0);
            }
        }
    }

    pub fn pixmap(&mut self, pixmap: &Pixmap, (x, y): (i32, i32)) {
        let (x, y) = (self.physical(x), self.physical(y));
        for (index, pixel) in pixmap.pixels().iter().enumerate() {
            let column = (index as u32 % pixmap.width()) as i32;
            let row = (index as u32 / pixmap.width()) as i32;
            let source = [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()];
            self.over(x + column, y + row, source.map(f32::from));
        }
    }

    pub fn blit(&mut self, source: &Canvas, (x, y): (i32, i32), radius: i32) {
        let (x, y, radius) = (
            self.physical(x),
            self.physical(y),
            self.physical(corner(radius)),
        );
        let radius_f = radius as f32;
        for row in self.within(y, source.height) {
            for column in 0..source.width {
                let dx = (radius_f - column as f32 - 0.5)
                    .max(column as f32 + 0.5 - (source.width - radius) as f32)
                    .max(0.0);
                let dy = (radius_f - row as f32 - 0.5)
                    .max(row as f32 + 0.5 - (source.height - radius) as f32)
                    .max(0.0);
                // Only the corners are rounded; the rest needs no distance.
                let coverage = if dx == 0.0 || dy == 0.0 {
                    1.0
                } else {
                    (radius_f - dx.hypot(dy) + 0.5).clamp(0.0, 1.0)
                };
                let start = ((row * source.width + column) * 4) as usize;
                let pixel: [u8; 4] = std::array::from_fn(|i| source.pixels[start + i]);
                self.blend(x + column, y + row, pixel, coverage);
            }
        }
    }

    pub fn text(&mut self, font: &Font, text: &str, at: (i32, i32), right: i32, color: [u8; 4]) {
        self.sized(font, BODY, text, at, right, color);
    }

    /// Text that is not the interface's own (titles, names, what was typed),
    /// drawn as it is.
    pub fn raw(&mut self, font: &Font, text: &str, at: (i32, i32), right: i32, color: [u8; 4]) {
        self.draw(font, BODY, text, at, right, color);
    }

    /// `raw` starting anywhere, showing only what falls between `from` and `to`.
    pub fn scrolled(
        &mut self,
        font: &Font,
        text: &str,
        (x, baseline): (i32, i32),
        (from, to): (i32, i32),
        color: [u8; 4],
    ) {
        let at = (self.physical(x), self.physical(baseline));
        let columns = self.physical(from)..self.physical(to);
        let size = BODY * self.scale;
        // Wide enough for the whole line, so that it is never ellipsized.
        let width = font.width(text, size).ceil() as i32 + 1;
        font.draw(
            text,
            size,
            at,
            width,
            color,
            |column, row, color, coverage| {
                if columns.contains(&column) {
                    self.blend(column, row, color, coverage);
                }
            },
        );
    }

    /// `raw` at another size.
    pub fn written(
        &mut self,
        font: &Font,
        size: f32,
        text: &str,
        at: (i32, i32),
        right: i32,
        color: [u8; 4],
    ) {
        self.draw(font, size, text, at, right, color);
    }

    pub fn sized(
        &mut self,
        font: &Font,
        size: f32,
        text: &str,
        at: (i32, i32),
        right: i32,
        color: [u8; 4],
    ) {
        self.draw(font, size, i18n::tr(text), at, right, color);
    }

    fn draw(
        &mut self,
        font: &Font,
        size: f32,
        text: &str,
        (x, baseline): (i32, i32),
        right: i32,
        color: [u8; 4],
    ) {
        let scale = self.scale;
        let at = (self.physical(x), self.physical(baseline));
        let width = self.physical(right) - at.0;
        // Lines scrolled out of sight are not even shaped.
        let reach = self.physical((size * 2.0) as i32);
        if at.1 + reach < self.physical(self.clip.0) || at.1 - reach > self.physical(self.clip.1) {
            return;
        }
        font.draw(
            text,
            size * scale,
            at,
            width,
            color,
            |column, row, color, coverage| {
                self.blend(column, row, color, coverage);
            },
        );
    }
}

pub fn text_width(font: Option<&Font>, text: &str) -> i32 {
    raw_width(font, i18n::tr(text))
}

pub fn raw_width(font: Option<&Font>, text: &str) -> i32 {
    width_at(font, BODY, text)
}

/// `raw_width` at another size.
pub fn width_at(font: Option<&Font>, size: f32, text: &str) -> i32 {
    font.map_or(0.0, |font| font.width(text, size)).ceil() as i32
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    #[test]
    fn a_full_cache_drops_what_was_used_longest_ago() {
        let mut cache = Recent::new(8);
        for n in 0..8 {
            cache.put(n.to_string(), n);
        }
        assert_eq!(cache.get("0"), Some(0));
        cache.put("new".into(), 8);
        assert_eq!(cache.get("0"), Some(0));
        assert_eq!(cache.get("new"), Some(8));
        assert_eq!(cache.get("1"), None);
    }
}
