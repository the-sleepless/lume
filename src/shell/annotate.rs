//! Marking a screenshot before it is copied or saved: the shapes and how they
//! are painted on its pixels.

use image::{Rgba, RgbaImage};

use crate::shell::{font::Font, theme::Canvas};

pub const COLORS: [[u8; 4]; 4] = [
    [229, 57, 53, 255],
    [253, 216, 53, 255],
    [67, 160, 71, 255],
    [30, 136, 229, 255],
];
/// Line width and text height before the screen's scale.
const WIDTH: f64 = 4.0;
const TEXT: f64 = 22.0;
/// Coarse enough that screen text cannot be read back.
const BLOCK: f64 = 16.0;
const LONGEST: usize = 200;

pub type At = (f64, f64);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Pen,
    Arrow,
    Box,
    Text,
    Blur,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Shape {
    Pen(Vec<At>, usize),
    Arrow(At, At, usize),
    Box(At, At, usize),
    Text(At, String, usize),
    Blur(At, At),
}

/// The picture being marked. Positions are in its pixels.
pub struct Editor {
    original: RgbaImage,
    pub tool: Tool,
    pub color: usize,
    shapes: Vec<Shape>,
    /// Being dragged or typed.
    draft: Option<Shape>,
    /// The original with `shapes`, so a drag only paints the draft again.
    baked: RgbaImage,
    scale: f64,
}

impl Editor {
    pub fn new(original: RgbaImage, scale: f64) -> Self {
        Self {
            baked: original.clone(),
            original,
            tool: Tool::Pen,
            color: 0,
            shapes: Vec::new(),
            draft: None,
            scale,
        }
    }

    pub fn size(&self) -> (u32, u32) {
        self.original.dimensions()
    }

    pub fn typing(&self) -> bool {
        matches!(self.draft, Some(Shape::Text(..)))
    }

    pub fn press(&mut self, at: At, font: Option<&Font>) {
        self.commit(font);
        let color = self.color;
        self.draft = Some(match self.tool {
            Tool::Pen => Shape::Pen(vec![at], color),
            Tool::Arrow => Shape::Arrow(at, at, color),
            Tool::Box => Shape::Box(at, at, color),
            Tool::Text => Shape::Text(at, String::new(), color),
            Tool::Blur => Shape::Blur(at, at),
        });
    }

    pub fn drag(&mut self, to: At) {
        match &mut self.draft {
            Some(Shape::Pen(points, _)) => points.push(to),
            Some(Shape::Arrow(_, end, _) | Shape::Box(_, end, _) | Shape::Blur(_, end)) => {
                *end = to;
            }
            _ => {}
        }
    }

    pub fn release(&mut self, font: Option<&Font>) {
        // Text stays open to be typed.
        if !self.typing() {
            self.commit(font);
        }
    }

    pub fn typed(&mut self, character: char) {
        if let Some(Shape::Text(_, text, _)) = &mut self.draft
            && !character.is_control()
            && text.chars().count() < LONGEST
        {
            text.push(character);
        }
    }

    pub fn erase(&mut self) {
        if let Some(Shape::Text(_, text, _)) = &mut self.draft {
            text.pop();
        }
    }

    pub fn commit(&mut self, font: Option<&Font>) {
        let Some(shape) = self.draft.take() else {
            return;
        };
        if matches!(&shape, Shape::Text(_, text, _) if text.is_empty()) {
            return;
        }
        paint(&mut self.baked, &shape, self.scale, font);
        self.shapes.push(shape);
    }

    pub fn undo(&mut self, font: Option<&Font>) {
        if self.draft.take().is_some() || self.shapes.pop().is_none() {
            return;
        }
        self.baked = self.original.clone();
        for shape in &self.shapes {
            paint(&mut self.baked, shape, self.scale, font);
        }
    }

    /// The picture as it would be saved now.
    pub fn picture(&self, font: Option<&Font>) -> RgbaImage {
        let mut picture = self.baked.clone();
        if let Some(shape) = &self.draft {
            paint(&mut picture, shape, self.scale, font);
        }
        picture
    }
}

/// The pixels of a rectangle that are inside a picture of `size`.
fn inside((width, height): (u32, u32), from: At, to: At) -> (u32, u32, u32, u32) {
    let clamp = |value: f64, limit: u32| value.clamp(0.0, f64::from(limit)) as u32;
    (
        clamp(from.0.min(to.0), width),
        clamp(from.1.min(to.1), height),
        clamp(from.0.max(to.0), width),
        clamp(from.1.max(to.1), height),
    )
}

fn line(picture: &mut RgbaImage, from: At, to: At, width: f64, color: [u8; 4]) {
    let radius = width / 2.0;
    let (left, top, right, bottom) = inside(
        picture.dimensions(),
        (from.0.min(to.0) - width, from.1.min(to.1) - width),
        (from.0.max(to.0) + width, from.1.max(to.1) + width),
    );
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let length = (dx * dx + dy * dy).max(f64::EPSILON);
    for y in top..bottom {
        for x in left..right {
            let (px, py) = (f64::from(x) + 0.5 - from.0, f64::from(y) + 0.5 - from.1);
            let along = ((px * dx + py * dy) / length).clamp(0.0, 1.0);
            let distance = (px - along * dx).hypot(py - along * dy);
            let cover = (radius + 0.5 - distance).clamp(0.0, 1.0);
            if cover > 0.0 {
                let pixel = picture.get_pixel_mut(x, y);
                for (under, over) in pixel.0.iter_mut().zip(color).take(3) {
                    *under = (f64::from(over) * cover + f64::from(*under) * (1.0 - cover)) as u8;
                }
            }
        }
    }
}

fn pixelate(picture: &mut RgbaImage, from: At, to: At, block: u32) {
    let (left, top, right, bottom) = inside(picture.dimensions(), from, to);
    for y in (top..bottom).step_by(block as usize) {
        for x in (left..right).step_by(block as usize) {
            let (w, h) = (block.min(right - x), block.min(bottom - y));
            let mut sum = [0u64; 3];
            for (dx, dy) in (0..h).flat_map(|dy| (0..w).map(move |dx| (dx, dy))) {
                let pixel = picture.get_pixel(x + dx, y + dy);
                for (total, value) in sum.iter_mut().zip(pixel.0) {
                    *total += u64::from(value);
                }
            }
            let count = u64::from(w * h);
            let average = Rgba([
                (sum[0] / count) as u8,
                (sum[1] / count) as u8,
                (sum[2] / count) as u8,
                255,
            ]);
            for (dx, dy) in (0..h).flat_map(|dy| (0..w).map(move |dx| (dx, dy))) {
                picture.put_pixel(x + dx, y + dy, average);
            }
        }
    }
}

fn write(picture: &mut RgbaImage, at: At, text: &str, size: f32, color: [u8; 4], font: &Font) {
    let width = (picture.width() as i32).max(1);
    let height = (size * 1.6) as i32;
    let mut canvas = Canvas::plain(width, height);
    canvas.written(font, size, text, (0, size as i32), width, color);
    let painted = canvas.into_pixels();
    let (left, top) = (at.0 as i64, at.1 as i64 - i64::from(height / 2));
    for (index, source) in painted.as_chunks::<4>().0.iter().enumerate() {
        let x = left + (index as i32 % width) as i64;
        let y = top + (index as i32 / width) as i64;
        if source[3] == 0 || x < 0 || y < 0 || x >= i64::from(picture.width()) {
            continue;
        }
        if y >= i64::from(picture.height()) {
            break;
        }
        let through = 255 - u16::from(source[3]);
        let pixel = picture.get_pixel_mut(x as u32, y as u32);
        // The canvas holds premultiplied colors.
        for (under, over) in pixel.0.iter_mut().zip(source).take(3) {
            *under = (u16::from(*over) + u16::from(*under) * through / 255).min(255) as u8;
        }
    }
}

fn paint(picture: &mut RgbaImage, shape: &Shape, scale: f64, font: Option<&Font>) {
    let width = WIDTH * scale;
    match shape {
        Shape::Pen(points, color) => {
            for pair in points.windows(2) {
                line(picture, pair[0], pair[1], width, COLORS[*color]);
            }
            if let [only] = points[..] {
                line(picture, only, only, width, COLORS[*color]);
            }
        }
        Shape::Arrow(from, to, color) => {
            line(picture, *from, *to, width, COLORS[*color]);
            let back = (from.1 - to.1).atan2(from.0 - to.0);
            for side in [-0.5, 0.5] {
                let head = (
                    to.0 + (back + side).cos() * width * 4.0,
                    to.1 + (back + side).sin() * width * 4.0,
                );
                line(picture, *to, head, width, COLORS[*color]);
            }
        }
        Shape::Box(a, b, color) => {
            let corners = [*a, (b.0, a.1), *b, (a.0, b.1), *a];
            for pair in corners.windows(2) {
                line(picture, pair[0], pair[1], width, COLORS[*color]);
            }
        }
        Shape::Blur(a, b) => pixelate(picture, *a, *b, (BLOCK * scale).max(1.0) as u32),
        Shape::Text(at, text, color) => {
            if let Some(font) = font {
                let size = (TEXT * scale) as f32;
                write(picture, *at, text, size, COLORS[*color], font);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn white() -> RgbaImage {
        RgbaImage::from_pixel(64, 64, Rgba([255; 4]))
    }

    #[test]
    fn a_shape_is_painted_and_undone() {
        let mut editor = Editor::new(white(), 1.0);
        editor.press((10.0, 32.0), None);
        editor.drag((50.0, 32.0));
        editor.release(None);
        assert_eq!(editor.picture(None).get_pixel(30, 32).0, COLORS[0]);
        editor.undo(None);
        assert_eq!(editor.picture(None), white());
    }

    #[test]
    fn blur_averages_and_stays_inside() {
        let mut picture = white();
        picture.put_pixel(0, 0, Rgba([0, 0, 0, 255]));
        pixelate(&mut picture, (-20.0, -20.0), (500.0, 500.0), 64);
        assert_eq!(picture.get_pixel(0, 0), picture.get_pixel(63, 63));
    }

    #[test]
    fn text_is_only_typed_into_a_text() {
        let mut editor = Editor::new(white(), 1.0);
        editor.typed('a');
        assert!(!editor.typing());
        editor.tool = Tool::Text;
        editor.press((5.0, 5.0), None);
        editor.release(None);
        assert!(editor.typing());
        // An empty text leaves nothing to undo.
        editor.commit(None);
        assert!(editor.shapes.is_empty());
    }
}
