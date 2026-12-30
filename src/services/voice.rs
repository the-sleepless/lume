//! Whether someone is speaking into the microphone an application records from,
//! for the glow of its tray icon. It listens only while something records, and
//! keeps nothing of what it hears.

use std::{
    io::Read,
    process::{Child, Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use crate::{core::wake::wake, services::sync::lock};

/// The name its recording goes by, so that it does not count as one.
pub const METER: &str = "lume-meter";
const RATE: usize = 8000;
/// A tenth of a second.
const WINDOW: usize = RATE / 10;
/// Loudness, of 1, under which nothing counts as a voice.
const QUIET: f32 = 0.012;
/// Times louder than the noise of the room a voice is.
const ABOVE: f32 = 3.0;
/// Windows the glow stays after the last one with a voice.
const HOLD: u32 = 4;

static SPEAKING: AtomicBool = AtomicBool::new(false);
static LISTENING: Mutex<Option<Child>> = Mutex::new(None);

pub fn speaking() -> bool {
    SPEAKING.load(Ordering::Relaxed)
}

/// Follows the noise of the room and says when something stands above it.
#[derive(Default)]
struct Voice {
    floor: f32,
    loud: u32,
    held: u32,
}

impl Voice {
    fn hear(&mut self, samples: &[i16]) -> bool {
        let power: f32 = samples
            .iter()
            .map(|&sample| {
                let value = f32::from(sample) / 32768.0;
                value * value
            })
            .sum::<f32>()
            / samples.len().max(1) as f32;
        let level = power.sqrt();
        // It falls to a quieter room at once and rises to a louder one slowly,
        // so that speaking does not pass for noise.
        self.floor = if self.floor == 0.0 || level < self.floor {
            level.max(0.0005)
        } else {
            self.floor * 1.01
        };
        // A click or a knock is over within one window.
        self.loud = if level > QUIET.max(self.floor * ABOVE) {
            self.loud + 1
        } else {
            0
        };
        if self.loud >= 2 {
            self.held = HOLD;
        } else {
            self.held = self.held.saturating_sub(1);
        }
        self.held > 0
    }
}

fn say(speaking: bool) {
    if SPEAKING.swap(speaking, Ordering::Relaxed) != speaking {
        wake();
    }
}

/// Starts or stops listening.
pub fn follow(recording: bool) {
    let mut listening = lock(&LISTENING);
    // One that ended by itself is started again.
    if listening
        .as_mut()
        .is_some_and(|child| !matches!(child.try_wait(), Ok(None)))
    {
        *listening = None;
    }
    if !recording {
        if let Some(mut child) = listening.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        say(false);
        return;
    }
    if listening.is_some() {
        return;
    }
    let child = Command::new("parec")
        .args([
            "--raw",
            "--format=s16le",
            "--channels=1",
            "--latency-msec=100",
        ])
        .arg(format!("--rate={RATE}"))
        .arg(format!("--client-name={METER}"))
        .arg("--device=@DEFAULT_SOURCE@")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(error) => return eprintln!("the microphone level is unknown: {error}"),
    };
    if let Some(mut output) = child.stdout.take() {
        thread::spawn(move || {
            let mut voice = Voice::default();
            let mut bytes = [0; WINDOW * 2];
            while output.read_exact(&mut bytes).is_ok() {
                let samples: Vec<i16> = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&pair| i16::from_le_bytes(pair))
                    .collect();
                say(voice.hear(&samples));
            }
            say(false);
        });
    }
    *listening = Some(child);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(amplitude: i16) -> Vec<i16> {
        (0..WINDOW)
            .map(|at| if at % 2 == 0 { amplitude } else { -amplitude })
            .collect()
    }

    #[test]
    fn a_voice_is_told_from_noise_and_knocks() {
        let mut voice = Voice::default();
        assert!((0..20).all(|_| !voice.hear(&window(100))));
        assert!(!voice.hear(&window(6000)));
        assert!(!voice.hear(&window(100)));
        assert!(!voice.hear(&window(6000)));
        assert!(voice.hear(&window(6000)));
        assert!((0..HOLD - 1).all(|_| voice.hear(&window(100))));
        assert!(!voice.hear(&window(100)));
    }
}
