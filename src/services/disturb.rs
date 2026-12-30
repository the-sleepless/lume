//! When "do not disturb" turns itself on and off: after a while, or at the
//! times the user set. Turning it on or off by hand always works, and the next
//! time of the schedule takes over again.

use std::sync::Mutex;

use crate::services::{settings, sync::lock};

const UNTIL: &str = "disturb-until";
const FROM: &str = "disturb-from-at";
/// Seconds of each choice of `DISTURB_FOR` and `DISTURB_IN`; 0 is none.
const FOR: [u64; 5] = [0, 1800, 3600, 4 * 3600, 8 * 3600];
const IN: [u64; 4] = [0, 1800, 3600, 4 * 3600];

#[derive(Default)]
struct Seen {
    /// The choice of how long, and whether it was on, as last seen.
    lasting: (usize, usize),
    starting: usize,
    /// Whether the time of day was inside the schedule.
    inside: Option<bool>,
}

fn moment(key: &str) -> Option<u64> {
    settings::text(key).parse().ok()
}

fn set_moment(key: &str, at: Option<u64>) {
    settings::set_text(key, &at.map(|at| at.to_string()).unwrap_or_default());
}

/// Whether `minute` of the day is from `from` up to `to`, which may be the next day.
fn within(minute: u32, from: u32, to: u32) -> bool {
    if from <= to {
        (from..to).contains(&minute)
    } else {
        minute >= from || minute < to
    }
}

fn step(seen: &mut Seen, now: u64, minute: u32) -> bool {
    let mut changed = false;
    let lasting = (settings::DISTURB.get(), settings::DISTURB_FOR.get());
    if lasting != seen.lasting {
        // A time kept from the last session stays.
        let first = seen.lasting == (0, 0) && moment(UNTIL).is_some();
        if !first {
            let length = FOR.get(lasting.1).copied().unwrap_or(0);
            set_moment(UNTIL, (lasting.0 == 1 && length > 0).then(|| now + length));
            changed = true;
        }
        seen.lasting = lasting;
    }
    let starting = settings::DISTURB_IN.get();
    if starting != seen.starting {
        let delay = IN.get(starting).copied().unwrap_or(0);
        if !(seen.starting == 0 && moment(FROM).is_some()) {
            set_moment(FROM, (delay > 0).then(|| now + delay));
            changed = true;
        }
        seen.starting = starting;
    }
    if moment(FROM).is_some_and(|at| now >= at) {
        set_moment(FROM, None);
        settings::DISTURB_IN.set(0);
        settings::DISTURB.set(1);
        seen.starting = 0;
        changed = true;
    }
    if moment(UNTIL).is_some_and(|at| now >= at) {
        set_moment(UNTIL, None);
        settings::DISTURB.set(0);
        seen.lasting = (0, settings::DISTURB_FOR.get());
        changed = true;
    }
    let inside = (settings::DISTURB_SCHEDULE.get() == 1).then(|| {
        let quarter = |setting: &settings::Setting| setting.get() as u32 * 15;
        within(
            minute,
            quarter(&settings::DISTURB_FROM),
            quarter(&settings::DISTURB_TO),
        )
    });
    // Only the change of the time acts, so that the user can overrule it.
    let entered = match (seen.inside, inside) {
        (Some(before), Some(now)) => (before != now).then_some(now),
        (None, Some(true)) => Some(true),
        _ => None,
    };
    seen.inside = inside;
    if let Some(on) = entered
        && settings::DISTURB.get() != usize::from(on)
    {
        settings::DISTURB.set(usize::from(on));
        changed = true;
    }
    changed
}

/// Applies what is due. Returns whether something changed and must be saved.
pub fn advance() -> bool {
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs());
    step(
        lock(&SEEN).get_or_insert_default(),
        now,
        settings::minute_of_day(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_schedule_may_cross_midnight() {
        assert!(within(23 * 60, 22 * 60, 7 * 60));
        assert!(within(0, 22 * 60, 7 * 60));
        assert!(!within(7 * 60, 22 * 60, 7 * 60));
        assert!(within(600, 540, 720));
        assert!(!within(600, 600, 600));
    }
}
