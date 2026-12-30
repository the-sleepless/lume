//! The dark screen with the lamp shown while the session's look is applied at
//! the start.

use std::time::{Duration, Instant};

use smithay::utils::{Logical, Point, Size};

use super::{
    icons::Symbol,
    theme::{Art, Sprite},
};
use crate::{core::wake::wake, services::settings, state::Lume};

/// The longest the screen stays before fading, and the shortest.
const HOLD: Duration = Duration::from_millis(900);
const SHOWN: Duration = Duration::from_millis(200);
const FADE: Duration = Duration::from_millis(250);
const MARK: i32 = 96;
const GROUND: [u8; 4] = [7, 17, 25, 255];
const LAMP: [u8; 4] = [240, 179, 91, 255];

#[derive(Clone, Copy)]
pub struct Splash {
    since: Instant,
    /// When the fade began, counted from `since`.
    fading: Option<Duration>,
}

impl Splash {
    fn new() -> Self {
        Self {
            since: Instant::now(),
            fading: None,
        }
    }

    fn alpha(&self, elapsed: Duration) -> f32 {
        let Some(start) = self.fading else {
            return 1.0;
        };
        let fading = elapsed.saturating_sub(start);
        1.0 - (fading.as_secs_f32() / FADE.as_secs_f32()).clamp(0.0, 1.0)
    }

    /// Starts the fade once the desktop behind is `ready`.
    fn advance(&mut self, elapsed: Duration, ready: bool) {
        if self.fading.is_none() && (elapsed >= HOLD || ready && elapsed >= SHOWN) {
            self.fading = Some(elapsed);
        }
    }

    fn done(&self, elapsed: Duration) -> bool {
        self.fading.is_some_and(|start| elapsed >= start + FADE)
    }
}

impl Lume {
    pub fn welcome(&mut self) {
        if settings::motion().is_some() {
            self.shell.splash = Some(Splash::new());
            wake();
        }
    }

    pub fn advance_splash(&mut self) {
        let ready = self.shell.wallpapers.settled();
        let Some(splash) = &mut self.shell.splash else {
            return;
        };
        wake();
        splash.advance(splash.since.elapsed(), ready);
        if splash.done(splash.since.elapsed()) {
            self.shell.splash = None;
        }
    }

    pub fn splash_layer(
        &mut self,
        size: Size<i32, Logical>,
    ) -> Option<(Sprite, Point<i32, Logical>, f32)> {
        let splash = self.shell.splash?;
        let alpha = splash.alpha(splash.since.elapsed());
        Some((paint(&mut self.shell.art, size), Point::default(), alpha))
    }
}

fn paint(art: &mut Art, size: Size<i32, Logical>) -> Sprite {
    let key = format!("splash-{}-{}", size.w, size.h);
    art.cached(key, (size.w, size.h), |canvas, _, icons| {
        canvas.rounded((0, 0, size.w, size.h), 0, GROUND);
        let at = ((size.w - MARK) / 2, size.h / 2 - MARK);
        canvas.symbol(icons, &Symbol::Theme("lume".to_string()), at, MARK, LAMP);
        let line = ((size.w - MARK / 2) / 2, size.h / 2 + 24, MARK / 2, 3);
        canvas.rounded(line, 1, LAMP);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_start_fades_when_the_desktop_is_ready() {
        let mut start = Splash::new();
        start.advance(Duration::ZERO, true);
        assert_eq!(start.alpha(HOLD), 1.0);
        start.advance(SHOWN, true);
        assert_eq!(start.alpha(SHOWN + FADE), 0.0);
        assert!(!start.done(SHOWN) && start.done(SHOWN + FADE));
    }

    #[test]
    fn the_start_does_not_wait_forever() {
        let mut start = Splash::new();
        start.advance(SHOWN, false);
        assert!(!start.done(HOLD + FADE));
        start.advance(HOLD, false);
        assert!(start.done(HOLD + FADE));
    }
}
