//! Holds the game to its limit by when its buffers are given back. Without a
//! buffer it waits before it draws, instead of after, when what it drew from the
//! controls is already old.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// Commits looked at to count the buffers of the game.
const RECENT: usize = 12;
/// Turns without a new frame after which everything is given back.
const PATIENCE: u32 = 3;
/// Times that may happen before this is given up for the game.
const STRIKES: u32 = 3;

pub struct Hold<T> {
    period: Duration,
    next: Instant,
    /// Oldest first. The last one is on the screen.
    held: VecDeque<T>,
    /// The latest buffers, by a number that tells them apart.
    seen: VecDeque<u64>,
    drawn: Instant,
    strikes: u32,
}

impl<T> Hold<T> {
    pub fn new(rate: f64, now: Instant) -> Self {
        Self {
            period: Duration::from_secs_f64(1.0 / rate),
            next: now,
            held: VecDeque::new(),
            seen: VecDeque::new(),
            drawn: now,
            strikes: 0,
        }
    }

    /// Whether the game does not follow this pace, and needs the other one.
    pub fn useless(&self) -> bool {
        self.strikes >= STRIKES
    }

    fn buffers(&self) -> usize {
        let mut seen: Vec<_> = self.seen.iter().collect();
        seen.sort();
        seen.dedup();
        seen.len()
    }

    /// The game showed a frame in `buffer`.
    pub fn shown(&mut self, id: u64, buffer: T, now: Instant) {
        self.drawn = now;
        if self.useless() {
            return;
        }
        if self.seen.len() == RECENT {
            self.seen.pop_front();
        }
        self.seen.push_back(id);
        self.held.push_back(buffer);
        // Never more than the game has, which would only be memory kept.
        while self.held.len() > self.buffers() {
            self.held.pop_front();
        }
    }

    /// Gives a buffer back if it is the turn of the game.
    pub fn advance(&mut self, now: Instant) {
        if self.held.is_empty() || now < self.next {
            return;
        }
        if now > self.next + self.period / 2 {
            self.next = now;
        }
        self.next += self.period;
        if now.saturating_duration_since(self.drawn) > self.period * PATIENCE {
            // It waits for something else, or needs more of them at a time.
            self.held.clear();
            self.seen.clear();
            self.strikes += 1;
            return;
        }
        if self.held.len() > 1 {
            self.held.pop_front();
        }
    }

    /// When the next turn is, if there is something to give back.
    pub fn next(&self) -> Option<Instant> {
        (!self.held.is_empty()).then_some(self.next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    /// Returns its number to the game when it is given back.
    struct Lent(u64, Rc<RefCell<Vec<u64>>>);

    impl Drop for Lent {
        fn drop(&mut self) {
            self.1.borrow_mut().push(self.0);
        }
    }

    /// Frames in two seconds of a game with so many buffers that takes `work`.
    fn play(buffers: u64, work: Duration, needs: usize) -> (usize, Hold<Lent>) {
        let start = Instant::now();
        let free = Rc::new(RefCell::new((0..buffers).collect::<Vec<_>>()));
        let mut hold = Hold::new(60.0, start);
        let (mut drawing, mut frames) = (None, 0);
        for step in 0..4000 {
            let now = start + Duration::from_micros(500) * step;
            if drawing.is_none() && free.borrow().len() >= needs {
                drawing = Some((free.borrow_mut().remove(0), now + work));
            }
            if let Some((id, done)) = drawing
                && now >= done
            {
                drawing = None;
                frames += 1;
                hold.shown(id, Lent(id, free.clone()), now);
            }
            hold.advance(now);
        }
        (frames, hold)
    }

    #[test]
    fn a_fast_game_keeps_to_its_limit() {
        for buffers in [3, 4] {
            let (frames, hold) = play(buffers, Duration::from_millis(5), 1);
            assert!((115..=130).contains(&frames), "{frames}");
            assert!(!hold.useless());
        }
    }

    #[test]
    fn a_slow_game_loses_nothing() {
        let (frames, _) = play(3, Duration::from_millis(25), 1);
        assert!(frames >= 78, "{frames}");
    }

    #[test]
    fn a_game_that_needs_more_buffers_is_let_go() {
        let (frames, hold) = play(3, Duration::from_millis(5), 3);
        assert!(hold.useless() && frames > 200, "{frames}");
        assert!(hold.next().is_none());
    }
}
