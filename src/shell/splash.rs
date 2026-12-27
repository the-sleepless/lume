//! The dark screen with the lamp shown while the session's look is applied at
//! the start.

use std::time::{Duration, Instant};

use smithay::utils::{Logical, Point, Size};

use super::{
    icons::Symbol,
    theme::{Art, Sprite},
};
use crate::{core::wake::wake, services::settings, state::Lume};

const HOLD: Duration = Duration::from_millis(900);
const FADE: Duration = Duration::from_millis(400);
const MARK: i32 = 96;
const GROUND: [u8; 4] = [7, 17, 25, 255];
const LAMP: [u8; 4] = [240, 179, 91, 255];

#[derive(Clone, Copy)]
pub struct Splash {
    since: Instant,
}

impl Splash {
    fn new() -> Self {
        Self {
            since: Instant::now(),
        }
    }

    fn alpha(&self, elapsed: Duration) -> f32 {
        let fading = elapsed.saturating_sub(HOLD);
        1.0 - (fading.as_secs_f32() / FADE.as_secs_f32()).clamp(0.0, 1.0)
    }

    fn done(&self, elapsed: Duration) -> bool {
        elapsed >= HOLD + FADE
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
        let Some(splash) = self.shell.splash else {
            return;
        };
        wake();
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
    fn the_start_holds_then_fades() {
        let start = Splash::new();
        assert_eq!(start.alpha(Duration::ZERO), 1.0);
        assert_eq!(start.alpha(HOLD), 1.0);
        assert_eq!(start.alpha(HOLD + FADE), 0.0);
        assert!(!start.done(HOLD) && start.done(HOLD + FADE));
    }
}
