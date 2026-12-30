//! Tells `services::priority` which processes have windows.

use std::time::{Duration, Instant};

use crate::{
    services::{audio, priority::Sight},
    state::Lume,
};

const EVERY: Duration = Duration::from_secs(5);

impl Lume {
    pub fn advance_priority(&mut self) {
        // Nested in another desktop, the applications are not this session's.
        if self.environment_watcher.is_none()
            || self.windows.weighed.is_some_and(|at| at.elapsed() < EVERY)
        {
            return;
        }
        self.windows.weighed = Some(Instant::now());
        let pid = |window| self.pid_of(window);
        let sight = Sight {
            front: self.focused_window().as_ref().and_then(pid),
            windowed: self.windows.open.iter().filter_map(pid).collect(),
            recording: audio::read().0.recording,
        };
        let priority = self
            .windows
            .priority
            .get_or_insert_with(crate::services::priority::start);
        let _ = priority.send(sight);
    }
}
