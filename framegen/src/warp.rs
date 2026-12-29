use image::RgbaImage;

use crate::interpolate::{Position, same_size};
use crate::motion::{self, BLOCK, Field, Levels, Light, Vector, ramp};
use crate::parallel;

/// Channel difference up to which a pixel counts as the same in both frames.
const STILL: u8 = 1;
/// In a fade, what is darker than this looks the same everywhere.
const SEEN: f32 = 12.0;
/// Difference from what is beside it that makes something drawn.
const DRAWN: f32 = 30.0;
/// Blocks on each side that tell a still background from still text.
const SURROUNDINGS: usize = 4;

/// Still pixels in a block from which it does not count as moving.
const MOSTLY: u32 = 60;
/// Still pixels in a block over a moving scene from which it counts as text; fewer are coincidence.
const TEXT: u32 = 12;
/// Distance, in blocks, at which a block looks for a second motion.
const REACH: i32 = 5;
/// Mean difference up to which a vector counts as right.
const RELIABLE: f32 = 10.0;

// The next ones are differences of a pixel between the two moved frames, added over the 3 channels.
/// Up to this one, something in front of a still pixel is really there.
const AGREE: f32 = 24.0;
/// What a pixel seen in only one of the frames counts as: where the other left the picture, and
/// where the other has something still, which a motion that meets another one rarely crosses.
const OUT: f32 = 40.0;
const ALONE: f32 = 200.0;
/// From this one no motion explains the pixel, and the range until it is certain.
const UNEXPLAINED: (f32, f32) = (110.0, 80.0);
/// Differences much smaller than this one count as the same.
const SOFT: f32 = 12.0;
/// What a motion counts at the far end of its block.
const LITTLE: f32 = 0.02;
/// Share of each of two motions that meet.
const MEETS: f32 = 0.5;
/// Distance up to which the vectors around a pixel are one motion.
const ALIKE: f32 = 3.0;
/// Added to a motion that is not what was found where it comes from, and where it goes to: two dark
/// things look alike without being the same.
const ODD: f32 = 30.0;
/// How near what was found has to be, in pixels and as a part of the motion.
const NEAR: (f32, f32) = (3.0, 0.15);
/// Added to what does not move, and its share.
const STILL_MOTION: (f32, f32) = (6.0, 0.25);
/// Doubt from which nothing covers what is still.
const SURE: f32 = 0.2;

/// Moves the pixels of both frames to where they are at `at` and joins them.
pub fn interpolate(
    previous: &RgbaImage,
    next: &RgbaImage,
    at: Position,
) -> Result<RgbaImage, String> {
    same_size(previous, next)?;
    if previous.is_empty() {
        return Ok(previous.clone());
    }
    let levels = Levels::new(previous, next);
    let light = levels.light;
    let still = Still::new(previous, next, light);
    let field = motion::estimate(&levels, at, &still.covered, &still.changing);
    let frames = Frames {
        previous: Frame::new(previous),
        next: Frame::new(next),
        still,
        varied: Varied::new(&field),
        at: at.value(),
        light,
        cut: levels.cut,
    };
    let width = previous.width() as usize;
    let mut output = RgbaImage::new(previous.width(), previous.height());
    parallel::rows(&mut output, width * 4 * BLOCK, |row, band| {
        for column in 0..field.columns {
            frames.fill(band, column, row, &field);
        }
    });
    Ok(output)
}

struct Frame<'a> {
    width: usize,
    height: usize,
    pixels: &'a [[u8; 4]],
}

type Color = [f32; 3];

impl<'a> Frame<'a> {
    fn new(image: &'a RgbaImage) -> Self {
        Self {
            width: image.width() as usize,
            height: image.height() as usize,
            pixels: image.as_raw().as_chunks::<4>().0,
        }
    }

    /// The colour at a place, and whether it shows something that moves and is inside the frame. Every
    /// pixel that contributes has to, or text would leak into its surroundings.
    fn sample(&self, still: &Still, x: f32, y: f32) -> (Color, bool) {
        let (left, top) = ((x - 0.5).floor(), (y - 0.5).floor());
        let (right, below) = (x - 0.5 - left, y - 0.5 - top);
        let mut color = [0.0; 3];
        let mut moving = 0.0;
        for (dx, dy, weight) in [
            (0, 0, (1.0 - right) * (1.0 - below)),
            (1, 0, right * (1.0 - below)),
            (0, 1, (1.0 - right) * below),
            (1, 1, right * below),
        ] {
            let (x, y) = (left as i32 + dx, top as i32 + dy);
            let inside = (
                x.clamp(0, self.width as i32 - 1),
                y.clamp(0, self.height as i32 - 1),
            );
            let index = inside.1 as usize * self.width + inside.0 as usize;
            for (sum, &channel) in color.iter_mut().zip(&self.pixels[index]) {
                *sum += f32::from(channel) * weight;
            }
            if inside == (x, y) && still.moving[index] {
                moving += weight;
            }
        }
        (color, moving > 0.999)
    }
}

/// Which pixels change between the frames, and what the still ones are.
struct Still {
    moving: Vec<bool>,
    /// How many still pixels each block has.
    counts: Vec<u32>,
    /// Whether most of the surroundings of each block are still.
    background: Vec<bool>,
    /// Whether each block has still text over a moving scene.
    covered: Vec<bool>,
    /// Whether most of each block changes.
    changing: Vec<bool>,
}

/// Whether something is drawn at a place, as letters are.
fn is_drawn(frame: &Frame, (x, y): (usize, usize), light: Light) -> bool {
    let at = |dx: i32, dy: i32| {
        let x = (x as i32 + dx).clamp(0, frame.width as i32 - 1) as usize;
        let y = (y as i32 + dy).clamp(0, frame.height as i32 - 1) as usize;
        frame.pixels[y * frame.width + x]
    };
    let middle = at(0, 0);
    let sides = [(-2, 0), (2, 0), (0, -2), (0, 2)];
    let most = sides
        .into_iter()
        .flat_map(|(dx, dy)| {
            let side = at(dx, dy);
            (0..3).map(move |i| side[i].abs_diff(middle[i]))
        })
        .max();
    f32::from(most.unwrap_or(0)) * light.next > DRAWN
}

/// Whether a pixel is the same in both frames, also when it fades with the rest of the picture. Then
/// it has to be drawn: a clear sky that moves looks the same too.
fn is_still(a: [u8; 4], b: [u8; 4], light: Light, drawn: impl Fn() -> bool) -> bool {
    if (0..3).all(|i| a[i].abs_diff(b[i]) <= STILL) {
        return true;
    }
    if light.steady()
        || b[..3]
            .iter()
            .all(|&channel| f32::from(channel) <= SEEN * light.previous)
    {
        return false;
    }
    (0..3).all(|i| {
        let (a, b) = (
            f32::from(a[i]) / light.next,
            f32::from(b[i]) / light.previous,
        );
        (a - b).abs() < 2.5
    }) && drawn()
}

/// Whether a pixel keeps its brightness while the rest of the picture fades: only the interface does.
fn is_kept(a: [u8; 4], b: [u8; 4], light: Light) -> bool {
    !light.steady()
        && b[..3].iter().any(|&channel| f32::from(channel) > SEEN)
        && (0..3).all(|i| a[i].abs_diff(b[i]) <= STILL)
}

impl Still {
    fn new(previous: &RgbaImage, next: &RgbaImage, light: Light) -> Self {
        let width = previous.width() as usize;
        let columns = width.div_ceil(BLOCK);
        let rows = (previous.height() as usize).div_ceil(BLOCK);
        let (a, b) = (Frame::new(previous), Frame::new(next));
        let mut moving = vec![false; a.pixels.len()];
        parallel::rows(&mut moving, width, |y, line| {
            let range = y * width..(y + 1) * width;
            let pairs = a.pixels[range.clone()].iter().zip(&b.pixels[range]);
            for (x, (moving, (first, second))) in line.iter_mut().zip(pairs).enumerate() {
                *moving = !is_still(*first, *second, light, || is_drawn(&b, (x, y), light));
            }
        });
        let mut counts = vec![0u32; columns * rows];
        parallel::rows(&mut counts, columns, |row, line| {
            for pixels in moving.chunks(width).skip(row * BLOCK).take(BLOCK) {
                for (count, pixels) in line.iter_mut().zip(pixels.chunks(BLOCK)) {
                    *count += pixels.iter().map(|&moving| u32::from(!moving)).sum::<u32>();
                }
            }
        });
        let changing = counts.iter().map(|&count| count < MOSTLY).collect();
        let mut background = vec![false; counts.len()];
        parallel::rows(&mut background, columns, |row, line| {
            let rows = row.saturating_sub(SURROUNDINGS)..(row + SURROUNDINGS + 1).min(rows);
            for (column, still) in line.iter_mut().enumerate() {
                let first = column.saturating_sub(SURROUNDINGS);
                let last = (column + SURROUNDINGS + 1).min(columns);
                let count: u32 = rows
                    .clone()
                    .flat_map(|row| &counts[row * columns..][first..last])
                    .sum();
                let area = rows.len() * (last - first) * BLOCK * BLOCK;
                *still = count as usize * 2 > area;
            }
        });
        let text = |x: usize, y: usize| {
            let index = y * columns + x;
            counts[index] >= TEXT && !background[index]
        };
        // The compared window reaches into the neighbours.
        let covered: Vec<bool> = (0..counts.len())
            .map(|index| {
                let (column, row) = (index % columns, index / columns);
                let mut near = (row.saturating_sub(1)..(row + 2).min(rows)).flat_map(|y| {
                    (column.saturating_sub(1)..(column + 2).min(columns)).map(move |x| (x, y))
                });
                near.any(|(x, y)| text(x, y))
            })
            .collect();
        // Elsewhere, a pixel that did not change is a coincidence.
        let chance = |index: usize| !background[index] && !covered[index];
        parallel::rows(&mut moving, width, |y, line| {
            for (column, pixels) in line.chunks_mut(BLOCK).enumerate() {
                if chance(y / BLOCK * columns + column) {
                    for (offset, moving) in pixels.iter_mut().enumerate() {
                        let index = y * width + column * BLOCK + offset;
                        *moving = !is_kept(a.pixels[index], b.pixels[index], light);
                    }
                }
            }
        });
        for (index, count) in counts.iter_mut().enumerate() {
            if chance(index) {
                *count = 0;
            }
        }
        Self {
            moving,
            counts,
            background,
            covered,
            changing,
        }
    }
}

struct Frames<'a> {
    previous: Frame<'a>,
    next: Frame<'a>,
    still: Still,
    varied: Varied,
    at: f32,
    light: Light,
    /// Whether the frames show different places, from 0 to 1.
    cut: f32,
}

/// Finds quickly the parts of the frame where everything moves alike.
struct Varied {
    columns: usize,
    cells: Vec<[Vector; 2]>,
}

impl Varied {
    /// Side of a cell, in blocks. The cells around a block contain everything within `REACH`.
    const CELL: usize = REACH as usize;

    fn new(field: &Field) -> Self {
        let columns = field.columns.div_ceil(Self::CELL);
        let empty = [
            Vector {
                x: f32::INFINITY,
                y: f32::INFINITY,
            },
            Vector {
                x: f32::NEG_INFINITY,
                y: f32::NEG_INFINITY,
            },
        ];
        let mut cells = vec![empty; columns * field.rows.div_ceil(Self::CELL)];
        for (index, vector) in field.vectors.iter().enumerate() {
            if field.differences[index] <= RELIABLE {
                let (column, row) = (index % field.columns, index / field.columns);
                let cell = &mut cells[row / Self::CELL * columns + column / Self::CELL];
                *cell = join(*cell, [*vector; 2]);
            }
        }
        Self { columns, cells }
    }

    /// Whether the vectors around a block differ enough for two motions to meet there.
    fn near(&self, column: usize, row: usize) -> bool {
        let (x, y) = (column / Self::CELL, row / Self::CELL);
        let rows = self.cells.len() / self.columns;
        let mut range = self.cells[y * self.columns + x];
        for y in y.saturating_sub(1)..(y + 2).min(rows) {
            for x in x.saturating_sub(1)..(x + 2).min(self.columns) {
                range = join(range, self.cells[y * self.columns + x]);
            }
        }
        let [least, most] = range;
        (most.x - least.x).hypot(most.y - least.y) > gradual(1)
    }
}

/// The smallest range that contains both.
fn join(a: [Vector; 2], b: [Vector; 2]) -> [Vector; 2] {
    [
        Vector {
            x: a[0].x.min(b[0].x),
            y: a[0].y.min(b[0].y),
        },
        Vector {
            x: a[1].x.max(b[1].x),
            y: a[1].y.max(b[1].y),
        },
    ]
}

/// Change of motion that perspective alone explains between blocks at a distance.
fn gradual(blocks: i32) -> f32 {
    2.0 + 0.2 * (blocks * BLOCK as i32) as f32
}

/// Two motions that meet near a block, such as an object and what is behind it.
struct Meeting {
    front: Vector,
    back: Vector,
    /// Whether they move apart: what shows up between them is only in the next frame. Otherwise
    /// it is being hidden and is only in the previous one.
    apart: bool,
}

impl Meeting {
    fn find(field: &Field, column: usize, row: usize) -> Option<Self> {
        let at = |x: i32, y: i32| {
            let x = usize::try_from(column as i32 + x)
                .ok()
                .filter(|&x| x < field.columns)?;
            let y = usize::try_from(row as i32 + y)
                .ok()
                .filter(|&y| y < field.rows)?;
            let index = y * field.columns + x;
            (field.differences[index] <= RELIABLE).then(|| field.vectors[index])
        };
        let mut found: Option<(f32, Vector, Vector, bool)> = None;
        for (x, y) in [(1, 0), (0, 1), (1, 1), (1, -1)] {
            let nearest = |sign: i32| {
                (0..=REACH).find_map(|step| {
                    let step = step * sign;
                    at(x * step, y * step).map(|vector| (step, vector))
                })
            };
            let far = |sign: i32| {
                let step = REACH * sign;
                at(x * step, y * step).map(|vector| (step, vector))
            };
            for (from, to) in [
                (nearest(-1), nearest(1)),
                (far(-1), nearest(1)),
                (nearest(-1), far(1)),
            ] {
                let (Some((first, a)), Some((last, b))) = (from, to) else {
                    continue;
                };
                let change = (b.x - a.x, b.y - a.y);
                let size = change.0.hypot(change.1);
                if size > gradual(last - first) && found.as_ref().is_none_or(|found| size > found.0)
                {
                    let apart = change.0 * x as f32 + change.1 * y as f32 > 0.0;
                    found = Some((size, a, b, apart));
                }
            }
        }
        let (_, a, b, apart) = found?;

        // Seen from the edge of an object, the surroundings are mostly what is behind it.
        let distance = |a: Vector, b: Vector| (a.x - b.x).hypot(a.y - b.y);
        let mut votes = 0;
        for y in -REACH..=REACH {
            for x in -REACH..=REACH {
                if let Some(vector) = at(x, y) {
                    votes += if distance(vector, a) < distance(vector, b) {
                        1
                    } else {
                        -1
                    };
                }
            }
        }
        let (front, back) = if votes > 0 { (b, a) } else { (a, b) };
        Some(Self { front, back, apart })
    }
}

/// A pixel of both frames moved by a vector.
struct Moved {
    previous: (Color, bool),
    next: (Color, bool),
    /// Whether it leaves the frame in one of them.
    leaves: bool,
    /// Added to its difference.
    extra: f32,
}

/// What several motions show for a pixel, and the least difference among them.
struct Mixed {
    sum: Color,
    total: f32,
    least: f32,
}

impl Mixed {
    fn add(&mut self, moved: &Moved, share: f32, (weight, light): (f32, Light), meets: bool) {
        let (previous, next) = (moved.previous.0, moved.next.0);
        let (error, shown) = match (moved.previous.1, moved.next.1) {
            (true, true) => {
                let pairs = previous.iter().zip(next);
                let error = pairs
                    .map(|(a, b)| {
                        let (a, b) = (a * light.previous, b * light.next);
                        (a.min(255.0) - b.min(255.0)).abs()
                    })
                    .sum();
                (error, blend(previous, next, weight))
            }
            (false, false) => return,
            (first, _) => {
                let error = if moved.leaves || !meets { OUT } else { ALONE };
                let (before, after) = light.lit(weight);
                let shown = if first {
                    previous.map(|channel| channel * before)
                } else {
                    next.map(|channel| channel * after)
                };
                (error, shown)
            }
        };
        let error = error + moved.extra;
        self.least = self.least.min(error);
        let trust = (share + LITTLE) / ((error + SOFT) * (error + SOFT));
        for (sum, channel) in self.sum.iter_mut().zip(shown) {
            *sum += channel * trust;
        }
        self.total += trust;
    }
}

impl Frames<'_> {
    /// With `field`, compares the motion with what was found in the real frames.
    fn moved(&self, x: f32, y: f32, vector: Vector, field: Option<&Field>) -> Moved {
        let after = 1.0 - self.at;
        let a = (x - vector.x * self.at, y - vector.y * self.at);
        let b = (x + vector.x * after, y + vector.y * after);
        let (width, height) = (self.previous.width as f32, self.previous.height as f32);
        let out = |(x, y): (f32, f32)| x.min(y).min(width - x).min(height - y) < 0.51;
        Moved {
            previous: self.previous.sample(&self.still, a.0, a.1),
            next: self.next.sample(&self.still, b.0, b.1),
            leaves: out(a) || out(b),
            extra: field.map_or(0.0, |field| {
                let usual = NEAR.0 + NEAR.1 * vector.x.hypot(vector.y);
                let odd = |distance: f32| (distance / usual - 1.0).clamp(0.0, 1.0);
                let [from, to] = &field.found;
                ODD * (odd(from.nearest(a, vector)) + odd(to.nearest(b, vector)))
            }),
        }
    }

    /// The colour of a pixel, without what is still over it, and whether something that moves is
    /// surely there.
    fn pixel(
        &self,
        x: usize,
        y: usize,
        field: &Field,
        meeting: Option<&Meeting>,
        (unmoved, nearest): (Color, Color),
    ) -> (Color, bool) {
        let centre = (x as f32 + 0.5, y as f32 + 0.5);
        let near = Near::new(centre, field);
        let vectors = near.blocks.map(|index| field.vectors[index]);
        let apart = |a: Vector, b: Vector| (a.x - b.x).hypot(a.y - b.y);
        let mut mixed = Mixed {
            sum: [0.0; 3],
            total: 0.0,
            least: 765.0,
        };
        let meets = meeting.is_some();
        let alike = apart(vectors[0], vectors[3]).max(apart(vectors[1], vectors[2])) < ALIKE;
        // Where only one motion is possible there is nothing to tell apart.
        let check = (!alike || meets).then_some(field);
        let mut add = |vector: Vector, share: f32, bias: f32| {
            let mut moved = self.moved(centre.0, centre.1, vector, check);
            moved.extra += bias;
            mixed.add(&moved, share, (self.at, self.light), meets);
            moved
        };
        // The motions of the nearest blocks, and the two that meet here. Those that explain the
        // pixel better count more, so that no edge follows the blocks.
        if alike {
            // One motion that changes little by little: mixing several copies would blur it.
            let between = Vector {
                x: near.mean(|index| field.vectors[index].x),
                y: near.mean(|index| field.vectors[index].y),
            };
            add(between, 1.0, 0.0);
        } else {
            for (vector, share) in vectors.into_iter().zip(near.shares) {
                add(vector, share, 0.0);
            }
        }
        if check.is_some() {
            // What the camera follows, and the interface.
            add(Vector::default(), STILL_MOTION.1, STILL_MOTION.0);
        }
        let mut behind = unmoved;
        if let Some(meeting) = meeting {
            let back = add(meeting.back, MEETS, 0.0);
            add(meeting.front, MEETS, 0.0);
            // Between motions that move apart, what shows up is only in the next frame.
            let (before, after) = self.light.lit(self.at);
            let previous = (back.previous.0.map(|c| c * before), back.previous.1);
            let next = (back.next.0.map(|c| c * after), back.next.1);
            let (only, other) = if meeting.apart {
                (next, previous)
            } else {
                (previous, next)
            };
            if let Some(seen) = [only, other].into_iter().find(|seen| seen.1) {
                behind = seen.0;
            }
        }
        let color = if mixed.total > 0.0 {
            mixed.sum.map(|channel| channel / mixed.total)
        } else {
            unmoved
        };
        // What no motion explains is being covered or uncovered.
        let color = blend(color, behind, ramp(mixed.least, UNEXPLAINED));
        // A double image is less visible than blocks out of place.
        let doubt = near.mean(|index| field.doubts[index]);
        (
            // Between two places there is nothing in the middle: the nearest frame stays.
            blend(color, blend(unmoved, nearest, self.cut), doubt),
            mixed.least <= AGREE && doubt < SURE,
        )
    }

    fn fill(&self, band: &mut [u8], column: usize, row: usize, field: &Field) {
        let index = row * field.columns + column;
        let (left, top) = (column * BLOCK, row * BLOCK);
        let width = self.previous.width;
        let still = self.still.counts[index];
        let background = self.still.background[index];
        let meeting = self
            .varied
            .near(column, row)
            .then(|| Meeting::find(field, column, row))
            .flatten();
        let lines = band.as_chunks_mut::<4>().0.chunks_mut(width).enumerate();
        for (line, pixels) in lines {
            for (offset, out) in pixels[left..].iter_mut().take(BLOCK).enumerate() {
                let (x, y) = (left + offset, top + line);
                let place = y * width + x;
                let shown = |frame: &Frame| {
                    let [r, g, b, _] = frame.pixels[place].map(f32::from);
                    [r, g, b]
                };
                let (before, after) = (shown(&self.previous), shown(&self.next));
                let unmoved = blend(before, after, self.at);
                let nearest = if self.at < 0.5 { before } else { after };
                let (color, confirmed) =
                    self.pixel(x, y, field, meeting.as_ref(), (unmoved, nearest));
                // Only an object that crosses a still background covers a still pixel; over a
                // moving one, what is still is text.
                let (a, b) = (self.previous.pixels[place], self.next.pixels[place]);
                let stays = still > 0 && !self.still.moving[place] && !(background && confirmed);
                let shown = if stays || is_kept(a, b, self.light) {
                    unmoved
                } else {
                    color
                };
                let [r, g, b] = shown.map(|channel| (channel + 0.5) as u8);
                *out = [r, g, b, 255];
            }
        }
    }
}

/// The four blocks whose centres are around a place, and how near each one is.
struct Near {
    blocks: [usize; 4],
    shares: [f32; 4],
}

impl Near {
    fn new((x, y): (f32, f32), field: &Field) -> Self {
        let place = |value: f32, count: usize| {
            let value = value / BLOCK as f32 - 0.5;
            let before = value.floor();
            let block = |at: f32| at.clamp(0.0, count as f32 - 1.0) as usize;
            ([block(before), block(before + 1.0)], value - before)
        };
        let ((columns, right), (rows, below)) = (place(x, field.columns), place(y, field.rows));
        let share = |part: f32, side: usize| if side == 0 { 1.0 - part } else { part };
        Self {
            blocks: std::array::from_fn(|i| rows[i / 2] * field.columns + columns[i % 2]),
            shares: std::array::from_fn(|i| share(right, i % 2) * share(below, i / 2)),
        }
    }

    fn mean(&self, value: impl Fn(usize) -> f32) -> f32 {
        let pairs = self.blocks.iter().zip(self.shares);
        pairs.map(|(&index, share)| value(index) * share).sum()
    }
}

fn blend(a: Color, b: Color, weight: f32) -> Color {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * weight)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interpolate::blend as average;
    use crate::quality;
    use crate::scene::Scene;

    const SIZE: (u32, u32) = (640, 360);

    fn frames(scene: Scene, speed: f32) -> (RgbaImage, RgbaImage) {
        (
            scene.render(SIZE, speed, 0.0),
            scene.render(SIZE, speed, 1.0),
        )
    }

    #[test]
    fn follows_the_motion_at_any_position() {
        let (previous, next) = frames(Scene::Camera, 12.0);
        for at in [0.25, 0.5, 0.75] {
            let output = interpolate(&previous, &next, Position::new(at).unwrap()).unwrap();
            let score = quality::ssim(&output, &Scene::Camera.render(SIZE, 12.0, at)).mean;
            assert!(score > 0.93, "{score} at {at}");
        }
    }

    #[test]
    fn keeps_still_text_over_a_moving_scene() {
        let (previous, next) = frames(Scene::Hud, 12.0);
        let output = interpolate(&previous, &next, Position::MIDDLE).unwrap();
        let (left, top, width, height) = Scene::Hud.focus(SIZE).unwrap();
        let mut white = 0;
        for y in top..top + height {
            for x in left..left + width {
                let pixel = previous.get_pixel(x, y);
                if pixel.0 == [255; 4] && pixel == next.get_pixel(x, y) {
                    assert_eq!(output.get_pixel(x, y), pixel);
                    white += 1;
                }
            }
        }
        assert!(white > 500);
    }

    #[test]
    fn equal_frames_stay_the_same() {
        let (previous, _) = frames(Scene::Object, 0.0);
        let output = interpolate(&previous, &previous, Position::MIDDLE).unwrap();
        assert_eq!(output, previous);
    }

    #[test]
    fn a_flash_becomes_the_average() {
        let (white, scene) = crate::scene::flash(SIZE);
        let output = interpolate(&white, &scene, Position::MIDDLE).unwrap();
        let average = average(&white, &scene, Position::MIDDLE).unwrap();
        assert!(quality::psnr(&output, &average) > 45.0);
    }

    #[test]
    fn a_cut_shows_the_nearest_frame() {
        let (previous, next) = frames(Scene::Cut, 12.0);
        for (at, shown) in [(0.25, &previous), (0.75, &next)] {
            let output = interpolate(&previous, &next, Position::new(at).unwrap()).unwrap();
            let score = quality::ssim(&output, shown).mean;
            assert!(score > 0.95, "{score} at {at}");
        }
    }

    #[test]
    fn accepts_any_size() {
        for size in [(0, 0), (1, 1), (7, 3), (8, 8), (129, 67)] {
            let previous = Scene::Camera.render(size, 5.0, 0.0);
            let next = Scene::Camera.render(size, 5.0, 1.0);
            let output = interpolate(&previous, &next, Position::MIDDLE).unwrap();
            assert_eq!(output.dimensions(), size);
        }
    }

    #[test]
    fn rejects_different_sizes() {
        let (a, b) = (RgbaImage::new(8, 8), RgbaImage::new(9, 8));
        assert!(interpolate(&a, &b, Position::MIDDLE).is_err());
    }
}
