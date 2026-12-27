//! The shadow under everything that floats: one small picture, cut in pieces
//! and stretched, so its cost does not grow with what casts it. What casts it is
//! cut out, so a translucent window is not darkened from below.

use smithay::utils::{Logical, Rectangle, Size};

use crate::shell::theme::{self, Canvas, Sprite};

/// How far the shadow reaches outside the box.
const REACH: i32 = 40;
/// The light comes from above.
const DROP: i32 = 10;
/// Side of a corner piece, past which a straight edge no longer changes, and of
/// the strip the edges repeat.
const CORNER: i32 = 84;
const STRIP: i32 = 4;
/// A side shorter than this has no part to repeat and is painted whole.
const LONG: i32 = (CORNER - REACH) * 2 + STRIP;
/// Corners of windows, and the roundest of the sheets.
const WINDOW: i32 = 12;
const SHEET: i32 = 18;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Depth {
    /// Panels, menus and notices.
    Sheet,
    /// The window in use.
    Front,
    Back,
}

/// How far a layer of the shadow falls and spreads, and how dark it is.
struct Layer(i32, f32, u8);

impl Depth {
    fn layers(self) -> [Layer; 2] {
        match self {
            Self::Sheet => [Layer(2, 3.0, 77), Layer(DROP, 14.0, 107)],
            Self::Front => [Layer(2, 3.0, 87), Layer(DROP, 14.0, 122)],
            Self::Back => [Layer(1, 2.0, 77), Layer(6, 9.0, 82)],
        }
    }
}

/// The size of the box a picture is painted for: long sides are all alike.
pub fn shape(size: Size<i32, Logical>) -> (i32, i32) {
    (size.w.clamp(1, LONG), size.h.clamp(1, LONG))
}

pub fn picture(depth: Depth, (width, height): (i32, i32)) -> Sprite {
    let (outer_w, outer_h) = (width + REACH * 2, height + REACH * 2);
    let mut canvas = Canvas::new(outer_w, outer_h);
    let radius = if depth == Depth::Sheet { SHEET } else { WINDOW };
    let area = (REACH, REACH - DROP, width, height);
    for Layer(drop, spread, alpha) in depth.layers() {
        let mut mask = Canvas::plain(outer_w, outer_h);
        mask.rounded((area.0, area.1 + drop, width, height), radius, [255; 4]);
        let mask: Vec<f32> = mask
            .into_pixels()
            .iter()
            .skip(3)
            .step_by(4)
            .map(|alpha| *alpha as f32 / 255.0)
            .collect();
        let soft = soften(
            &soften(&mask, outer_w as usize, spread),
            outer_h as usize,
            spread,
        );
        canvas.cover(&soft, (outer_w, outer_h), theme::shade(alpha));
    }
    // A sheet hides what is just inside its border, whatever its radius.
    let inset = i32::from(depth == Depth::Sheet);
    canvas.erase(
        (
            area.0 + inset,
            area.1 + inset,
            width - inset * 2,
            height - inset * 2,
        ),
        radius,
    );
    if depth != Depth::Sheet {
        canvas.outline(area, radius, theme::edge());
    }
    canvas.into_buffer()
}

/// Spreads a mask along its rows and turns it on its side, so that a second
/// call spreads it the other way and turns it back.
fn soften(mask: &[f32], width: usize, spread: f32) -> Vec<f32> {
    let height = mask.len() / width;
    let reach = ((spread * 3.0).ceil() as usize).min(width - 1);
    let weight = |step: usize| (-((step * step) as f32) / (2.0 * spread * spread)).exp();
    let total = (1..=reach).map(weight).sum::<f32>() * 2.0 + 1.0;
    let mut turned = vec![0.0; mask.len()];
    let mut soft = vec![0.0; width];
    for (y, row) in mask.chunks_exact(width).enumerate() {
        soft.fill(0.0);
        for step in 0..=reach {
            let share = weight(step) / total;
            for (to, from) in soft[step..].iter_mut().zip(row) {
                *to += from * share;
            }
            if step > 0 {
                for (to, from) in soft.iter_mut().zip(&row[step..]) {
                    *to += from * share;
                }
            }
        }
        for (x, value) in soft.iter().enumerate() {
            turned[x * height + y] = *value;
        }
    }
    turned
}

/// The parts of one side: where each starts in the picture and on screen, and
/// both lengths.
fn split(start: i32, length: i32) -> Vec<(i32, i32, i32, i32)> {
    let whole = length + REACH * 2;
    if length <= LONG {
        return vec![(0, whole, start, whole)];
    }
    let far = CORNER + STRIP;
    vec![
        (0, CORNER, start, CORNER),
        (CORNER, STRIP, start + CORNER, whole - CORNER * 2),
        (far, CORNER, start + whole - CORNER, CORNER),
    ]
}

/// Where each piece of the picture comes from and where it goes, around
/// `area`. The middle of a large box is left out: nothing is painted there.
pub fn pieces(
    area: Rectangle<i32, Logical>,
) -> Vec<(Rectangle<i32, Logical>, Rectangle<i32, Logical>)> {
    let columns = split(area.loc.x - REACH, area.size.w);
    let rows = split(area.loc.y - REACH + DROP, area.size.h);
    let hollow = columns.len() == 3 && rows.len() == 3;
    let mut pieces = Vec::with_capacity(9);
    for (row, &(from_y, from_h, y, h)) in rows.iter().enumerate() {
        for (column, &(from_x, from_w, x, w)) in columns.iter().enumerate() {
            if hollow && row == 1 && column == 1 {
                continue;
            }
            pieces.push((
                Rectangle::new((from_x, from_y).into(), (from_w, from_h).into()),
                Rectangle::new((x, y).into(), (w, h).into()),
            ));
        }
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(width: i32, height: i32) -> Rectangle<i32, Logical> {
        Rectangle::new((100, 100).into(), (width, height).into())
    }

    #[test]
    fn pieces_frame_the_window() {
        let all = pieces(frame(400, 300));
        assert_eq!(all.len(), 8);
        let left = all.iter().map(|(_, to)| to.loc.x).min();
        let right = all.iter().map(|(_, to)| to.loc.x + to.size.w).max();
        assert_eq!((left, right), (Some(100 - REACH), Some(500 + REACH)));
    }

    #[test]
    fn a_short_side_is_painted_whole() {
        assert_eq!(pieces(frame(20, 20)).len(), 1);
        let dock = pieces(frame(400, 58));
        assert_eq!(dock.len(), 3);
        let (width, height) = shape((400, 58).into());
        for (from, to) in dock {
            assert_eq!((from.size.h, to.size.h), (58 + REACH * 2, 58 + REACH * 2));
            assert!(from.loc.x + from.size.w <= width + REACH * 2);
            assert_eq!(height, 58);
        }
    }

    #[test]
    fn the_shadow_is_gone_at_its_border_and_absent_inside() {
        for depth in [Depth::Sheet, Depth::Front, Depth::Back] {
            let area = frame(LONG, LONG);
            let (width, height) = shape(area.size);
            let side = (width + REACH * 2) as usize;
            let mut mask = Canvas::plain(side as i32, height + REACH * 2);
            mask.rounded((REACH, REACH, width, height), 12, [255; 4]);
            let mask: Vec<f32> = mask
                .into_pixels()
                .iter()
                .skip(3)
                .step_by(4)
                .map(|alpha| *alpha as f32 / 255.0)
                .collect();
            for Layer(_, spread, alpha) in depth.layers() {
                let soft = soften(&soften(&mask, side, spread), side, spread);
                let middle = side / 2;
                assert!(soft[middle] * f32::from(alpha) < 1.0, "{depth:?}");
                assert!(soft[middle * side + middle] > 0.99, "{depth:?}");
            }
        }
    }
}
