//! When to draw again: at frame rate while things change, rarely otherwise.

use std::time::{Duration, Instant};

use smithay::reexports::calloop::RegistrationToken;

/// The shortest time between two frames drawn on request, at 60 Hz. A faster
/// monitor shortens it (`frame_time`).
pub const FRAME: Duration = Duration::from_millis(16);
/// Catches what changes on its own and announces nothing: timeouts, watched
/// files, the hour of the automatic theme.
const IDLE: Duration = Duration::from_millis(500);
/// How long frames keep coming after the last change. Easing animations have
/// steps that move nothing, and must not stall on them.
const SETTLE: Duration = Duration::from_millis(100);
/// Frame callbacks of windows that cannot be seen.
pub const HIDDEN: Duration = Duration::from_secs(1);

/// One refresh of the fastest monitor, given each refresh rate in mHz.
pub fn frame_time(refresh: impl Iterator<Item = i32>) -> Duration {
    refresh
        .filter(|&rate| rate > 0)
        .max()
        .map_or(FRAME, |rate| {
            Duration::from_secs_f64(1000.0 / f64::from(rate))
        })
}

pub struct Pacing {
    pub frame: Duration,
    pub drawn: Instant,
    active_until: Instant,
    pub timer: Option<(RegistrationToken, Instant)>,
}

impl Pacing {
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            frame: FRAME,
            drawn: now,
            active_until: now + SETTLE,
            timer: None,
        }
    }

    /// Something changed or asked to be drawn.
    pub fn stir(&mut self) {
        self.active_until = Instant::now() + SETTLE;
    }

    /// Time until the next frame if nothing else asks sooner.
    pub fn pause(&self) -> Duration {
        if Instant::now() < self.active_until {
            self.frame
        } else {
            IDLE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_slow_down_once_things_stop_changing() {
        let mut pacing = Pacing::new();
        assert_eq!(pacing.pause(), FRAME);
        pacing.active_until = Instant::now() - Duration::from_millis(1);
        assert_eq!(pacing.pause(), IDLE);
        pacing.stir();
        assert_eq!(pacing.pause(), FRAME);
    }

    #[test]
    fn the_fastest_monitor_sets_the_pace() {
        let frame = frame_time([60_000, 144_000].into_iter());
        assert_eq!(frame.as_micros(), 6944);
        assert_eq!(frame_time([0].into_iter()), FRAME);
    }
}
