//! Which frame is shown when. Real frames are held back for as long as making
//! the ones before them takes, so that all of them come out evenly.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// Without a frame for this long the game stopped, and nothing is made across
/// the gap.
const PAUSE: Duration = Duration::from_millis(200);
/// Spare time for a frame to be made in, over what they usually take.
const MARGIN: Duration = Duration::from_millis(2);
/// Frames made between two real ones, at most.
pub const MOST: usize = 6;
/// The rate a game without a limit is taken to have until it is measured.
const UNKNOWN: f64 = 60.0;
/// Places for the frames that are made and not yet shown. Each frame of the queue
/// takes one more.
pub fn outputs(queue: usize) -> usize {
    10 + queue
}
/// How late a frame may be and still be waited for, on fast outputs.
const LATE: Duration = Duration::from_millis(4);
/// How long until more frames are tried again after the card could not keep up.
const PATIENCE: Duration = Duration::from_secs(10);
const MOST_PATIENCE: Duration = Duration::from_secs(80);
/// Places for real frames: shown, shown before, last, two in the card, one to
/// come, and those of the queue, which may all be real.
pub fn inputs(queue: usize) -> usize {
    6 + queue
}
/// A frame this near a real one is that one.
const SAME: f64 = 0.06;
/// Results looked at to tell whether the card keeps up.
const RECENT: usize = 40;
/// How long only real frames are shown after it does not.
const REST: Duration = Duration::from_secs(4);
/// Rests after which it is given up.
const RESTS: u32 = 3;
/// Working this long without a rest forgets the ones before.
const RECOVERED: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    /// So many frames shown for each real one.
    Fixed(u32),
    /// As many as it takes to reach the output rate.
    Adaptive,
}

/// Frames per second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rates {
    pub mode: Mode,
    /// The most frames of the game that are used. It may draw more: what is
    /// left out makes those used more recent.
    pub real: f64,
    pub output: f64,
}

impl Rates {
    /// Without a limit for the game, `limit` is infinite, and so is the output
    /// when nothing else holds it. `refresh` is that of the monitor when the output must not go over it.
    pub fn new(mode: Mode, limit: f64, target: f64, refresh: Option<f64>) -> Self {
        let most = refresh.unwrap_or(f64::INFINITY);
        match mode {
            Mode::Fixed(times) => {
                let times = f64::from(times);
                let output = (limit * times).min(most);
                Self {
                    mode,
                    real: output / times,
                    output,
                }
            }
            Mode::Adaptive => {
                let output = target.min(most);
                Self {
                    mode,
                    real: limit.min(output),
                    output,
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Picture {
    /// The place in memory of a frame of the game, and of one that was made.
    Real(usize),
    Made(usize),
}

/// A frame to be made, `at` 1/256 of the way between two real ones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Order {
    pub id: u64,
    pub previous: usize,
    pub next: usize,
    pub output: usize,
    pub at: u32,
    /// The same two real frames as the order before.
    pub again: bool,
}

/// An order given to the card, the `nth` for the same pair of real frames.
struct Asked {
    order: Order,
    at: Instant,
    nth: u32,
}

struct Item {
    picture: Picture,
    due: Instant,
    /// The order it waits for.
    waiting: Option<u64>,
}

pub struct Timeline {
    rates: Rates,
    /// Shown frames that everything waits for besides.
    held_back: u32,
    outputs: usize,
    queue: VecDeque<Item>,
    shown: Option<Picture>,
    /// What was shown before, which the card may still be reading.
    before: Option<Picture>,
    /// The last real frame and its time, without the jitter of its arrival.
    last: Option<(usize, Instant)>,
    arrived: Instant,
    interval: Duration,
    /// From asking for the first frame of an interval until it is there, which
    /// includes waiting for the game to leave the card.
    cost: Duration,
    /// What the card works for the first frame of an interval and for each of
    /// the others.
    work: [Duration; 2],
    /// Frames made in an interval, at most: less when the card is late.
    most: usize,
    /// How many the last interval had.
    asked: usize,
    lowered: Instant,
    patience: Duration,
    /// Nothing is made while the generator changes its settings.
    held: bool,
    orders: Vec<Asked>,
    next_id: u64,
    /// The next moment of the output, in adaptive mode.
    tick: Option<Instant>,
    results: VecDeque<bool>,
    resting: Option<Instant>,
    rests: u32,
    rested: Instant,
    /// Frames dropped since the last time it was asked.
    late: u32,
    /// From the arrival of the last real frame to its turn on the screen.
    delay: Duration,
}

impl Timeline {
    pub fn new(rates: Rates, queue: usize, now: Instant) -> Self {
        Self {
            rates,
            held_back: queue as u32,
            outputs: outputs(queue),
            queue: VecDeque::new(),
            shown: None,
            before: None,
            last: None,
            arrived: now,
            interval: Duration::from_secs_f64(1.0 / rates.real.min(UNKNOWN)),
            cost: Duration::from_millis(8),
            work: [Duration::from_millis(4); 2],
            most: MOST,
            asked: 0,
            lowered: now,
            patience: PATIENCE,
            held: false,
            orders: Vec::new(),
            next_id: 0,
            tick: None,
            results: VecDeque::new(),
            resting: None,
            rests: 0,
            rested: now,
            late: 0,
            delay: Duration::ZERO,
        }
    }

    /// Frames that were not there at their time, since the last call.
    pub fn take_late(&mut self) -> u32 {
        std::mem::take(&mut self.late)
    }

    /// How long the last real frame waits for its turn.
    pub fn delay(&self) -> Duration {
        self.delay
    }

    /// Time between two pictures on the screen.
    pub fn step(&self) -> Duration {
        let least = Duration::from_secs_f64(1.0 / self.rates.output);
        match self.rates.mode {
            Mode::Fixed(times) => least.max(self.interval / times),
            Mode::Adaptive => least,
        }
    }

    /// Other settings, for the same game. Nothing is made until `resume`.
    pub fn retune(&mut self, rates: Rates, now: Instant) {
        self.rates = rates;
        self.tick = None;
        self.most = MOST;
        self.lowered = now;
        self.patience = PATIENCE;
        self.resting = None;
        self.rests = 0;
        self.held = true;
    }

    pub fn resume(&mut self) {
        self.held = false;
        self.results.clear();
    }

    /// The card could not keep up again and again.
    pub fn hopeless(&self) -> bool {
        self.rests >= RESTS
    }

    fn uses(&self, picture: Picture) -> bool {
        self.shown == Some(picture)
            || self.before == Some(picture)
            || self.queue.iter().any(|item| item.picture == picture)
            || self.orders.iter().any(|Asked { order, .. }| match picture {
                Picture::Real(slot) => order.previous == slot || order.next == slot,
                Picture::Made(slot) => order.output == slot,
            })
    }

    /// A place for a new real frame, among `inputs`.
    pub fn free_input(&self, inputs: usize) -> Option<usize> {
        (0..inputs).find(|&slot| {
            self.last.is_none_or(|(last, _)| last != slot) && !self.uses(Picture::Real(slot))
        })
    }

    /// A frame of the game arrived. Returns the frames to make.
    pub fn arrive(&mut self, slot: usize, now: Instant) -> Vec<Order> {
        let gap = now.saturating_duration_since(self.arrived);
        self.arrived = now;
        if self.resting.is_some_and(|until| now >= until) {
            self.resting = None;
            self.rested = now;
        }
        if self.rests > 0 && self.resting.is_none() && now - self.rested >= RECOVERED {
            self.rests = 0;
        }
        let Some((previous, before)) = self.last.filter(|_| gap < PAUSE) else {
            self.queue.clear();
            self.tick = None;
            self.last = Some((slot, now));
            self.delay = Duration::ZERO;
            self.push(Picture::Real(slot), now, None);
            return Vec::new();
        };
        self.interval = self.interval.mul_f64(0.9) + gap.mul_f64(0.1);
        let expected = before + self.interval;
        // Follows the game slowly, so the jitter of one frame does not show.
        let time = if now > expected {
            let late = now - expected;
            if late > self.interval / 2 {
                now
            } else {
                expected + late.mul_f64(0.15)
            }
        } else {
            let early = expected - now;
            if early > self.interval / 2 {
                now
            } else {
                expected - early.mul_f64(0.15)
            }
        }
        .max(before + Duration::from_millis(1));
        self.last = Some((slot, time));
        if self.most < MOST && now - self.lowered >= self.patience {
            self.most += 1;
            self.lowered = now;
        }
        if self.resting.is_some() || self.held {
            self.queue.clear();
            self.delay = Duration::ZERO;
            self.push(Picture::Real(slot), now, None);
            return Vec::new();
        }

        // More work would only pile up on a card that is behind. What waits in the
        // queue gives it that much more time.
        let spare = self.step() * self.held_back;
        let patience = gap / 2 + spare;
        let behind =
            !self.orders.is_empty() && self.orders.iter().all(|asked| now - asked.at >= patience);
        if behind {
            self.result(false, now);
        }
        let cost = (self.cost + MARGIN).min(self.interval);
        let length = time - before;
        let room = if behind { 0 } else { self.affordable() };
        // Where between the two real frames each one goes, and whether the real
        // one comes after them.
        let mut places: Vec<f64> = Vec::new();
        let mut real = true;
        let delay = match self.rates.mode {
            Mode::Fixed(times) => {
                places.extend((1..times).map(|nth| f64::from(nth) / f64::from(times)));
                self.interval - self.interval / times + cost
            }
            Mode::Adaptive => {
                let step = Duration::from_secs_f64(1.0 / self.rates.output);
                let mut tick = self
                    .tick
                    .filter(|&tick| tick > before && tick <= before + step + step)
                    .unwrap_or(before + step);
                real = false;
                // One that comes just after the real frame is that frame too. The
                // next interval would take it as shown, and nobody would show it.
                while tick <= time + length.mul_f64(SAME) {
                    let at = (tick - before).as_secs_f64() / length.as_secs_f64();
                    if at > 1.0 - SAME {
                        real = true;
                    } else if at > SAME {
                        places.push(at);
                    }
                    tick += step;
                }
                self.tick = Some(tick);
                self.interval + cost
            }
        };
        let delay = delay + spare;
        self.delay = (time + delay).saturating_duration_since(now);
        if places.len() > room {
            // As many as there can be, evenly, instead of a hole at the end.
            places = (1..=room)
                .map(|nth| nth as f64 / (room + 1) as f64)
                .collect();
            real = true;
            self.tick = None;
        }
        let mut orders = Vec::new();
        for place in places {
            let at = ((place * 256.0).round() as u32).clamp(1, 255);
            let nth = orders.len() as u32 + 1;
            let due = before + length.mul_f64(place) + delay;
            orders.extend(self.order((previous, slot), at, nth, due, now));
        }
        if !behind {
            self.asked = orders.len();
        }
        // Nothing made and nothing on the tick: the real one stands in.
        if real || orders.is_empty() {
            self.push(Picture::Real(slot), time + delay, None);
        }
        orders
    }

    /// How many frames can be made in the time between two real ones. Never
    /// none: what the card does is only known by asking.
    fn affordable(&self) -> usize {
        let [first, next] = self.work.map(|work| work.as_secs_f64());
        // The others skip the search, so they never cost more than the first. An
        // old measure would otherwise stay for as long as only one is asked for.
        let next = next.min(first);
        let time = self.interval.as_secs_f64() * 0.8;
        let others = ((time - first).max(0.0) / next.max(0.000_25)) as usize;
        let free = (0..self.outputs)
            .filter(|&slot| !self.uses(Picture::Made(slot)))
            .count();
        (1 + others).min(self.most).min(free)
    }

    fn order(
        &mut self,
        (previous, next): (usize, usize),
        at: u32,
        nth: u32,
        due: Instant,
        now: Instant,
    ) -> Option<Order> {
        let output = (0..self.outputs).find(|&slot| !self.uses(Picture::Made(slot)))?;
        self.next_id += 1;
        let order = Order {
            id: self.next_id,
            previous,
            next,
            output,
            at,
            again: nth > 1,
        };
        self.orders.push(Asked {
            order,
            at: now,
            nth,
        });
        self.push(Picture::Made(output), due, Some(order.id));
        Some(order)
    }

    fn push(&mut self, picture: Picture, due: Instant, waiting: Option<u64>) {
        self.queue.push_back(Item {
            picture,
            due,
            waiting,
        });
    }

    /// An order is complete, after the card worked on it for so long.
    pub fn made(&mut self, id: u64, work: Duration, now: Instant) {
        let Some(index) = self.orders.iter().position(|asked| asked.order.id == id) else {
            return;
        };
        let asked = self.orders.remove(index);
        let follow = |kept: Duration, new: Duration| {
            if new > kept {
                kept.mul_f64(0.5) + new.mul_f64(0.5)
            } else {
                kept.mul_f64(0.95) + new.mul_f64(0.05)
            }
        };
        let kind = usize::from(asked.nth > 1);
        // One slow frame, as the first one is, says little about the next ones.
        self.work[kind] = self.work[kind].mul_f64(0.9) + work.mul_f64(0.1);
        if asked.nth == 1 {
            self.cost = follow(self.cost, now.saturating_duration_since(asked.at));
        }
        if let Some(item) = self.queue.iter_mut().find(|item| item.waiting == Some(id)) {
            item.waiting = None;
        }
    }

    /// The frame for what the monitor shows at `horizon`, when it takes a
    /// picture every `refresh`, and whether it is another one.
    pub fn choose(
        &mut self,
        now: Instant,
        horizon: Instant,
        refresh: Duration,
    ) -> (Option<Picture>, bool) {
        let mut changed = false;
        while let Some(item) = self.queue.front() {
            // One step for each refresh. More only when it is behind, or a
            // small jitter would skip a frame and then repeat another.
            let limit = if changed {
                horizon - refresh.mul_f64(0.75)
            } else {
                horizon
            };
            if item.due > limit {
                break;
            }
            if item.waiting.is_some() {
                // Still being made. The one before stays a little longer.
                if item.due + (refresh / 2).max(LATE) > horizon {
                    break;
                }
                self.queue.pop_front();
                self.late += 1;
                self.result(false, now);
                continue;
            }
            let picture = item.picture;
            self.queue.pop_front();
            if matches!(picture, Picture::Made(_)) {
                self.result(true, now);
            }
            if self.shown != Some(picture) {
                self.before = self.shown.replace(picture);
                changed = true;
            }
        }
        (self.shown, changed)
    }

    fn result(&mut self, in_time: bool, now: Instant) {
        self.results.push_back(in_time);
        if self.results.len() < RECENT {
            return;
        }
        let late = self.results.iter().filter(|&&in_time| !in_time).count();
        self.results.pop_front();
        if late * 3 > RECENT && self.resting.is_none() {
            self.results.clear();
            // Fewer frames first; none only when a single one is too much.
            if self.most > 1 && self.asked > 1 {
                // Tried again too soon, if it was raised just before.
                self.patience = (self.patience * 2).min(MOST_PATIENCE);
                self.most = self.asked - 1;
                self.lowered = now;
            } else {
                self.resting = Some(now + REST);
                self.rests += 1;
            }
        }
    }

    /// When there will be something else to show.
    pub fn next_due(&self) -> Option<Instant> {
        self.queue.front().map(|item| item.due)
    }
}

/// Lets something through at a steady rate, to hold the game to its limit.
pub struct Gate {
    period: Duration,
    next: Instant,
}

impl Gate {
    pub fn new(rate: f64, now: Instant) -> Self {
        Self {
            period: Duration::from_secs_f64(1.0 / rate),
            next: now,
        }
    }

    /// Takes a turn if it comes about now.
    pub fn pass(&mut self, now: Instant) -> bool {
        if now + self.period / 4 < self.next {
            return false;
        }
        if now > self.next + self.period / 2 {
            self.next = now;
        }
        self.next += self.period;
        true
    }
}

/// Frames per second over the last second.
#[derive(Default)]
pub struct Meter(VecDeque<Instant>);

impl Meter {
    pub fn add(&mut self, now: Instant) {
        self.0.push_back(now);
        self.trim(now);
    }

    fn trim(&mut self, now: Instant) {
        while self
            .0
            .front()
            .is_some_and(|&first| now.saturating_duration_since(first) > Duration::from_secs(1))
        {
            self.0.pop_front();
        }
    }

    pub fn rate(&mut self, now: Instant) -> u32 {
        self.trim(now);
        match (self.0.front(), self.0.back()) {
            (Some(&first), Some(&last)) if last > first => {
                ((self.0.len() - 1) as f64 / (last - first).as_secs_f64()).round() as u32
            }
            _ => self.0.len() as u32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HZ: Duration = Duration::from_micros(16_667);

    /// Plays a game at `real` frames per second with some jitter, and a card
    /// that takes `cost`. Returns what each refresh showed.
    fn play(
        rates: Rates,
        real: f64,
        cost: Duration,
        refresh: Duration,
        seconds: f64,
    ) -> (Vec<Option<Picture>>, Timeline) {
        play_queued(rates, real, |_| cost, refresh, seconds, 0)
    }

    /// The same with a queue, and a cost for each real frame.
    fn play_queued(
        rates: Rates,
        real: f64,
        cost: impl Fn(usize) -> Duration,
        refresh: Duration,
        seconds: f64,
        queue: usize,
    ) -> (Vec<Option<Picture>>, Timeline) {
        let start = Instant::now();
        let mut line = Timeline::new(rates, queue, start);
        let mut done: VecDeque<(Instant, u64)> = VecDeque::new();
        let mut shown = Vec::new();
        let step = Duration::from_micros(500);
        let (mut arrival, mut vblank, mut count) = (start, start, 0);
        let mut now = start;
        while now < start + Duration::from_secs_f64(seconds) {
            while done.front().is_some_and(|(at, _)| *at <= now) {
                let (at, id) = done.pop_front().unwrap();
                line.made(id, cost(0), at);
            }
            if now >= arrival {
                let slot = line.free_input(inputs(queue)).expect("a free place");
                let mut free = done.back().map_or(now, |(at, _)| (*at).max(now));
                for order in line.arrive(slot, now) {
                    free += cost(count);
                    done.push_back((free, order.id));
                }
                count += 1;
                let jitter = Duration::from_micros([0, 1500, 700, 2000, 300][count % 5]);
                arrival = start + Duration::from_secs_f64(count as f64 / real) + jitter;
            }
            if now >= vblank {
                let (picture, changed) = line.choose(now, now + refresh, refresh);
                shown.push(picture.filter(|_| changed));
                vblank += refresh;
            }
            now += step;
        }
        (shown, line)
    }

    #[test]
    fn the_monitor_limits_the_game_only_with_vsync() {
        let rates = Rates::new(Mode::Fixed(2), 60.0, 0.0, Some(60.0));
        assert_eq!((rates.real, rates.output), (30.0, 60.0));
        let rates = Rates::new(Mode::Fixed(2), 60.0, 0.0, None);
        assert_eq!((rates.real, rates.output), (60.0, 120.0));
        let rates = Rates::new(Mode::Adaptive, 45.0, 144.0, Some(60.0));
        assert_eq!((rates.real, rates.output), (45.0, 60.0));
    }

    #[test]
    fn a_game_without_a_limit_sets_the_pace() {
        let rates = Rates::new(Mode::Fixed(2), f64::INFINITY, 0.0, Some(144.0));
        assert_eq!((rates.real, rates.output), (72.0, 144.0));
        let rates = Rates::new(Mode::Adaptive, f64::INFINITY, 240.0, None);
        assert_eq!((rates.real, rates.output), (240.0, 240.0));
        let rates = Rates::new(Mode::Fixed(2), f64::INFINITY, 0.0, None);
        let refresh = Duration::from_micros(5_556);
        let (shown, line) = play(rates, 90.0, Duration::from_millis(2), refresh, 4.0);
        assert!((5_000..6_200).contains(&line.step().as_micros()));
        assert!(moved(&shown[180..]) * 10 >= (shown.len() - 180) * 9);
        assert_eq!(passed(f64::INFINITY, 90.0), 90);
    }

    #[test]
    fn doubling_alternates_real_and_made_frames_without_a_hole() {
        let rates = Rates::new(Mode::Fixed(2), 30.0, 0.0, Some(60.0));
        let (shown, _) = play(rates, 30.0, Duration::from_millis(6), HZ, 4.0);
        let steady = &shown[60..];
        let holes = steady.iter().filter(|picture| picture.is_none()).count();
        assert!(holes <= 2, "{holes} repeated of {}", steady.len());
        let made = steady
            .iter()
            .filter(|picture| matches!(picture, Some(Picture::Made(_))))
            .count();
        assert!(made * 2 >= steady.len() - 6, "{made} of {}", steady.len());
    }

    #[test]
    fn adaptive_fills_the_output_from_an_odd_rate() {
        let rates = Rates::new(Mode::Adaptive, 45.0, 60.0, Some(60.0));
        let (shown, _) = play(rates, 41.0, Duration::from_millis(4), HZ, 4.0);
        let steady = &shown[60..];
        let holes = steady.iter().filter(|picture| picture.is_none()).count();
        assert!(holes * 10 <= steady.len(), "{holes} of {}", steady.len());
    }

    #[test]
    fn adaptive_repeats_nothing_at_uneven_rates() {
        for (real, output) in [
            (30.0, 75.0),
            (30.2, 75.0),
            (29.7, 75.0),
            (30.1, 60.0),
            (29.8, 60.0),
            (40.0, 75.0),
            (41.0, 60.0),
            (45.0, 144.0),
        ] {
            let rates = Rates::new(Mode::Adaptive, real, output, None);
            let refresh = Duration::from_secs_f64(1.0 / output);
            let (shown, _) = play(rates, real, Duration::from_millis(5), refresh, 20.0);
            let steady = &shown[shown.len() / 4..];
            let repeated = steady.len() - moved(steady);
            assert!(
                repeated * 40 <= steady.len() && longest(steady) <= 2,
                "{real} to {output}: {repeated} of {}",
                steady.len()
            );
        }
    }

    fn moved(shown: &[Option<Picture>]) -> usize {
        shown.iter().filter(|picture| picture.is_some()).count()
    }

    /// The longest time that a picture stayed, in refreshes.
    fn longest(shown: &[Option<Picture>]) -> usize {
        shown
            .split(|picture| picture.is_some())
            .map(|same| same.len() + 1)
            .max()
            .unwrap_or(0)
    }

    const FAST: Duration = Duration::from_micros(4_167);

    #[test]
    fn adaptive_reaches_four_times_the_game() {
        let rates = Rates::new(Mode::Adaptive, 60.0, 240.0, None);
        let (shown, _) = play(rates, 60.0, Duration::from_micros(2_500), FAST, 4.0);
        let steady = &shown[480..];
        let moved = moved(steady);
        assert!(
            moved * 10 >= steady.len() * 9,
            "{moved} of {}",
            steady.len()
        );
    }

    #[test]
    fn a_slow_start_does_not_stop_it() {
        let start = Instant::now();
        let gap = Duration::from_micros(16_667);
        let rates = Rates::new(Mode::Adaptive, 60.0, 240.0, None);
        let mut line = Timeline::new(rates, 0, start);
        let mut last = 0;
        for frame in 0..240u32 {
            let now = start + gap * frame;
            for part in 0..4 {
                let now = now - FAST * (3 - part);
                line.choose(now, now, FAST);
            }
            let slot = line.free_input(inputs(0)).unwrap();
            let orders = line.arrive(slot, now);
            last = orders.len();
            // The first one builds the programs of the card.
            let work = Duration::from_millis(if frame < 4 { 60 } else { 2 });
            for order in orders {
                line.made(order.id, work, now + work);
            }
        }
        assert!(last >= 3, "{last}");
    }

    #[test]
    fn a_card_that_makes_some_keeps_an_even_pace() {
        let rates = Rates::new(Mode::Adaptive, 60.0, 240.0, None);
        let (shown, line) = play(rates, 60.0, Duration::from_micros(6_000), FAST, 12.0);
        let steady = &shown[shown.len() - 480..];
        let moved = moved(steady);
        // Twice the game, and none of them for longer than a frame of the game.
        assert!(moved >= 220, "{moved} of {}", steady.len());
        assert!(longest(steady) <= 4, "{}", longest(steady));
        assert!(!line.hopeless());
    }

    #[test]
    fn three_and_four_times_have_no_holes() {
        for times in [3, 4] {
            let rates = Rates::new(Mode::Fixed(times), 60.0, 0.0, None);
            let refresh = Duration::from_secs_f64(1.0 / rates.output);
            let (shown, _) = play(rates, 60.0, Duration::from_micros(2_000), refresh, 4.0);
            let steady = &shown[shown.len() / 2..];
            let moved = moved(steady);
            assert!(
                moved * 10 >= steady.len() * 9,
                "{times}: {moved} of {}",
                steady.len()
            );
        }
    }

    #[test]
    fn new_settings_keep_the_picture_moving() {
        let start = Instant::now();
        let rates = Rates::new(Mode::Fixed(2), 30.0, 0.0, Some(60.0));
        let mut line = Timeline::new(rates, 0, start);
        line.arrive(0, start);
        line.choose(start, start + HZ, HZ);
        let orders = line.arrive(1, start + HZ * 2);
        assert_eq!(orders.len(), 1);
        line.made(orders[0].id, HZ / 4, start + HZ * 3);
        line.retune(
            Rates::new(Mode::Fixed(4), 15.0, 0.0, Some(60.0)),
            start + HZ * 3,
        );
        let now = start + HZ * 4;
        assert!(line.arrive(2, now).is_empty());
        assert_eq!(line.choose(now, now, HZ), (Some(Picture::Real(2)), true));
        line.resume();
        assert_eq!(line.arrive(3, start + HZ * 6).len(), 3);
    }

    #[test]
    fn a_slow_card_rests_and_then_gives_up() {
        let rates = Rates::new(Mode::Fixed(2), 30.0, 0.0, Some(60.0));
        let (shown, line) = play(rates, 30.0, Duration::from_millis(60), HZ, 30.0);
        assert!(line.hopeless());
        // The game's own frames keep coming.
        let last = &shown[shown.len() - 60..];
        let moved = last.iter().filter(|picture| picture.is_some()).count();
        assert!(moved >= 20, "{moved}");
    }

    #[test]
    fn a_queue_absorbs_a_late_frame_and_delays_the_rest() {
        let rates = Rates::new(Mode::Fixed(2), 30.0, 0.0, Some(60.0));
        // Now and then the game keeps the card for itself.
        let cost = |frame: usize| Duration::from_millis(if frame % 40 == 39 { 28 } else { 5 });
        let run = |queue| {
            let (shown, mut line) = play_queued(rates, 30.0, cost, HZ, 20.0, queue);
            let steady = &shown[120..];
            (steady.len() - moved(steady), line.take_late(), line.delay())
        };
        let (holes, late, delay) = run(0);
        let (fewer, none, more) = run(2);
        assert!(late > 5 && none == 0, "{late} late, then {none}");
        assert!(fewer * 2 < holes, "{holes} repeated, then {fewer}");
        let added = more.saturating_sub(delay).as_secs_f64() / HZ.as_secs_f64();
        assert!((1.5..2.5).contains(&added), "{added} refreshes");
    }

    #[test]
    fn every_queue_has_places_enough() {
        for queue in 0..=3 {
            for (mode, real, output) in [
                (Mode::Fixed(2), 60.0, 120.0),
                (Mode::Fixed(4), 60.0, 240.0),
                (Mode::Adaptive, 60.0, 60.0),
                (Mode::Adaptive, 50.0, 240.0),
            ] {
                let rates = Rates::new(mode, real, output, None);
                let refresh = Duration::from_secs_f64(1.0 / output);
                let cost = |_| Duration::from_micros(2_000);
                let (shown, mut line) = play_queued(rates, real, cost, refresh, 6.0, queue);
                let steady = &shown[shown.len() / 2..];
                assert!(
                    moved(steady) * 10 >= steady.len() * 9,
                    "{mode:?} with {queue}: {} of {}",
                    moved(steady),
                    steady.len()
                );
                assert!(line.take_late() <= 2, "{mode:?} with {queue}");
            }
        }
    }

    #[test]
    fn a_pause_shows_the_new_frame_at_once() {
        let start = Instant::now();
        let rates = Rates::new(Mode::Fixed(2), 30.0, 0.0, Some(60.0));
        let mut line = Timeline::new(rates, 0, start);
        assert!(line.arrive(0, start).is_empty());
        assert_eq!(
            line.choose(start, start + HZ, HZ),
            (Some(Picture::Real(0)), true)
        );
        let later = start + Duration::from_secs(2);
        assert!(line.arrive(1, later).is_empty());
        assert_eq!(
            line.choose(later, later + HZ, HZ),
            (Some(Picture::Real(1)), true)
        );
    }

    #[test]
    fn a_frame_in_use_is_not_overwritten() {
        let start = Instant::now();
        let rates = Rates::new(Mode::Fixed(2), 30.0, 0.0, Some(60.0));
        let mut line = Timeline::new(rates, 0, start);
        line.arrive(0, start);
        line.choose(start, start + HZ, HZ);
        let orders = line.arrive(1, start + HZ * 2);
        assert_eq!((orders[0].previous, orders[0].next), (0, 1));
        assert_eq!(line.free_input(3), Some(2));
        assert_eq!(line.free_input(2), None);
    }

    /// How many of the frames of a second pass, when `rate` come.
    fn passed(limit: f64, rate: f64) -> usize {
        let start = Instant::now();
        let mut gate = Gate::new(limit, start);
        (0..rate as usize)
            .filter(|&frame| {
                let jitter = Duration::from_micros([0, 900, 300, 1400][frame % 4]);
                gate.pass(start + Duration::from_secs_f64(frame as f64 / rate) + jitter)
            })
            .count()
    }

    #[test]
    fn the_gate_keeps_the_rate() {
        assert_eq!(passed(30.0, 60.0), 30);
        assert!((29..=31).contains(&passed(30.0, 144.0)));
        // A game below its limit loses nothing.
        assert_eq!(passed(60.0, 60.0), 60);
        assert_eq!(passed(60.0, 45.0), 45);
    }

    #[test]
    fn the_meter_counts_the_last_second() {
        let start = Instant::now();
        let mut meter = Meter::default();
        for frame in 0..120 {
            meter.add(start + Duration::from_millis(frame * 25));
        }
        assert_eq!(meter.rate(start + Duration::from_millis(119 * 25)), 40);
        assert_eq!(meter.rate(start + Duration::from_secs(10)), 0);
    }
}
