//! Where the time of each frame goes, to find out what makes the desktop slow.
//! Off unless `LUME_TRACE` names a file.

use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::PathBuf,
    sync::mpsc::{self, SyncSender},
    thread,
    time::{Duration, Instant},
};

/// Steps of a frame, in order.
#[derive(Clone, Copy)]
pub enum Step {
    /// The shell and its animations move on.
    Advance,
    /// The picture is put together, with the blur.
    Scene,
    Draw,
    /// The processor waits for the graphics card.
    Wait,
    Queue,
}

const STEPS: usize = 5;
/// A frame that takes this long gets a line of its own.
const SLOW: Duration = Duration::from_millis(12);
const PERIOD: Duration = Duration::from_secs(1);
const HEADER: &str = "seconds,kind,frames,advance_ms,scene_ms,draw_ms,wait_ms,queue_ms,gap_ms,\
vram_mb,gtt_mb,gpu_percent,free_mb,swap_mb";

struct Line {
    at: f32,
    /// How many frames it sums up; the times are the longest among them.
    frames: Option<u32>,
    steps: [Duration; STEPS],
    gap: Duration,
}

pub struct Trace {
    lines: SyncSender<Line>,
    start: Instant,
    frame: [Duration; STEPS],
    worst: [Duration; STEPS],
    gap: Duration,
    frames: u32,
    last: Instant,
    /// The last frame went to a monitor, so the next should follow at once.
    shown: bool,
    told: Instant,
}

impl Trace {
    pub fn from_environment() -> Option<Self> {
        let path = std::env::var_os("LUME_TRACE")?;
        let file = File::create(&path)
            .inspect_err(|error| eprintln!("trace: {}: {error}", PathBuf::from(&path).display()))
            .ok()?;
        // Bounded, and full means dropped: tracing must not slow what it measures.
        let (lines, received) = mpsc::sync_channel(256);
        thread::spawn(move || record(file, received));
        let now = Instant::now();
        Some(Self {
            lines,
            start: now,
            frame: Default::default(),
            worst: Default::default(),
            gap: Duration::ZERO,
            frames: 0,
            last: now,
            shown: false,
            told: now,
        })
    }

    pub fn add(&mut self, step: Step, since: Instant) {
        self.frame[step as usize] += since.elapsed();
    }

    /// `shown` when this frame goes to a monitor.
    pub fn finish(&mut self, shown: bool) {
        let now = Instant::now();
        let gap = if self.shown {
            now - self.last
        } else {
            Duration::ZERO
        };
        self.last = now;
        self.shown = shown;
        self.frames += 1;
        self.gap = self.gap.max(gap);
        for (worst, step) in self.worst.iter_mut().zip(self.frame) {
            *worst = (*worst).max(step);
        }
        let at = self.start.elapsed().as_secs_f32();
        if self.frame.iter().sum::<Duration>() >= SLOW {
            let _ = self.lines.try_send(Line {
                at,
                frames: None,
                steps: self.frame,
                gap,
            });
        }
        self.frame = Default::default();
        if now - self.told >= PERIOD {
            let _ = self.lines.try_send(Line {
                at,
                frames: Some(self.frames),
                steps: std::mem::take(&mut self.worst),
                gap: std::mem::take(&mut self.gap),
            });
            self.frames = 0;
            self.told = now;
        }
    }
}

fn record(file: File, lines: mpsc::Receiver<Line>) {
    let mut file = BufWriter::new(file);
    let card = card();
    let mut write = |text: String| writeln!(file, "{text}").and_then(|()| file.flush());
    if write(HEADER.to_string()).is_err() {
        return;
    }
    for line in lines {
        let milliseconds = |time: Duration| format!("{:.1}", time.as_secs_f64() * 1000.0);
        let mut text = format!(
            "{:.2},{},{}",
            line.at,
            if line.frames.is_some() {
                "second"
            } else {
                "slow"
            },
            line.frames.unwrap_or(1)
        );
        for time in line.steps.into_iter().chain([line.gap]) {
            text += ",";
            text += &milliseconds(time);
        }
        if line.frames.is_some() {
            text += &format!(",{},{}", usage(card.as_ref()), memory());
        }
        if write(text).is_err() {
            return;
        }
    }
}

/// The card that tells how much memory it uses; only `amdgpu` does.
fn card() -> Option<PathBuf> {
    fs::read_dir("/sys/class/drm")
        .ok()?
        .flatten()
        .map(|entry| entry.path().join("device"))
        .find(|device| device.join("mem_info_vram_used").exists())
}

/// Memory of the card in use, its own and the one it shares, and how busy it is:
/// empty where the driver does not tell.
pub fn usage(card: Option<&PathBuf>) -> String {
    let read = |name: &str| -> Option<u64> {
        fs::read_to_string(card?.join(name))
            .ok()?
            .trim()
            .parse()
            .ok()
    };
    let shown = |value: Option<u64>| value.map_or_else(String::new, |value| value.to_string());
    let megabytes = |name| shown(read(name).map(|bytes| bytes >> 20));
    format!(
        "{},{},{}",
        megabytes("mem_info_vram_used"),
        megabytes("mem_info_gtt_used"),
        shown(read("gpu_busy_percent"))
    )
}

fn memory() -> String {
    let content = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let of = |name: &str| megabytes_of(&content, name);
    format!(
        "{},{}",
        of("MemAvailable:"),
        of("SwapTotal:").saturating_sub(of("SwapFree:"))
    )
}

fn megabytes_of(content: &str, name: &str) -> u64 {
    content
        .lines()
        .find_map(|line| line.strip_prefix(name))
        .and_then(|rest| rest.split_whitespace().next()?.parse::<u64>().ok())
        .map_or(0, |kilobytes| kilobytes >> 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_memory_in_megabytes() {
        let content = "MemTotal: 2048 kB\nMemAvailable:   10240 kB\n";
        assert_eq!(megabytes_of(content, "MemAvailable:"), 10);
        assert_eq!(megabytes_of(content, "SwapFree:"), 0);
    }
}
