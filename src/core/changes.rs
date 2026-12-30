//! Tells real changes of a picture, such as a text or a window, from what only
//! moves by itself: a caret that blinks, a character that breathes, water.
//!
//! The picture is looked at in cells. What is new counts once it stays still,
//! which an animation never does; what comes back a little to the side is a
//! sway, and what goes back and forth between the same looks is a loop.

use std::time::{Duration, Instant};

/// Side of a cell, in pixels of the reduced picture.
const CELL: usize = 16;
/// A cell that did not move for this long shows what it has to show.
const STILL: Duration = Duration::from_millis(200);
/// One that moved so many times, in so long, is animated: it has to rest for
/// longer, and to show something that it did not show while it moved.
const MOVES: usize = 3;
const RECENT: Duration = Duration::from_secs(4);
const REST: Duration = Duration::from_millis(600);
/// Where something is animated, the first time is for learning what it is.
const LEARN: Duration = Duration::from_millis(1000);
/// Once something is new, the rest of the picture gets this long to settle.
const SETTLE: Duration = Duration::from_millis(600);
/// How far something may sway, from one end to the other.
const SWAY: isize = 6;
/// Part of the picture, in hundredths, that makes a new scene even in motion.
const SCENE: usize = 35;
/// Returning to a look so many times, in so long, is a loop.
const RETURNS: usize = 3;
const LOOP: Duration = Duration::from_secs(12);
/// Looks of a cell that are remembered.
const LOOKS: usize = 3;
/// Beyond what an animated cell usually shows.
const BEYOND: u8 = 16;
/// Places told, the largest first.
pub const TOLD: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sensitivity {
    Low,
    Normal,
    High,
}

impl Sensitivity {
    pub fn named(name: Option<&str>) -> Option<Self> {
        Some(match name {
            None | Some("normal") => Self::Normal,
            Some("low") => Self::Low,
            Some("high") => Self::High,
            _ => return None,
        })
    }

    /// The difference that a pixel needs, and how many of them are needed.
    fn needs(self) -> (u8, usize) {
        match self {
            Self::Low => (40, 40),
            Self::Normal => (24, 6),
            Self::High => (12, 3),
        }
    }
}

/// A picture in shades of gray.
#[derive(Clone)]
pub struct Gray {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

impl Gray {
    pub fn from_rgba(pixels: &[u8], width: usize, height: usize) -> Self {
        let gray = pixels.as_chunks::<4>().0.iter().map(|pixel| {
            let [r, g, b] = [pixel[0], pixel[1], pixel[2]].map(u32::from);
            ((r * 77 + g * 150 + b * 29) >> 8) as u8
        });
        let mut pixels: Vec<u8> = gray.collect();
        pixels.resize(width * height, 0);
        Self {
            width,
            height,
            pixels,
        }
    }

    fn at(&self, x: isize, y: isize) -> Option<u8> {
        let inside = x >= 0 && y >= 0 && (x as usize) < self.width && (y as usize) < self.height;
        inside.then(|| self.pixels[y as usize * self.width + x as usize])
    }

    fn columns(&self) -> usize {
        self.width.div_ceil(CELL)
    }

    fn rows(&self) -> usize {
        self.height.div_ceil(CELL)
    }

    /// The pixels of a cell, by their place in the picture.
    fn cell(&self, cell: usize) -> impl Iterator<Item = (usize, usize)> + use<> {
        let (left, top) = (cell % self.columns() * CELL, cell / self.columns() * CELL);
        let (right, bottom) = ((left + CELL).min(self.width), (top + CELL).min(self.height));
        (top..bottom).flat_map(move |y| (left..right).map(move |x| (x, y)))
    }

    fn look(&self, cell: usize) -> Vec<u8> {
        self.cell(cell)
            .map(|(x, y)| self.pixels[y * self.width + x])
            .collect()
    }
}

/// Pixels that differ, and the place that they take.
#[derive(Clone, Copy)]
struct Difference {
    count: usize,
    left: usize,
    right: usize,
}

const NONE: Difference = Difference {
    count: 0,
    left: usize::MAX,
    right: 0,
};

impl Difference {
    fn with(self, other: Self) -> Self {
        Self {
            count: self.count + other.count,
            left: self.left.min(other.left),
            right: self.right.max(other.right),
        }
    }

    /// A caret is only a line.
    fn thin(self) -> bool {
        self.count > 0 && self.right - self.left < 2
    }
}

fn difference(a: &Gray, b: &Gray, cell: usize, least: u8) -> Difference {
    let mut found = NONE;
    for (x, y) in a.cell(cell) {
        let at = y * a.width + x;
        if a.pixels[at].abs_diff(b.pixels[at]) > least {
            found = found.with(Difference {
                count: 1,
                left: x,
                right: x,
            });
        }
    }
    found
}

/// The same for edges from one pixel to the next: a highlight tints a surface
/// and draws lines along it, which keeps them, and what is new, such as text,
/// does not.
fn edges(a: &Gray, b: &Gray, cell: usize, least: u8) -> Difference {
    let mut found = NONE;
    for (x, y) in a.cell(cell) {
        let at = y * a.width + x;
        let edge = |gray: &Gray| match x {
            0 => 0,
            _ => i16::from(gray.pixels[at]) - i16::from(gray.pixels[at - 1]),
        };
        if edge(a).abs_diff(edge(b)) > u16::from(least) {
            found = found.with(Difference {
                count: 1,
                left: x,
                right: x,
            });
        }
    }
    found
}

/// The cells of which it is true, with those that touch them.
fn beside(cells: &[bool], columns: usize) -> Vec<bool> {
    let around = |index: usize| {
        let (x, y) = (index % columns, index / columns);
        (y.saturating_sub(1)..=y + 1).any(|y| {
            (x.saturating_sub(1)..=(x + 1).min(columns - 1))
                .any(|x| cells.get(y * columns + x) == Some(&true))
        })
    };
    (0..cells.len()).map(around).collect()
}

/// Whether what a cell shows is the same in both, a little to the side. It has
/// to fit both ways, or a 1 would be a part of a 0. `counts` tells the cells to
/// look at, because a letter may go on in the ones beside.
fn swayed(
    a: &Gray,
    b: &Gray,
    cell: usize,
    (least, few): (u8, usize),
    counts: impl Fn(usize) -> bool,
) -> bool {
    let (left, top) = (cell % b.columns() * CELL, cell / b.columns() * CELL);
    let across = left.saturating_sub(CELL / 2)..(left + CELL * 3 / 2).min(b.width);
    let down = top.saturating_sub(CELL / 2)..(top + CELL * 3 / 2).min(b.height);
    let around: Vec<(isize, isize)> = down
        .flat_map(|y| across.clone().map(move |x| (x, y)))
        .filter(|(x, y)| counts(y / CELL * b.columns() + x / CELL))
        .map(|(x, y)| (x as isize, y as isize))
        .collect();
    let fits = |across: isize, down: isize| {
        let mut count = 0;
        for &(x, y) in &around {
            for (from, to, across, down) in [(a, b, across, down), (b, a, -across, -down)] {
                let (Some(now), Some(before)) = (to.at(x, y), from.at(x + across, y + down)) else {
                    continue;
                };
                if now.abs_diff(before) > least && !between(from, x + across, y + down, now, least)
                {
                    count += 1;
                    if count >= few {
                        return false;
                    }
                }
            }
        }
        true
    };
    (-SWAY..=SWAY).any(|down| (-SWAY..=SWAY).any(|across| fits(across, down)))
}

/// Whether a shade is between a pixel and the ones beside it, as when something
/// moved by a part of a pixel.
fn between(a: &Gray, x: isize, y: isize, shade: u8, least: u8) -> bool {
    let Some(here) = a.at(x, y) else {
        return true;
    };
    [(-1, 0), (1, 0), (0, -1), (0, 1)]
        .into_iter()
        .filter_map(|(across, down)| a.at(x + across, y + down))
        .any(|beside| {
            // Only a part of the way: whole pixels are for the sway itself.
            let half = here.midpoint(beside);
            shade.abs_diff(half) <= least
        })
}

#[derive(Clone)]
struct Cell {
    /// The last times that it moved, the latest at the end.
    moved: Vec<Instant>,
    /// Its look was already told apart from the ones before.
    settled: bool,
    looks: Vec<Vec<u8>>,
    current: usize,
    returns: Vec<Instant>,
}

impl Cell {
    fn moves(&mut self, now: Instant) {
        if self.moved.len() == MOVES {
            self.moved.remove(0);
        }
        self.moved.push(now);
        self.settled = false;
    }

    fn animated(&self, now: Instant) -> bool {
        self.moved.len() == MOVES && now.saturating_duration_since(self.moved[0]) < RECENT
    }

    fn still(&self, now: Instant, animated: bool) -> bool {
        let needed = if animated { REST } else { STILL };
        self.moved
            .last()
            .is_none_or(|moved| now.saturating_duration_since(*moved) >= needed)
    }

    /// It came to rest: is this a look that it had before?
    fn rest(&mut self, look: Vec<u8>, now: Instant) {
        let same = |other: &Vec<u8>| {
            let differ = other
                .iter()
                .zip(&look)
                .filter(|(a, b)| a.abs_diff(**b) > Sensitivity::Normal.needs().0);
            differ.count() < Sensitivity::Normal.needs().1
        };
        match self.looks.iter().position(same) {
            Some(known) if known != self.current => {
                self.current = known;
                self.returns.push(now);
            }
            Some(_) => {}
            None => {
                if self.looks.len() == LOOKS {
                    let oldest = usize::from(self.current == 0);
                    self.looks.remove(oldest);
                }
                self.looks.push(look);
                self.current = self.looks.len() - 1;
            }
        }
        self.returns
            .retain(|back| now.saturating_duration_since(*back) < LOOP);
    }

    fn loops(&self) -> bool {
        self.returns.len() >= RETURNS
    }
}

/// x, y, width and height, in pixels of the reduced picture.
pub type Area = [usize; 4];

/// What an assistant has seen of a window or a monitor, and how it moves.
#[derive(Default)]
pub struct View {
    /// The picture that it was given last.
    told: Option<Gray>,
    last: Option<Gray>,
    cells: Vec<Cell>,
    /// What each pixel has been, where the picture is animated.
    low: Vec<u8>,
    high: Vec<u8>,
    /// The same, since a new scene seems to have begun.
    scene: Option<(Instant, Vec<u8>, Vec<u8>)>,
    news: Option<Instant>,
    /// When it was looked at for the first time.
    since: Option<Instant>,
}

impl View {
    pub fn known(&self) -> bool {
        self.told.is_some()
    }

    /// The picture that was given last.
    pub fn told(&self) -> Option<&Gray> {
        self.told.as_ref()
    }

    /// The assistant gets this picture.
    pub fn tell(&mut self, picture: Gray) {
        let fits = |other: &Gray| (other.width, other.height) == (picture.width, picture.height);
        if !self.told.as_ref().is_some_and(fits) {
            self.cells = (0..picture.columns() * picture.rows())
                .map(|cell| Cell {
                    moved: Vec::new(),
                    settled: true,
                    looks: vec![picture.look(cell)],
                    current: 0,
                    returns: Vec::new(),
                })
                .collect();
            self.low.clone_from(&picture.pixels);
            self.high.clone_from(&picture.pixels);
        } else if let Some((_, low, high)) = self.scene.take() {
            self.low = low;
            self.high = high;
        } else {
            for (cell, known) in self.cells.iter().enumerate() {
                if known.settled && !known.loops() {
                    for (x, y) in picture.cell(cell) {
                        let at = y * picture.width + x;
                        self.low[at] = picture.pixels[at];
                        self.high[at] = picture.pixels[at];
                    }
                }
            }
        }
        self.scene = None;
        self.news = None;
        self.last = Some(picture.clone());
        self.told = Some(picture);
    }

    /// The picture as it is now.
    pub fn see(&mut self, picture: Gray, now: Instant) {
        let Some(last) = &self.last else {
            return;
        };
        if (last.width, last.height) != (picture.width, picture.height) {
            self.last = Some(picture);
            return;
        }
        self.since.get_or_insert(now);
        // Less than what counts as new, to know well what is animated.
        let (least, few) = Sensitivity::High.needs();
        let moved: Vec<Difference> = (0..self.cells.len())
            .map(|index| difference(last, &picture, index, least))
            .collect();
        let whole: Vec<bool> = moved
            .iter()
            .map(|moved| moved.count >= few && !moved.thin())
            .collect();
        // A line that moves alone is a caret, and beside something it is its edge.
        let whole = beside(&whole, picture.columns());
        let (low, high) = match &mut self.scene {
            Some((_, low, high)) => (low, high),
            None => (&mut self.low, &mut self.high),
        };
        for (index, cell) in self.cells.iter_mut().enumerate() {
            if whole[index] && moved[index].count >= few {
                cell.moves(now);
                // What it left is what it usually shows. What it shows now may
                // be new, and is not learned while it stays.
                for (x, y) in last.cell(index) {
                    let at = y * last.width + x;
                    low[at] = low[at].min(last.pixels[at]);
                    high[at] = high[at].max(last.pixels[at]);
                }
            }
        }
        self.last = Some(picture);
    }

    /// What is new for the assistant, once there is something and it is still.
    /// With `hurry`, what there is now, still or not.
    pub fn news(
        &mut self,
        sensitivity: Sensitivity,
        hurry: bool,
        now: Instant,
    ) -> Option<Vec<Area>> {
        let (told, last) = (self.told.as_ref()?, self.last.as_ref()?);
        if (told.width, told.height) != (last.width, last.height) {
            return Some(vec![[0, 0, last.width, last.height]]);
        }
        let columns = told.columns();
        let moving: Vec<bool> = self.cells.iter().map(|cell| cell.animated(now)).collect();
        // Also beside one, because the edge of an animation moves less often.
        let animated = beside(&moving, columns);
        for (index, cell) in self.cells.iter_mut().enumerate() {
            if !cell.settled && cell.still(now, animated[index]) {
                cell.settled = true;
                cell.rest(last.look(index), now);
            }
        }
        let (least, few) = sensitivity.needs();
        let differs: Vec<Difference> = (0..self.cells.len())
            .map(|index| {
                if self.cells[index].loops() && sensitivity != Sensitivity::High {
                    return NONE;
                }
                match sensitivity {
                    Sensitivity::Low => edges(told, last, index, least),
                    _ => difference(told, last, index, least),
                }
            })
            .collect();
        // A letter may be in up to four cells.
        let enough = |index: usize| {
            let (x, y) = (index % columns, index / columns);
            let near = |across: isize, down: isize| {
                let (x, y) = (x.checked_add_signed(across), y.checked_add_signed(down));
                x.zip(y)
                    .filter(|(x, _)| *x < columns)
                    .and_then(|(x, y)| differs.get(y * columns + x))
                    .copied()
                    .unwrap_or(NONE)
            };
            [(-1, -1), (0, -1), (-1, 0), (0, 0)]
                .into_iter()
                .any(|(left, top)| {
                    let block = near(left, top)
                        .with(near(left + 1, top))
                        .with(near(left, top + 1))
                        .with(near(left + 1, top + 1));
                    block.count >= few && (sensitivity == Sensitivity::High || !block.thin())
                })
        };
        let new: Vec<usize> = (0..self.cells.len())
            .filter(|index| differs[*index].count > 0 && enough(*index))
            .collect();
        let strict = sensitivity == Sensitivity::High;
        let cells = &self.cells;
        let quiet = |index: usize| hurry || cells[index].settled;
        let real =
            |index: &usize| strict || !swayed(told, last, *index, (least, few.min(6)), quiet);
        if hurry {
            let new: Vec<usize> = new.into_iter().filter(real).collect();
            return (!new.is_empty()).then(|| places(&new, last));
        }
        let beyond = |index: &usize| {
            let (mut out, mut all) = (0, 0);
            for (x, y) in last.cell(*index) {
                let at = y * last.width + x;
                let shade = last.pixels[at];
                all += 1;
                out += usize::from(
                    shade < self.low[at].saturating_sub(BEYOND)
                        || shade > self.high[at].saturating_add(BEYOND),
                );
            }
            (out, all)
        };
        let (still, moving): (Vec<usize>, Vec<usize>) = new
            .into_iter()
            .partition(|index| self.cells[*index].settled);
        let still: Vec<usize> = still
            .into_iter()
            .filter(|index| !animated[*index] || beyond(index).0 >= few)
            .filter(real)
            .collect();
        let learning = self.cells.iter().any(|cell| cell.moved.len() > 1)
            && self
                .since
                .is_some_and(|since| now.saturating_duration_since(since) < LEARN);

        // A new scene in motion, which would never be still.
        let far = |index: &&usize| {
            let (out, all) = beyond(index);
            out * 5 > all
        };
        let far = moving.iter().filter(far).count() + still.len();
        let scene = far * 100 >= self.cells.len() * SCENE;
        if scene && self.scene.is_none() {
            self.scene = Some((now, last.pixels.clone(), last.pixels.clone()));
        }
        let lasted = |since: Instant| now.saturating_duration_since(since) >= SETTLE;
        if scene {
            if self.scene.as_ref().is_some_and(|scene| lasted(scene.0)) {
                let all: Vec<usize> = moving.into_iter().chain(still).collect();
                return Some(places(&all, last));
            }
        } else if let Some((_, low, high)) = self.scene.take() {
            // It was only a jump, such as a flash. What it showed is known now.
            for (known, seen) in self.low.iter_mut().zip(low) {
                *known = seen.min(*known);
            }
            for (known, seen) in self.high.iter_mut().zip(high) {
                *known = seen.max(*known);
            }
        }
        if still.is_empty() || learning {
            self.news = None;
            return None;
        }
        let since = *self.news.get_or_insert(now);
        // What never rests is not waited for.
        let settling = moving.iter().any(|index| !animated[*index]);
        (!settling || lasted(since)).then(|| places(&still, last))
    }
}

/// The places of cells, with those that touch together.
fn places(cells: &[usize], picture: &Gray) -> Vec<Area> {
    let columns = picture.columns();
    let mut left: std::collections::BTreeSet<usize> = cells.iter().copied().collect();
    let mut found: Vec<(usize, Area)> = Vec::new();
    while let Some(first) = left.pop_first() {
        let mut group = vec![first];
        let mut at = 0;
        while let Some(&cell) = group.get(at) {
            at += 1;
            let (x, y) = (cell % columns, cell / columns);
            // Words of a line have a little space between them.
            for down in y.saturating_sub(1)..=y + 1 {
                for across in x.saturating_sub(2)..=(x + 2).min(columns - 1) {
                    if left.remove(&(down * columns + across)) {
                        group.push(down * columns + across);
                    }
                }
            }
        }
        let across = group.iter().map(|cell| cell % columns);
        let down = group.iter().map(|cell| cell / columns);
        let (x, y) = (
            across.clone().min().unwrap_or(0) * CELL,
            down.clone().min().unwrap_or(0) * CELL,
        );
        let right = ((across.max().unwrap_or(0) + 1) * CELL).min(picture.width);
        let bottom = ((down.max().unwrap_or(0) + 1) * CELL).min(picture.height);
        found.push((group.len(), [x, y, right - x, bottom - y]));
    }
    found.sort_by_key(|(size, _)| std::cmp::Reverse(*size));
    found.into_iter().take(TOLD).map(|(_, area)| area).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: usize = 320;
    const HEIGHT: usize = 160;
    /// Time between two pictures.
    const STEP: u64 = 125;
    /// Digits of 5 by 7 pixels, a row in each number.
    const DIGITS: [[u8; 7]; 10] = [
        [14, 17, 19, 21, 25, 17, 14],
        [4, 12, 4, 4, 4, 4, 14],
        [14, 17, 1, 2, 4, 8, 31],
        [31, 2, 4, 2, 1, 17, 14],
        [2, 6, 10, 18, 31, 2, 2],
        [31, 16, 30, 1, 1, 17, 14],
        [6, 8, 16, 30, 17, 17, 14],
        [31, 1, 2, 4, 8, 8, 8],
        [14, 17, 17, 14, 17, 17, 14],
        [14, 17, 17, 15, 1, 2, 12],
    ];

    fn blank(shade: u8) -> Gray {
        Gray {
            width: WIDTH,
            height: HEIGHT,
            pixels: vec![shade; WIDTH * HEIGHT],
        }
    }

    fn block(on: &mut Gray, [x, y, width, height]: Area, shade: u8) {
        for row in y..(y + height).min(on.height) {
            for column in x..(x + width).min(on.width) {
                on.pixels[row * on.width + column] = shade;
            }
        }
    }

    fn write(on: &mut Gray, x: usize, y: usize, number: usize) {
        for (index, digit) in number.to_string().bytes().enumerate() {
            for (row, bits) in DIGITS[usize::from(digit - b'0')].iter().enumerate() {
                for column in 0..5 {
                    if bits >> (4 - column) & 1 == 1 {
                        block(on, [x + index * 6 + column, y + row, 1, 1], 220);
                    }
                }
            }
        }
    }

    /// Something with details, whose place may be a part of a pixel.
    fn figure(on: &mut Gray, x: usize, y: f64) {
        let shade = |row: f64, column: usize| {
            if !(0.0..60.0).contains(&row) {
                return 30.0;
            }
            60.0 + 120.0 * f64::from((row / 9.0) as i32 % 2) + (column / 6 % 2 * 30) as f64
        };
        for row in 30..120 {
            for column in 0..30 {
                let inside = row as f64 - 20.0 - y;
                let part = inside - inside.floor();
                let (one, next) = (
                    shade(inside.floor(), column),
                    shade(inside.floor() + 1.0, column),
                );
                let mixed = one * (1.0 - part) + next * part;
                block(on, [x + column, row, 1, 1], mixed as u8);
            }
        }
    }

    /// A shade that changes all the time, without repeating soon.
    fn noise(x: usize, y: usize, time: usize) -> u8 {
        let mixed = (x / 4 * 7919 + y / 4 * 104_729 + time * 1_299_709) as u64;
        (mixed.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 58) as u8 * 2
    }

    fn water(on: &mut Gray, [x, y, width, height]: Area, time: usize, base: u8) {
        for row in y..y + height {
            for column in x..x + width {
                block(on, [column, row, 1, 1], base + noise(column, row, time));
            }
        }
    }

    /// The step at which something new is told, of pictures made by `draw`.
    fn first(
        view: &mut View,
        from: usize,
        to: usize,
        start: Instant,
        draw: impl Fn(usize) -> Gray,
    ) -> Option<(usize, Vec<Area>)> {
        (from..to).find_map(|step| {
            let now = start + Duration::from_millis(step as u64 * STEP);
            view.see(draw(step), now);
            let news = view.news(Sensitivity::Normal, false, now)?;
            view.tell(draw(step));
            Some((step, news))
        })
    }

    fn quiet(steps: usize, draw: impl Fn(usize) -> Gray) {
        let mut view = View::default();
        view.tell(draw(0));
        let told = first(&mut view, 1, steps, Instant::now(), draw);
        assert!(told.is_none(), "{told:?}");
    }

    #[test]
    fn every_digit_that_changes_is_told() {
        for before in 0..10 {
            for after in (0..10).filter(|after| *after != before) {
                // Also between two cells.
                for x in [20, 29] {
                    let draw = |step: usize| {
                        let mut picture = blank(30);
                        write(&mut picture, x, 45, if step < 4 { before } else { after });
                        picture
                    };
                    let mut view = View::default();
                    view.tell(draw(0));
                    let told = first(&mut view, 1, 12, Instant::now(), draw);
                    let (step, areas) = told.unwrap_or_else(|| panic!("{before} to {after}"));
                    assert!((4..8).contains(&step), "{step}");
                    assert_eq!(areas.len(), 1);
                }
            }
        }
    }

    #[test]
    fn a_caret_noise_and_nothing_are_not_told() {
        quiet(60, |_| blank(30));
        quiet(60, |step| {
            let mut picture = blank(30);
            write(&mut picture, 20, 45, 128);
            if step / 4 % 2 == 0 {
                block(&mut picture, [40, 42, 2, 14], 230);
            }
            picture
        });
        quiet(60, |step| {
            let mut picture = blank(30);
            for (at, pixel) in picture.pixels.iter_mut().enumerate() {
                *pixel += noise(at % WIDTH, at / WIDTH, step) / 8;
            }
            picture
        });
    }

    #[test]
    fn breathing_and_water_are_not_told_but_a_text_beside_them_is() {
        let draw = |step: usize, number: usize| {
            let mut picture = blank(30);
            // It breathes by three pixels, with a pause at both ends.
            let phase = (step as f64 * 0.35).sin().clamp(-0.8, 0.8) / 0.8;
            figure(&mut picture, 60, 20.0 + 1.5 * phase);
            water(&mut picture, [200, 80, 60, 60], step, 60);
            write(&mut picture, 20, 10, number);
            picture
        };
        quiet(200, |step| draw(step, 100));
        let mut view = View::default();
        view.tell(draw(0, 100));
        let told = first(&mut view, 1, 100, Instant::now(), |step| {
            draw(step, if step < 50 { 100 } else { 101 })
        });
        let (step, areas) = told.unwrap();
        assert!((50..55).contains(&step), "{step}");
        assert!(areas.iter().any(|area| area[0] < 48 && area[1] < 32));
        assert!(areas.iter().all(|area| area[0] < 48), "{areas:?}");
    }

    #[test]
    fn slow_breathing_is_not_told_wherever_it_starts() {
        for start in 0..12 {
            quiet(150, |step| {
                let mut picture = blank(30);
                // 3.8 seconds for each breath, and a rest at both ends.
                let phase = ((step + start * 3) as f64 * 0.207).sin();
                figure(&mut picture, 60, 20.0 + 3.0 * phase.clamp(-0.9, 0.9) / 0.9);
                picture
            });
        }
    }

    #[test]
    fn a_menu_over_water_is_told_soon() {
        let draw = |step: usize| {
            let mut picture = blank(30);
            water(&mut picture, [94, 20, 200, 120], step, 60);
            if step >= 40 {
                block(&mut picture, [120, 40, 90, 60], 240);
                write(&mut picture, 130, 50, 12);
            }
            picture
        };
        let mut view = View::default();
        view.tell(draw(0));
        let (step, areas) = first(&mut view, 1, 80, Instant::now(), draw).unwrap();
        assert!((40..47).contains(&step), "{step}");
        assert!(areas[0][2] >= 80, "{areas:?}");
    }

    #[test]
    fn slow_water_is_soon_not_told() {
        for (slow, most) in [(1, 0), (2, 0), (3, 2), (4, 3)] {
            let draw = |step: usize| {
                let mut picture = blank(30);
                water(&mut picture, [94, 20, 200, 120], step / slow, 60);
                picture
            };
            let (mut view, start) = (View::default(), Instant::now());
            view.tell(draw(0));
            let (mut from, mut times) = (1, 0);
            while let Some((step, _)) = first(&mut view, from, 200, start, draw) {
                from = step + 1;
                times += 1;
            }
            assert!(times <= most, "{slow}: {times}");
        }
    }

    #[test]
    fn a_window_is_told_once_and_again_when_it_closes() {
        let draw = |step: usize| {
            let mut picture = blank(30);
            if (5..20).contains(&step) {
                block(&mut picture, [100, 40, 120, 80], 200);
            }
            picture
        };
        let (mut view, start) = (View::default(), Instant::now());
        view.tell(draw(0));
        let (opened, areas) = first(&mut view, 1, 40, start, draw).unwrap();
        assert!((5..9).contains(&opened));
        assert_eq!(areas, [[96, 32, 128, 96]]);
        let (closed, _) = first(&mut view, opened + 1, 40, start, draw).unwrap();
        assert!((20..24).contains(&closed));
        assert!(first(&mut view, closed + 1, 40, start, draw).is_none());
    }

    #[test]
    fn a_new_scene_in_motion_is_told_once() {
        let draw = |step: usize| {
            let mut picture = blank(0);
            let base = if step < 40 { 10 } else { 120 };
            water(&mut picture, [0, 0, WIDTH, HEIGHT], step, base);
            picture
        };
        let (mut view, start) = (View::default(), Instant::now());
        view.tell(draw(0));
        // It may take one picture to learn that all of it moves.
        let mut from = 1;
        while let Some((step, _)) = first(&mut view, from, 40, start, draw) {
            assert!(step < 12, "{step}");
            from = step + 1;
        }
        let (step, _) = first(&mut view, 40, 60, start, draw).unwrap();
        assert!((44..50).contains(&step), "{step}");
        assert!(first(&mut view, step + 1, 100, start, draw).is_none());
    }

    #[test]
    fn a_loop_is_told_only_until_it_is_known() {
        let draw = |step: usize| {
            let mut picture = blank(30);
            if step / 8 % 2 == 1 {
                block(&mut picture, [100, 40, 20, 20], 200);
            }
            picture
        };
        let (mut view, start) = (View::default(), Instant::now());
        view.tell(draw(0));
        let (mut from, mut times) = (1, 0);
        while let Some((step, _)) = first(&mut view, from, 200, start, draw) {
            from = step + 1;
            times += 1;
        }
        assert!((1..=RETURNS + 1).contains(&times), "{times}");
    }

    #[test]
    fn a_hover_is_not_told_at_low_but_a_text_is() {
        let button = |hovered: bool, label: usize| {
            let mut picture = blank(30);
            if hovered {
                block(&mut picture, [40, 40, 140, 40], 150);
                block(&mut picture, [41, 41, 138, 38], 55);
            }
            write(&mut picture, 60, 52, label);
            picture
        };
        let look = |sensitivity, now: Gray| {
            let mut view = View::default();
            view.tell(button(false, 100));
            view.see(now, Instant::now());
            view.news(sensitivity, true, Instant::now())
        };
        assert!(look(Sensitivity::Normal, button(true, 100)).is_some());
        assert!(look(Sensitivity::Low, button(true, 100)).is_none());
        let mut message = button(false, 100);
        write(&mut message, 60, 100, 4071);
        assert!(look(Sensitivity::Low, message).is_some());
    }

    #[test]
    fn a_hurry_does_not_wait_and_sensitivity_counts() {
        let mut now = blank(30);
        block(&mut now, [40, 42, 2, 14], 230);
        let look = |sensitivity| {
            let mut view = View::default();
            view.tell(blank(30));
            view.see(now.clone(), Instant::now());
            view.news(sensitivity, true, Instant::now())
        };
        assert!(look(Sensitivity::High).is_some());
        assert!(look(Sensitivity::Normal).is_none());
        assert_eq!(Sensitivity::named(None), Some(Sensitivity::Normal));
        assert!(Sensitivity::named(Some("some")).is_none());
        let mut view = View::default();
        assert!(!view.known());
        view.tell(blank(30));
        view.see(Gray::from_rgba(&[255; 16], 2, 2), Instant::now());
        let resized = view.news(Sensitivity::Normal, false, Instant::now());
        assert_eq!(resized.unwrap(), [[0, 0, 2, 2]]);
    }
}
