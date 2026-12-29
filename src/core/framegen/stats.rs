//! How frame generation is doing, a line for each second in a file: to tell
//! what makes a game stutter. Nothing in it names the game.

use std::{
    fs::{self, File},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::mpsc::{self, SyncSender},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crate::{core::trace, services::development};

const PERIOD: Duration = Duration::from_secs(1);
/// Past this size the log becomes the old one, which replaces the one before.
const LARGEST: u64 = 1024 * 1024;
const HEADER: &str = "unix_time,drawn,used,generated,shown,late,gpu_ms_median,gpu_ms_p95,\
delay_ms,vram_mb,gtt_mb,gpu_percent";

enum Line {
    /// The settings that the next ones are about.
    About(String),
    Second(Second),
}

/// What happened since the last line.
#[derive(Default)]
struct Second {
    /// Frames the game drew, and those of them that frames were made from.
    drawn: u32,
    used: u32,
    /// Changes of the picture on the screen, with real and generated frames.
    shown: u32,
    /// Frames that were not there at their time and were dropped.
    late: u32,
    /// How long the card worked for each generated frame.
    work: Vec<Duration>,
    /// Added up over the frames that were used.
    delay: Duration,
}

pub struct Stats {
    lines: SyncSender<Line>,
    second: Second,
    since: Instant,
}

impl Stats {
    /// `card` is the device number of the card that makes the frames.
    pub fn new(about: String, card: Option<u64>, now: Instant) -> Self {
        // Bounded, and full means dropped: a slow disk must not hold the picture.
        let (lines, received) = mpsc::sync_channel(16);
        thread::spawn(move || {
            let path = development::state_folder().join("framegen.log");
            let device = card.map(device_of);
            for line in received {
                if let Err(error) = append(&path, &told(&line, device.as_ref())) {
                    eprintln!("frame generation: {}: {error}", path.display());
                    return;
                }
            }
        });
        let stats = Self {
            lines,
            second: Second::default(),
            since: now,
        };
        stats.about(about);
        stats
    }

    pub fn about(&self, about: String) {
        let _ = self.lines.try_send(Line::About(about));
    }

    pub fn drawn(&mut self) {
        self.second.drawn += 1;
    }

    /// `delay` is how long the frame waits for its turn on the screen.
    pub fn used(&mut self, delay: Duration) {
        self.second.used += 1;
        self.second.delay += delay;
    }

    pub fn made(&mut self, work: Duration) {
        self.second.work.push(work);
    }

    pub fn shown(&mut self) {
        self.second.shown += 1;
    }

    pub fn late(&mut self, frames: u32) {
        self.second.late += frames;
    }

    /// Starts counting now: the generator took its time to start.
    pub fn restart(&mut self, now: Instant) {
        self.second = Second::default();
        self.since = now;
    }

    /// Sends the line of the last second, if it is over.
    pub fn advance(&mut self, now: Instant) {
        if now.saturating_duration_since(self.since) >= PERIOD {
            self.since = now;
            let _ = self
                .lines
                .try_send(Line::Second(std::mem::take(&mut self.second)));
        }
    }
}

fn device_of(card: u64) -> PathBuf {
    let (major, minor) = (rustix::fs::major(card), rustix::fs::minor(card));
    PathBuf::from(format!("/sys/dev/char/{major}:{minor}/device"))
}

fn told(line: &Line, device: Option<&PathBuf>) -> String {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs());
    match line {
        Line::About(about) => format!("# {time} {about}\n"),
        Line::Second(second) => format!("{time},{},{}\n", second.told(), trace::usage(device)),
    }
}

impl Second {
    fn told(&self) -> String {
        let mut work = self.work.clone();
        work.sort();
        // Nothing where there was nothing to measure: a zero would look like a time.
        let shown = |time: Option<Duration>| {
            time.map_or_else(String::new, |time| {
                format!("{:.2}", time.as_secs_f64() * 1000.0)
            })
        };
        let part = |hundredths: usize| {
            let rank = (work.len() * hundredths).div_ceil(100);
            shown(work.get(rank.saturating_sub(1)).copied())
        };
        let delay = (self.used > 0).then(|| self.delay / self.used.max(1));
        format!(
            "{},{},{},{},{},{},{},{}",
            self.drawn,
            self.used,
            work.len(),
            self.shown,
            self.late,
            part(50),
            part(95),
            shown(delay)
        )
    }
}

fn append(path: &Path, text: &str) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    if fs::metadata(path).is_ok_and(|file| file.len() + text.len() as u64 > LARGEST) {
        fs::rename(path, path.with_extension("log.1"))?;
    }
    let mut file: File = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)?;
    if file.metadata()?.len() == 0 {
        writeln!(file, "{HEADER}")?;
    }
    file.write_all(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_tells_the_usual_and_the_worst_times() {
        let second = Second {
            drawn: 60,
            used: 30,
            shown: 59,
            late: 1,
            work: (1..=100).rev().map(Duration::from_millis).collect(),
            delay: Duration::from_millis(600),
        };
        assert_eq!(second.told(), "60,30,100,59,1,50.00,95.00,20.00");
        assert_eq!(Second::default().told(), "0,0,0,0,0,,,");
        let columns = |text: &str| text.split(',').count();
        // The time comes before, and the use of the card after.
        assert_eq!(
            columns(&second.told()) + 1 + columns(&trace::usage(None)),
            columns(HEADER)
        );
    }

    #[test]
    fn a_full_log_becomes_the_old_one() {
        let folder = std::env::temp_dir().join(format!("lume-stats-{}", std::process::id()));
        let path = folder.join("framegen.log");
        let line = "x".repeat(LARGEST as usize / 4 - 100) + "\n";
        for _ in 0..9 {
            append(&path, &line).unwrap();
        }
        let old = fs::read_to_string(path.with_extension("log.1")).unwrap();
        let new = fs::read_to_string(&path).unwrap();
        let files = fs::read_dir(&folder).unwrap().count();
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(files, 2);
        assert!(old.len() as u64 <= LARGEST && new.len() < old.len());
        assert!(old.starts_with(HEADER) && new.starts_with(HEADER));
    }
}
