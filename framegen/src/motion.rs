use image::RgbaImage;

use crate::interpolate::Position;
use crate::parallel;

/// Side of the squares that share one motion vector, in pixels of the full frame.
pub const BLOCK: usize = 8;

pub const LEVELS: usize = 5;
/// The compared window is larger than the block, which makes the match less ambiguous.
const WINDOW: usize = 16;
/// Compares one row in every two: the same result in practice for half the work.
const SKIP: usize = 2;
const MARGIN: usize = 32;
/// Search radius on the smallest level, where one pixel is worth 16 of the full frame.
const REACH: i32 = 14;
/// Search radius around the inherited vector on the levels in between, for what is too small to be
/// seen on the smaller ones.
const NEARBY: i32 = 4;
/// Smallest level that looks further than the pixels around the inherited vector.
const COARSE: usize = 2;
/// Level where the whole reach is searched again, every two pixels: the blocks of the smallest one
/// are so large that several motions meet in them.
const WIDE: usize = LEVELS - 2;
const SPAN: (i32, i32) = (28, 14);
/// What a motion found there has to win by.
const FURTHER: i32 = 768;
/// Level where the motions found from the real frames move to the generated one.
pub const PROJECTED: usize = 1;
/// Cost of each pixel of distance from the expected vector, so flat areas follow their surroundings.
const SMOOTHNESS: i32 = 24;
/// The same around a projected vector: a flat background seen on both sides of a small object
/// matches better than the object itself, and must not replace it.
const FAITHFULNESS: i32 = 64;
/// Mean difference charged to motions that leave the frame, where there is nothing to compare.
const OUTSIDE: i32 = 12;
/// The same from a real frame, where leaving must not be better than a poor match.
const LOST: i32 = 40;
/// Cost of each pixel between the motions found from each real frame, and their limit.
const DISAGREEMENT: (i32, i32) = (60, 16);
/// Advantage of each pixel of motion, and its limit: what moves more is usually in front.
const SPEED: (i32, i32) = (20, 2000);
/// Mean contrast below which a block matches almost anywhere, so its own vector means little.
const FLAT: i32 = 2;
/// Mean difference that a flat block accepts to move like what is around it.
const ACCEPTED: i32 = 2;
/// Cost of each pixel between a final vector and those around it, and the most that count for each.
const AGREEMENT: (i32, i32) = (16, 16);
/// Mean difference up to which a vector explains the whole block, text included.
const CLEAR: f32 = 4.0;
/// Mean difference from which a vector starts to be doubted, and the range until it is lost.
const DOUBTFUL: (f32, f32) = (16.0, 16.0);
/// The same for the part of the surroundings that moves otherwise. At the edge of an object it is
/// about half.
const DISORDER: (f32, f32) = (0.55, 0.25);
/// Part of the speed that perspective may change from one of the places compared to the next.
const SPEEDY: f32 = 0.05;
/// A reduced level where one pixel is about a block, and the difference there that shows fully.
const SEEN: usize = 3;
const SHOWS: f32 = 12.0;
/// The doubt from which a part of the frame starts to be lost, and the range until all of it is.
const FAILURE: (f32, f32) = (0.2, 0.2);
/// How far, in steps of blocks, a part that is lost takes what is around it.
const REGION: i32 = 6;
const STEP: usize = 3;
const NARROW: f32 = 0.009;
/// Change of brightness, in doublings, from which a fade is not followed, and the range until it is
/// not at all.
const STRONG: (f32, f32) = (0.45, 0.25);
/// Blocks on each side over which the doubt fades.
const FADE: usize = 2;

/// Motion of a block from the previous to the next frame, in pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Vector {
    pub x: f32,
    pub y: f32,
}

impl Vector {
    fn whole(self) -> Step {
        (self.x.round() as i32, self.y.round() as i32)
    }
}

impl From<Step> for Vector {
    fn from(step: Step) -> Self {
        Self {
            x: step.0 as f32,
            y: step.1 as f32,
        }
    }
}

pub struct Field {
    pub columns: usize,
    pub rows: usize,
    pub vectors: Vec<Vector>,
    /// Mean difference between the frames under each vector; 0 where it was not measured.
    pub differences: Vec<f32>,
    /// How little each vector is to be trusted, from 0 to 1.
    pub doubts: Vec<f32>,
    /// What was found from the previous frame and from the next one.
    pub found: [Found; 2],
}

/// The motion of the blocks of a real frame, in pixels, on a reduced level.
pub struct Found {
    columns: usize,
    vectors: Vec<Vector>,
}

impl Found {
    fn new(grid: &Grid) -> Self {
        let size = (1 << PROJECTED) as f32;
        let scaled = |&(x, y): &Step| Vector {
            x: x as f32 * size,
            y: y as f32 * size,
        };
        Self {
            columns: grid.columns,
            vectors: grid.steps.iter().map(scaled).collect(),
        }
    }

    /// The distance from a motion to the most alike around a place.
    pub fn nearest(&self, (x, y): (f32, f32), vector: Vector) -> f32 {
        let rows = self.vectors.len() / self.columns;
        let size = (BLOCK << PROJECTED) as f32;
        let (left, top) = ((x / size - 0.5).floor(), (y / size - 0.5).floor());
        let mut least = f32::INFINITY;
        for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            let column = (left + dx).clamp(0.0, self.columns as f32 - 1.0) as usize;
            let row = (top + dy).clamp(0.0, rows as f32 - 1.0) as usize;
            let found = self.vectors[row * self.columns + column];
            least = least.min((found.x - vector.x).hypot(found.y - vector.y));
        }
        least
    }
}

/// Whole vectors of a level, by rows of blocks.
struct Grid {
    columns: usize,
    steps: Vec<Step>,
}

type Step = (i32, i32);

/// Samples on each side of the frame that tell whether it fades.
const SAMPLES: usize = 32;
const ENOUGH: usize = 64;
/// What is darker than this, over the 3 channels, says nothing about it.
const SEEN_FROM: u32 = 24;
const BLACK: u32 = 3;
const FULL: u8 = 250;
/// Turns of the camera also change the brightness, up to about this, in doublings.
const FADES: f32 = 0.18;
/// Almost black has too little left to be compared.
const MOST: f32 = 6.0;

/// What each frame is multiplied by to be compared, while the picture fades: the darker one as if it
/// were as bright as the other.
#[derive(Clone, Copy, PartialEq)]
pub struct Light {
    pub previous: f32,
    pub next: f32,
}

impl Light {
    const STEADY: Self = Self {
        previous: 1.0,
        next: 1.0,
    };

    pub fn steady(self) -> bool {
        self == Self::STEADY
    }

    /// What most places did.
    fn new(previous: &RgbaImage, next: &RgbaImage) -> Self {
        let (width, height) = (previous.width() as usize, previous.height() as usize);
        let mut changes = Vec::new();
        for index in 0..SAMPLES * SAMPLES {
            let at = |count: usize, size: usize| ((2 * count + 1) * size / (2 * SAMPLES)) as u32;
            let (x, y) = (at(index % SAMPLES, width), at(index / SAMPLES, height));
            let color = |image: &RgbaImage| {
                let [r, g, b, _] = image.get_pixel(x, y).0;
                [r, g, b]
            };
            let (a, b) = (color(previous), color(next));
            // What is as bright as it gets may have been brighter still.
            if a.iter().chain(&b).any(|&channel| channel >= FULL) {
                continue;
            }
            let sum = |color: [u8; 3]| color.map(u32::from).iter().sum::<u32>();
            let (before, after) = (sum(a), sum(b));
            if before.max(after) > SEEN_FROM && before.min(after) >= BLACK {
                changes.push((after as f32 / before as f32).log2());
            }
        }
        if changes.len() < ENOUGH {
            return Self::STEADY;
        }
        changes.sort_by(f32::total_cmp);
        let change = changes[changes.len() / 2];
        if change.abs() < FADES {
            return Self::STEADY;
        }
        Self {
            previous: change.max(0.0).exp2().min(MOST),
            next: (-change).max(0.0).exp2().min(MOST),
        }
    }

    /// What turns the brightness of each frame into that of one between them.
    pub fn lit(self, at: f32) -> (f32, f32) {
        let change = self.previous / self.next;
        let here = 1.0 + (change - 1.0) * at;
        (here, here / change)
    }
}

/// Luma with repeated borders, so windows may leave the frame.
struct Plane {
    width: usize,
    height: usize,
    stride: usize,
    data: Vec<u8>,
}

impl Plane {
    fn build(width: usize, height: usize, fill: impl Fn(usize, &mut [u8]) + Sync) -> Self {
        let stride = width + 2 * MARGIN;
        let mut data = vec![0; stride * (height + 2 * MARGIN)];
        let inner = &mut data[MARGIN * stride..(MARGIN + height) * stride];
        parallel::rows(inner, stride, |y, row| {
            fill(y, &mut row[MARGIN..MARGIN + width]);
            let (first, last) = (row[MARGIN], row[MARGIN + width - 1]);
            row[..MARGIN].fill(first);
            row[MARGIN + width..].fill(last);
        });
        for y in 0..MARGIN {
            data.copy_within(MARGIN * stride..(MARGIN + 1) * stride, y * stride);
            let last = (MARGIN + height - 1) * stride;
            data.copy_within(last..last + stride, (MARGIN + height + y) * stride);
        }
        Self {
            width,
            height,
            stride,
            data,
        }
    }

    fn at(&self, x: usize, y: usize) -> u8 {
        self.data[(MARGIN + y) * self.stride + MARGIN + x]
    }

    /// Blue counts more than usual: dark blue scenes would have almost no detail.
    /// Each colour is multiplied, up to white: a light brighter than that stays white for a while
    /// when it fades.
    fn luma(image: &RgbaImage, times: f32) -> Self {
        let (width, height) = (image.width() as usize, image.height() as usize);
        let source = image.as_raw();
        Self::build(width, height, |y, row| {
            let pixels = source[y * width * 4..(y + 1) * width * 4]
                .as_chunks::<4>()
                .0;
            for (out, &[r, g, b, _]) in row.iter_mut().zip(pixels) {
                let lit = |channel: u8| {
                    if times == 1.0 {
                        channel
                    } else {
                        (f32::from(channel) * times).round() as u8
                    }
                };
                let [r, g, b] = [r, g, b].map(lit);
                *out = ((u16::from(r) * 64 + u16::from(g) * 128 + u16::from(b) * 64) >> 8) as u8;
            }
        })
    }

    fn half(&self) -> Self {
        let (width, height) = (self.width.div_ceil(2), self.height.div_ceil(2));
        Self::build(width, height, |y, row| {
            let start = |line: usize| (MARGIN + line) * self.stride + MARGIN;
            let top = &self.data[start(y * 2)..][..width * 2];
            let bottom = &self.data[start(y * 2 + 1)..][..width * 2];
            let pairs = top.as_chunks::<2>().0.iter().zip(bottom.as_chunks::<2>().0);
            for (out, (a, b)) in row.iter_mut().zip(pairs) {
                let sum = u16::from(a[0]) + u16::from(a[1]) + u16::from(b[0]) + u16::from(b[1]);
                *out = ((sum + 2) >> 2) as u8;
            }
        })
    }

    /// Sum of the differences between the window of the block at `origin` and its mean.
    fn contrast(&self, origin: Step) -> i32 {
        let offset = (WINDOW - BLOCK) as i32 / 2;
        let start = self.window(origin.0 - offset, origin.1 - offset);
        let values = || {
            (0..WINDOW)
                .flat_map(move |row| &self.data[start + row * self.stride..][..WINDOW])
                .map(|&value| i32::from(value))
        };
        let mean = values().sum::<i32>() / (WINDOW * WINDOW) as i32;
        values().map(|value| (value - mean).abs()).sum()
    }

    /// Index of the window at (x, y), moved to the nearest place where it fits.
    fn window(&self, x: i32, y: i32) -> usize {
        let fit = |value: i32, size: usize| {
            let last = (size + 2 * MARGIN - WINDOW) as i32;
            (value + MARGIN as i32).clamp(0, last) as usize
        };
        fit(y, self.height) * self.stride + fit(x, self.width)
    }
}

/// Parts of the picture on each side, and shades in the histogram of each part.
const PARTS: usize = 4;
const SHADES: usize = 16;
/// Share of the samples that changed of shade from which the frames show different places, and the
/// range until it is certain. Motion alone rarely gets there.
const CUT: (f32, f32) = (0.45, 0.15);
/// Share of the samples in one shade from which a frame is plain: a flash or a black screen.
const PLAIN: f32 = 0.9;

/// Whether the frames show different places, from 0 to 1.
fn cut(previous: &RgbaImage, next: &RgbaImage, light: Light) -> f32 {
    let samples = (SAMPLES * SAMPLES) as f32;
    // With both as bright as each other, or a fade would look like another place.
    let [a, b] = [(previous, light.previous), (next, light.next)].map(|(image, times)| {
        let mut shades = [0i32; PARTS * PARTS * SHADES];
        for index in 0..SAMPLES * SAMPLES {
            let (column, row) = (index % SAMPLES, index / SAMPLES);
            let at = |count: usize, size: u32| (2 * count as u32 + 1) * size / (2 * SAMPLES as u32);
            let pixel = image.get_pixel(at(column, image.width()), at(row, image.height()));
            let [r, g, b, _] = pixel.0.map(|c| (f32::from(c) / 255.0 * times).min(1.0));
            let shade = ((0.25 * r + 0.5 * g + 0.25 * b) * SHADES as f32) as usize;
            let part = row * PARTS / SAMPLES * PARTS + column * PARTS / SAMPLES;
            shades[part * SHADES + shade.min(SHADES - 1)] += 1;
        }
        shades
    });
    let plain = |shades: &[i32]| {
        (0..SHADES).any(|shade| {
            let sum: i32 = shades.iter().skip(shade).step_by(SHADES).sum();
            sum as f32 >= PLAIN * samples
        })
    };
    if plain(&a) || plain(&b) {
        return 0.0;
    }
    let changed: i32 = a.iter().zip(&b).map(|(a, b)| (a - b).abs()).sum();
    ramp(changed as f32 / (2.0 * samples), CUT)
}

/// Reduced copies of both frames, as bright as each other.
pub struct Levels {
    levels: Vec<Level>,
    pub light: Light,
    /// Whether the frames show different places, from 0 to 1.
    pub cut: f32,
}

impl Levels {
    pub fn new(previous: &RgbaImage, next: &RgbaImage) -> Self {
        let light = Light::new(previous, next);
        let mut levels = vec![Level {
            previous: Plane::luma(previous, light.previous),
            next: Plane::luma(next, light.next),
        }];
        while levels.len() < LEVELS {
            let larger = &levels[levels.len() - 1];
            let level = Level {
                previous: larger.previous.half(),
                next: larger.next.half(),
            };
            levels.push(level);
        }
        Self {
            levels,
            light,
            cut: cut(previous, next, light),
        }
    }
}

struct Level {
    previous: Plane,
    next: Plane,
}

impl Level {
    /// Whether the centre of the block at (x, y) is outside the frame.
    fn leaves(&self, x: i32, y: i32) -> bool {
        let half = BLOCK as i32 / 2;
        let outside = |value: i32, size: usize| value + half < 0 || value + half >= size as i32;
        outside(x, self.previous.width) || outside(y, self.previous.height)
    }

    /// Runs `find` on every block, with its corner, column, row and the vector found on its left.
    fn search(&self, find: impl Fn(Step, usize, usize, Option<Step>) -> Best + Sync) -> Grid {
        let columns = self.previous.width.div_ceil(BLOCK);
        let rows = self.previous.height.div_ceil(BLOCK);
        let mut steps = vec![(0, 0); columns * rows];
        parallel::rows(&mut steps, columns, |row, line| {
            let mut left = None;
            for (column, step) in line.iter_mut().enumerate() {
                let origin = ((column * BLOCK) as i32, (row * BLOCK) as i32);
                *step = find(origin, column, row, left).vector;
                left = Some(*step);
            }
        });
        Grid { columns, steps }
    }

    fn moves_out(&self, origin: Step, vector: Step, at: Weight) -> bool {
        let (x, y) = (origin.0 - at.of(vector.0), origin.1 - at.of(vector.1));
        self.leaves(x, y) || self.leaves(x + vector.0, y + vector.1)
    }

    /// Difference between what the block at `origin` of the generated frame shows in both real ones
    /// if it moves by `vector`.
    fn difference(&self, origin: Step, vector: Step, at: Weight) -> i32 {
        if self.moves_out(origin, vector, at) {
            let mean = if at.is_real() { LOST } else { OUTSIDE };
            return mean * (WINDOW * WINDOW) as i32;
        }
        let back = (at.of(vector.0), at.of(vector.1));
        let offset = (WINDOW - BLOCK) as i32 / 2;
        let (x, y) = (origin.0 - offset, origin.1 - offset);
        let a = self.previous.window(x - back.0, y - back.1);
        let b = self
            .next
            .window(x + vector.0 - back.0, y + vector.1 - back.1);
        let stride = self.previous.stride;
        let length = stride * (WINDOW - 1) + WINDOW;
        let (a, b) = (
            &self.previous.data[a..][..length],
            &self.next.data[b..][..length],
        );
        let mut sum = 0;
        for row in (0..WINDOW).step_by(SKIP) {
            let start = row * stride;
            if let (Some(a), Some(b)) = (a[start..].first_chunk(), b[start..].first_chunk()) {
                sum += row_difference(a, b);
            }
        }
        (sum * SKIP as u32) as i32
    }
}

/// Written so that the compiler turns it into the processor's sum of absolute differences.
#[inline(always)]
fn row_difference(a: &[u8; WINDOW], b: &[u8; WINDOW]) -> u32 {
    let mut sum = 0;
    for i in 0..WINDOW {
        sum += u32::from(a[i].abs_diff(b[i]));
    }
    sum
}

/// Position of the generated frame in 1/256: rounding a float is slow on processors without SSE4.
#[derive(Clone, Copy)]
struct Weight(i32);

impl Weight {
    const PREVIOUS: Self = Self(0);
    const NEXT: Self = Self(256);

    /// Whether the position is that of a real frame.
    fn is_real(self) -> bool {
        self.0 == Self::PREVIOUS.0 || self.0 == Self::NEXT.0
    }

    /// The part of a distance covered before the generated frame.
    fn of(self, distance: i32) -> i32 {
        (distance * self.0 + 128) >> 8
    }
}

struct Best {
    vector: Step,
    cost: i32,
}

/// Finds the motion of each block of the frame at `at`.
///
/// Searches from each real frame, where every block has something to find, moves the results to the
/// new frame and adjusts them there. Searching only from the new frame would lose what is small and
/// fast: the background seen on both sides of it matches better.
///
/// `covered` marks the blocks hidden by still text, which take the motion around them when their
/// own is not clear. `moving` marks the blocks that change between the frames.
pub fn estimate(levels: &Levels, at: Position, covered: &[bool], moving: &[bool]) -> Field {
    let Levels { levels, light, .. } = levels;

    let at = Weight((at.value() * 256.0).round() as i32);
    let forward = from_real(levels, Weight::PREVIOUS);
    let backward = from_real(levels, Weight::NEXT);
    let mut grid = project(&levels[PROJECTED], &forward, &backward, at);
    for level in levels[..PROJECTED].iter().rev() {
        grid = level.search(|origin, column, row, left| {
            let around = Around::new(&grid, column / 2, row / 2);
            refine(level, origin, at, &around, left)
        });
    }

    let Grid { columns, steps } = grid;
    let mut measured = vec![(Vector::default(), 0.0); steps.len()];
    parallel::rows(&mut measured, columns, |row, line| {
        for (column, vector) in line.iter_mut().enumerate() {
            let origin = ((column * BLOCK) as i32, (row * BLOCK) as i32);
            let step = agreed(&levels[0], origin, at, &steps, columns, (column, row));
            *vector = between_pixels(&levels[0], origin, step, at);
        }
    });
    let (vectors, mut differences): (Vec<_>, Vec<_>) = measured.into_iter().unzip();
    // Text hides the motion behind it only when no vector fits both.
    let hidden: Vec<bool> = covered
        .iter()
        .zip(&mut differences)
        .map(|(&covered, difference)| {
            let hidden = covered && *difference > CLEAR;
            if hidden {
                *difference = 0.0;
            }
            hidden
        })
        .collect();
    let vectors = fill(&vectors, columns, &hidden);
    let seen = &levels[SEEN];
    let weights: Vec<f32> = (0..vectors.len())
        .map(|index| {
            let shown = |plane: &Plane| {
                let x = (index % columns).min(plane.width - 1);
                let y = (index / columns).min(plane.height - 1);
                f32::from(plane.at(x, y))
            };
            let change = (shown(&seen.previous) - shown(&seen.next)).abs();
            // What leaves the frame was compared with nothing: those around tell about it.
            let origin = (
                (index % columns * BLOCK) as i32,
                (index / columns * BLOCK) as i32,
            );
            if moving[index] && !levels[0].moves_out(origin, vectors[index].whole(), at) {
                (change / SHOWS).clamp(0.05, 1.0)
            } else {
                0.0
            }
        })
        .collect();
    // A fade this strong lasts a few frames, and too little is left to follow: the average is clean.
    let strong = ramp((light.previous / light.next).log2().abs(), STRONG);
    let mut doubts = doubt(&vectors, &differences, columns, &weights);
    for doubt in &mut doubts {
        *doubt = doubt.max(strong);
    }
    Field {
        columns,
        rows: steps.len() / columns,
        vectors,
        differences,
        doubts,
        found: [Found::new(&forward), Found::new(&backward)],
    }
}

/// Finds the motion of each block of a real frame. Starts on a reduced copy, which makes long
/// motions short, and refines on each larger one.
fn from_real(levels: &[Level], at: Weight) -> Grid {
    let mut parent: Option<Grid> = None;
    for (index, level) in levels.iter().enumerate().skip(PROJECTED).rev() {
        let found = level.search(|origin, column, row, left| match &parent {
            None => search_near(
                level,
                origin,
                at,
                Best {
                    vector: (0, 0),
                    cost: level.difference(origin, (0, 0), at),
                },
                (REACH, SMOOTHNESS / 3),
            ),
            Some(parent) => {
                let around = Around::new(parent, column / 2, row / 2);
                let mut best = refine(level, origin, at, &around, left);
                if index == WIDE {
                    best = search_wide(level, origin, at, best, around.0[0]);
                }
                if index < COARSE {
                    return best;
                }
                search_near(level, origin, at, best, (NEARBY, SMOOTHNESS))
            }
        });
        parent = Some(median(&found));
    }
    let found = parent.unwrap_or(Grid {
        columns: 1,
        steps: vec![(0, 0)],
    });
    inherit(&levels[PROJECTED], found, at)
}

/// Makes flat blocks move like those around them that have something to follow. Otherwise the sky
/// between two trees seems still, and competes with them for the same place.
fn inherit(level: &Level, grid: Grid, at: Weight) -> Grid {
    let Grid { columns, steps } = grid;
    let plane = if at.0 == Weight::PREVIOUS.0 {
        &level.previous
    } else {
        &level.next
    };
    let origin = |index: usize| {
        (
            (index % columns * BLOCK) as i32,
            (index / columns * BLOCK) as i32,
        )
    };
    let area = (WINDOW * WINDOW) as i32;
    let mut flat = vec![false; steps.len()];
    parallel::rows(&mut flat, columns, |row, line| {
        for (column, flat) in line.iter_mut().enumerate() {
            *flat = plane.contrast(origin(row * columns + column)) < FLAT * area;
        }
    });
    let vectors: Vec<Vector> = steps.iter().map(|&step| step.into()).collect();
    let filled = fill(&vectors, columns, &flat);
    let steps = (0..steps.len())
        .map(|index| {
            let (own, around) = (steps[index], filled[index].whole());
            if !flat[index] || own == around {
                return own;
            }
            let origin = origin(index);
            let limit = level.difference(origin, own, at) + ACCEPTED * area;
            let accepts = level.moves_out(origin, around, at)
                || level.difference(origin, around, at) <= limit;
            if accepts { around } else { own }
        })
        .collect();
    Grid { columns, steps }
}

/// Replaces each vector by the one of its 3x3 neighbours that is closest to all the others, which
/// removes the matches found by chance.
fn median(grid: &Grid) -> Grid {
    let columns = grid.columns;
    let rows = grid.steps.len() / columns;
    let mut steps = vec![(0, 0); grid.steps.len()];
    parallel::rows(&mut steps, columns, |row, line| {
        for (column, step) in line.iter_mut().enumerate() {
            let near = || {
                (row.saturating_sub(1)..(row + 2).min(rows)).flat_map(move |y| {
                    (column.saturating_sub(1)..(column + 2).min(columns))
                        .map(move |x| grid.steps[y * columns + x])
                })
            };
            let sum = |vector: Step| near().map(|other| apart(vector, other)).sum::<i32>();
            // Its own vector wins a tie.
            let own = grid.steps[row * columns + column];
            *step = std::iter::once(own)
                .chain(near())
                .min_by_key(|&vector| sum(vector))
                .unwrap_or(own);
        }
    });
    Grid { columns, steps }
}

fn apart(a: Step, b: Step) -> i32 {
    (a.0 - b.0).abs() + (a.1 - b.1).abs()
}

/// Moves the blocks of both real frames to where they are at `at`. Where several land, the one that
/// matches best stays; where none does, the block takes the motion around it.
fn project(level: &Level, forward: &Grid, backward: &Grid, at: Weight) -> Grid {
    let columns = forward.columns;
    let rows = forward.steps.len() / columns;
    let size = BLOCK as i32;
    let block = |x: i32, y: i32| {
        let inside = x >= 0 && y >= 0 && x < columns as i32 && y < rows as i32;
        inside.then(|| y as usize * columns + x as usize)
    };
    let mut landed: Vec<Option<Best>> = Vec::new();
    landed.resize_with(forward.steps.len(), || None);
    for (own, other, sign, before) in [
        (forward, backward, 1, at.0),
        (backward, forward, -1, 256 - at.0),
    ] {
        for (index, &vector) in own.steps.iter().enumerate() {
            let (x, y) = (
                (index % columns) as i32 * size,
                (index / columns) as i32 * size,
            );
            let moved = |weight: Weight| {
                let part = |distance: i32| sign * weight.of(distance);
                (x + part(vector.0), y + part(vector.1))
            };
            let end = moved(Weight::NEXT);
            let back = block(
                (end.0 + size / 2).div_euclid(size),
                (end.1 + size / 2).div_euclid(size),
            );
            let disagreement = back.map_or(DISAGREEMENT.1 / 2, |back| {
                apart(vector, other.steps[back]).min(DISAGREEMENT.1)
            });
            let speed = apart(vector, (0, 0)) * SPEED.0;
            let penalty = disagreement * DISAGREEMENT.0 - speed.min(SPEED.1);

            let (left, top) = moved(Weight(before));
            let touched = |start: i32| start.div_euclid(size)..=(start + size - 1).div_euclid(size);
            for y in touched(top) {
                for x in touched(left) {
                    let Some(target) = block(x, y) else { continue };
                    let cost = level.difference((x * size, y * size), vector, at) + penalty;
                    if landed[target].as_ref().is_none_or(|best| cost < best.cost) {
                        landed[target] = Some(Best { vector, cost });
                    }
                }
            }
        }
    }
    let unknown: Vec<bool> = landed.iter().map(Option::is_none).collect();
    let known: Vec<Vector> = landed
        .iter()
        .map(|best| {
            best.as_ref()
                .map_or(Vector::default(), |best| best.vector.into())
        })
        .collect();
    let steps = fill(&known, columns, &unknown)
        .iter()
        .map(|vector| vector.whole())
        .collect();
    Grid { columns, steps }
}

/// Position of a value in a range given by its start and length, from 0 to 1.
pub fn ramp(value: f32, (start, length): (f32, f32)) -> f32 {
    ((value - start) / length).clamp(0.0, 1.0)
}

/// How little each vector is to be trusted: the frames differ under it, or it has nothing to do with
/// those around it. Where most of what moves is lost, as in a flash, a cut or the near side of a fast
/// turn, all that is around is. `weights` tell how much a mistake would show in each block.
fn doubt(vectors: &[Vector], differences: &[f32], columns: usize, weights: &[f32]) -> Vec<f32> {
    let rows = vectors.len() / columns;
    let mut single = vec![0.0; vectors.len()];
    parallel::rows(&mut single, columns, |row, line| {
        for (column, doubt) in line.iter_mut().enumerate() {
            let index = row * columns + column;
            let own = vectors[index];
            let slope = 3.2 + SPEEDY * own.x.hypot(own.y);
            let (mut others, mut count) = (0, 0);
            for y in -2..=2i32 {
                for x in -2..=2i32 {
                    let (column, row) = (column as i32 + 2 * x, row as i32 + 2 * y);
                    let inside =
                        column >= 0 && row >= 0 && column < columns as i32 && row < rows as i32;
                    if !inside {
                        continue;
                    }
                    let other = vectors[row as usize * columns + column as usize];
                    let change = (other.x - own.x).hypot(other.y - own.y);
                    // Perspective also changes the motion, but little by little.
                    others += i32::from(change > 4.0 + slope * x.abs().max(y.abs()) as f32);
                    count += 1;
                }
            }
            let disorder = ramp(others as f32 / count as f32, DISORDER);
            *doubt = disorder.max(ramp(differences[index], DOUBTFUL));
        }
    });

    let failure = |column: usize, row: usize| {
        let (mut lost, mut total) = (0.0, 1e-6);
        // The same places for every block around, or their pattern would show.
        let places = |middle: usize, count: usize| {
            (-REGION..=REGION)
                .map(move |step| (middle / STEP) as i32 * STEP as i32 + step * STEP as i32)
                .filter(move |&place| place >= 0 && place < count as i32)
        };
        for y in places(row, rows) {
            for x in places(column, columns) {
                let away = (x - column as i32, y - row as i32);
                let distance = (away.0 * away.0 + away.1 * away.1) as f32;
                let index = y as usize * columns + x as usize;
                let weight = weights[index] * (-NARROW * distance).exp();
                lost += weight * single[index];
                total += weight;
            }
        }
        ramp(lost / total, FAILURE)
    };
    let mut faded = vec![0.0; single.len()];
    parallel::rows(&mut faded, columns, |row, line| {
        let rows = row.saturating_sub(FADE)..(row + FADE + 1).min(rows);
        for (column, doubt) in line.iter_mut().enumerate() {
            let near = column.saturating_sub(FADE)..(column + FADE + 1).min(columns);
            let sum: f32 = rows
                .clone()
                .flat_map(|row| &single[row * columns..][near.clone()])
                .sum();
            *doubt = (sum / (rows.len() * near.len()) as f32).max(failure(column, row));
        }
    });
    faded
}

/// Replaces the vectors of the `unknown` blocks by those of the nearest known ones in the same row
/// and column, the closest counting more.
fn fill(vectors: &[Vector], columns: usize, unknown: &[bool]) -> Vec<Vector> {
    let rows = vectors.len() / columns;
    let mut filled = vectors.to_vec();
    for index in (0..vectors.len()).filter(|&index| unknown[index]) {
        let (column, row) = (index % columns, index / columns);
        let known = |index: &usize| !unknown[*index];
        let nearest = [
            (row * columns..index).rev().find(known),
            (index + 1..(row + 1) * columns).find(known),
            (0..row).rev().map(|row| row * columns + column).find(known),
            (row + 1..rows)
                .map(|row| row * columns + column)
                .find(known),
        ];
        let (mut sum, mut total) = (Vector::default(), 0.0);
        for found in nearest.into_iter().flatten() {
            let distance = (found % columns).abs_diff(column) + (found / columns).abs_diff(row);
            let weight = 1.0 / (distance * distance) as f32;
            sum.x += vectors[found].x * weight;
            sum.y += vectors[found].y * weight;
            total += weight;
        }
        if total > 0.0 {
            filled[index] = Vector {
                x: sum.x / total,
                y: sum.y / total,
            };
        }
    }
    filled
}

/// Tries every vector up to a distance from the best one, charging for each pixel of it.
fn search_near(
    level: &Level,
    origin: Step,
    at: Weight,
    mut best: Best,
    (reach, charge): (i32, i32),
) -> Best {
    let centre = best.vector;
    for y in -reach..=reach {
        for x in -reach..=reach {
            let vector = (centre.0 + x, centre.1 + y);
            let cost = level.difference(origin, vector, at) + charge * (x.abs() + y.abs());
            if cost < best.cost {
                best = Best { vector, cost };
            }
        }
    }
    best
}

/// Looks for a motion that the smaller level missed, from the whole reach.
fn search_wide(level: &Level, origin: Step, at: Weight, mut best: Best, expected: Step) -> Best {
    for y in (-SPAN.1..=SPAN.1).step_by(2) {
        for x in (-SPAN.0..=SPAN.0).step_by(2) {
            let cost = level.difference(origin, (x, y), at) + FURTHER;
            if cost < best.cost {
                best = Best {
                    vector: (x, y),
                    cost,
                };
            }
        }
    }
    let centre = best.vector;
    for index in (0..9).filter(|&index| index != 4) {
        let vector = (centre.0 + index % 3 - 1, centre.1 + index / 3 - 1);
        let cost =
            level.difference(origin, vector, at) + SMOOTHNESS * apart(vector, expected).min(8);
        if cost < best.cost {
            best = Best { vector, cost };
        }
    }
    best
}

/// Vectors that the smaller level found at and around a block, in pixels of the current one.
struct Around([Step; 9]);

impl Around {
    fn new(parent: &Grid, column: usize, row: usize) -> Self {
        let columns = parent.columns;
        let rows = parent.steps.len() / columns;
        Self(std::array::from_fn(|index| {
            // The block itself comes first.
            let index = (index + 4) % 9;
            let x = (column + index % 3).saturating_sub(1).min(columns - 1);
            let y = (row + index / 3).saturating_sub(1).min(rows - 1);
            let step = parent.steps[y * columns + x];
            (step.0 * 2, step.1 * 2)
        }))
    }
}

fn refine(level: &Level, origin: Step, at: Weight, around: &Around, left: Option<Step>) -> Best {
    let expected = around.0[0];
    let charge = if at.is_real() {
        SMOOTHNESS
    } else {
        FAITHFULNESS
    };
    let cost = |vector: Step| {
        level.difference(origin, vector, at) + charge * apart(vector, expected).min(8)
    };
    let mut best = Best {
        vector: expected,
        cost: cost(expected),
    };
    let consider = |vector: Step, best: &mut Best| {
        let cost = cost(vector);
        if cost < best.cost {
            *best = Best { vector, cost };
        }
    };
    for (index, &vector) in around.0.iter().enumerate().skip(1) {
        if !around.0[..index].contains(&vector) {
            consider(vector, &mut best);
        }
    }
    for vector in left.into_iter().chain([(0, 0)]) {
        if vector != best.vector {
            consider(vector, &mut best);
        }
    }
    for _ in 0..2 {
        let centre = best.vector;
        for (x, y) in [
            (-1, 0),
            (1, 0),
            (0, -1),
            (0, 1),
            (-1, -1),
            (1, -1),
            (-1, 1),
            (1, 1),
        ] {
            consider((centre.0 + x, centre.1 + y), &mut best);
        }
        if best.vector == centre {
            break;
        }
    }
    best
}

/// The vector of a block, or that of a neighbour which fits those around better for almost the same
/// difference.
fn agreed(
    level: &Level,
    origin: Step,
    at: Weight,
    steps: &[Step],
    columns: usize,
    (column, row): (usize, usize),
) -> Step {
    let rows = steps.len() / columns;
    let around: [Step; 9] = std::array::from_fn(|index| {
        // The block itself comes first.
        let index = (index + 4) % 9;
        let x = (column + index % 3).saturating_sub(1).min(columns - 1);
        let y = (row + index / 3).saturating_sub(1).min(rows - 1);
        steps[y * columns + x]
    });
    if around.iter().all(|step| *step == around[0]) {
        return around[0];
    }
    let cost = |vector: Step| {
        let distances = around[1..]
            .iter()
            .map(|&other| apart(vector, other).min(AGREEMENT.1));
        level.difference(origin, vector, at) + AGREEMENT.0 * distances.sum::<i32>()
    };
    // The first of those that cost the same wins.
    around
        .into_iter()
        .min_by_key(|&vector| cost(vector))
        .unwrap_or(around[0])
}

/// Places the vector between whole pixels, at the lowest point of a parabola through the differences.
fn between_pixels(level: &Level, origin: Step, step: Step, at: Weight) -> (Vector, f32) {
    let difference = |x, y| level.difference(origin, (step.0 + x, step.1 + y), at);
    let centre = difference(0, 0);
    let lowest = |before: i32, after: i32| {
        let curve = before + after - 2 * centre;
        if centre == 0 || curve <= 0 {
            return 0.0;
        }
        ((before - after) as f32 / (2 * curve) as f32).clamp(-0.5, 0.5)
    };
    let vector = Vector {
        x: step.0 as f32 + lowest(difference(-1, 0), difference(1, 0)),
        y: step.1 as f32 + lowest(difference(0, -1), difference(0, 1)),
    };
    (vector, centre as f32 / (WINDOW * WINDOW) as f32)
}
