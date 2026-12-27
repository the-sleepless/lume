use crate::core::wake::wake;
use crate::i18n;
use crate::services::audio;
use crate::services::notify;
use crate::services::settings;
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::{Arc, Mutex, atomic::Ordering},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Default)]
pub struct Status {
    pub generation: u64,
    pub time: String,
    pub date: String,
    pub today: (i32, u32, u32),
    pub volume: Option<(u32, bool)>,
    pub microphone: Option<(u32, bool)>,
    pub sound: Arc<audio::State>,
    pub network: bool,
    pub battery: Option<(u32, bool)>,
    pub cpu: f32,
    pub memory: (u64, u64),
    pub disk: (u64, u64),
    pub uptime: u64,
}

pub struct Monitor {
    pub shared: Arc<Mutex<Status>>,
}

fn cpu_times() -> (u64, u64) {
    let text = fs::read_to_string("/proc/stat").unwrap_or_default();
    let values: Vec<u64> = text
        .lines()
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .skip(1)
        .take(8)
        .filter_map(|v| v.parse().ok())
        .collect();
    let idle = values.get(3).unwrap_or(&0) + values.get(4).unwrap_or(&0);
    (values.iter().sum(), idle)
}

fn memory() -> (u64, u64) {
    let text = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let field = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|rest| rest.split_whitespace().next()?.parse::<u64>().ok())
            .unwrap_or(0)
            * 1024
    };
    let total = field("MemTotal:");
    (total.saturating_sub(field("MemAvailable:")), total)
}

fn disk() -> (u64, u64) {
    let Ok(root) = rustix::fs::statvfs("/") else {
        return (0, 0);
    };
    (
        root.f_blocks.saturating_sub(root.f_bfree) * root.f_frsize,
        root.f_blocks * root.f_frsize,
    )
}

fn battery() -> Option<(u32, bool)> {
    fs::read_dir("/sys/class/power_supply")
        .ok()?
        .flatten()
        .find_map(|entry| {
            let path = entry.path();
            let read = |file: &str| fs::read_to_string(path.join(file)).unwrap_or_default();
            if read("type").trim() != "Battery" || read("scope").trim() == "Device" {
                return None;
            }
            let level = read("capacity").trim().parse().ok()?;
            Some((level, read("status").trim() == "Charging"))
        })
}

/// Charge levels worth a warning, highest first.
const LOW: [u32; 2] = [15, 5];

/// The warning to give now, if the battery just ran past a threshold.
/// `warned` keeps what was already said until the charger comes back.
pub fn battery_warning(warned: &mut u32, battery: Option<(u32, bool)>) -> Option<String> {
    let (level, charging) = battery?;
    if charging || level > LOW[0] {
        *warned = u32::MAX;
        return None;
    }
    let reached = LOW.into_iter().filter(|&low| level <= low).min()?;
    if reached >= *warned {
        return None;
    }
    *warned = reached;
    Some(i18n::fill(
        "{}% left. Connect the charger.",
        &[&level.to_string()],
    ))
}

fn network() -> bool {
    fs::read_dir("/sys/class/net").is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            entry.file_name() != "lo"
                && fs::read_to_string(entry.path().join("operstate"))
                    .is_ok_and(|state| state.trim() == "up")
        })
    })
}

fn region() -> String {
    let chosen = settings::text(settings::REGION);
    if !chosen.is_empty() {
        return chosen;
    }
    ["LC_ALL", "LC_TIME", "LANG"]
        .iter()
        .find_map(|key| std::env::var(key).ok().filter(|value| !value.is_empty()))
        .unwrap_or_else(|| "C".into())
}

fn clock_format(region: &str) -> &'static str {
    let twelve = match settings::CLOCK.get() {
        0 => false,
        1 => true,
        _ => {
            let territory = region.split(['.', '@']).next().unwrap_or_default();
            [
                "en_US", "en_CA", "en_AU", "en_NZ", "en_IN", "en_PH", "es_US", "ar_EG", "ar_SA",
                "ko_KR",
            ]
            .contains(&territory)
        }
    };
    if twelve { "+%-I:%M %p" } else { "+%H:%M" }
}

fn date_format(region: &str) -> String {
    match settings::DATE.get() {
        1 => "+%d/%m/%Y".into(),
        2 => "+%Y-%m-%d".into(),
        3 => "+%m/%d/%Y".into(),
        4 if region != "C" && region != "POSIX" => "+%x".into(),
        5 => {
            let custom: String = settings::text(settings::CUSTOM_DATE)
                .chars()
                .filter(|c| !c.is_control() && *c != '|')
                .take(40)
                .collect();
            format!(
                "+{}",
                if custom.is_empty() {
                    "%x"
                } else {
                    custom.as_str()
                }
            )
        }
        _ => "+%a, %b %-d".into(),
    }
}

#[derive(PartialEq)]
struct Calendar {
    region: String,
    clock: &'static str,
    date: String,
    zone: String,
    system_zone: Option<PathBuf>,
    tick: u64,
}

impl Calendar {
    fn current(seconds: u64) -> Self {
        let region = region();
        let clock = clock_format(&region);
        let date = date_format(&region);
        let tick = if shows_seconds(&date) {
            seconds
        } else {
            seconds / 60
        };
        Self {
            clock,
            date,
            zone: settings::text(settings::TIMEZONE),
            system_zone: fs::read_link("/etc/localtime").ok(),
            tick,
            region,
        }
    }

    fn update(&self, status: &mut Status) {
        let mut command = Command::new("date");
        command.env("LC_ALL", &self.region).arg(format!(
            "{}\x1f{}\x1f%Y %-m %-d\x1f%z",
            self.clock,
            self.date.trim_start_matches('+')
        ));
        if !self.zone.is_empty() {
            command.env("TZ", &self.zone);
        }
        let Some(output) = command
            .output()
            .ok()
            .filter(|output| output.status.success())
        else {
            return;
        };
        let text = String::from_utf8_lossy(&output.stdout);
        let mut fields = text.trim_end_matches('\n').split('\x1f');
        let (Some(time), Some(date), Some(today), Some(offset)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return;
        };
        status.time = time.to_string();
        status.date = date.to_string();
        let mut parts = today.split(' ').filter_map(|v| v.parse::<i32>().ok());
        status.today = (
            parts.next().unwrap_or(2000),
            parts.next().unwrap_or(1) as u32,
            parts.next().unwrap_or(1) as u32,
        );
        if let Ok(offset) = offset.parse::<i32>() {
            let seconds = (offset / 100 * 3600) + (offset % 100 * 60);
            settings::OFFSET.store((86_400 + seconds) as usize, Ordering::Relaxed);
        }
    }
}

fn shows_seconds(format: &str) -> bool {
    let mut chars = format.chars();
    while let Some(character) = chars.next() {
        if character != '%' {
            continue;
        }
        let conversion = chars.find(|c| !"-_0^#:EO".contains(*c) && !c.is_ascii_digit());
        if conversion.is_some_and(|c| "STrsXcN".contains(c)) {
            return true;
        }
    }
    false
}

impl Monitor {
    pub fn start(notices: notify::Poster) -> Self {
        audio::start();
        let shared = Arc::new(Mutex::new(Status::default()));
        let output = shared.clone();
        thread::spawn(move || {
            let mut status = Status::default();
            let mut last_cpu = cpu_times();
            let mut round = 0_u64;
            let mut calendar = None;
            let mut changed = false;
            let mut warned = u32::MAX;
            loop {
                let seconds = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |time| time.as_secs());
                let now = Calendar::current(seconds);
                if calendar.as_ref() != Some(&now) {
                    now.update(&mut status);
                    calendar = Some(now);
                    changed = true;
                }
                if round.is_multiple_of(4) {
                    status.network = network();
                    status.battery = battery();
                    if let Some(warning) = battery_warning(&mut warned, status.battery) {
                        notices.post("battery", i18n::tr("Battery low"), &warning);
                    }
                    status.disk = disk();
                }
                let cpu = cpu_times();
                let total = cpu.0.saturating_sub(last_cpu.0).max(1);
                let idle = cpu.1.saturating_sub(last_cpu.1);
                status.cpu = 100.0 * (1.0 - idle as f32 / total as f32);
                last_cpu = cpu;
                status.memory = memory();
                status.uptime = fs::read_to_string("/proc/uptime")
                    .ok()
                    .and_then(|text| text.split('.').next()?.parse().ok())
                    .unwrap_or(0);
                status.generation += 1;
                if let Ok(mut shared) = output.lock() {
                    *shared = status.clone();
                }
                // The clock cannot wait for the idle frame; the rest can.
                if std::mem::take(&mut changed) {
                    wake();
                }
                round += 1;
                thread::sleep(Duration::from_millis(1000));
            }
        });
        Self { shared }
    }

    /// Without copying the whole status, which panels would do many times a frame.
    pub fn has_battery(&self) -> bool {
        self.shared
            .lock()
            .is_ok_and(|status| status.battery.is_some())
    }

    pub fn read(&self) -> Status {
        let mut status = self.shared.lock().map(|s| s.clone()).unwrap_or_default();
        let (sound, generation) = audio::read();
        let pair = |target| sound.level(target).map(|level| (level.volume, level.muted));
        status.volume = pair(audio::Target::Speaker);
        status.microphone = pair(audio::Target::Microphone);
        status.generation += generation;
        status.sound = sound;
        status
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_low_battery_is_announced_once_per_level() {
        let mut warned = u32::MAX;
        assert!(battery_warning(&mut warned, Some((40, false))).is_none());
        assert!(battery_warning(&mut warned, Some((15, false))).is_some());
        assert!(battery_warning(&mut warned, Some((12, false))).is_none());
        assert!(battery_warning(&mut warned, Some((5, false))).is_some());
        assert!(battery_warning(&mut warned, Some((3, false))).is_none());
        assert!(battery_warning(&mut warned, Some((14, true))).is_none());
        assert!(battery_warning(&mut warned, Some((14, false))).is_some());
    }

    #[test]
    fn seconds_are_found_behind_flags() {
        for format in ["+%S", "+%H:%M:%-S", "+%T", "+%c", "+%_3s"] {
            assert!(shows_seconds(format), "{format}");
        }
        for format in ["+%x", "+%H:%M", "+%%S", "+%a, %b %-d", "+Seconds"] {
            assert!(!shows_seconds(format), "{format}");
        }
    }
}
