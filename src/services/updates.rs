//! New versions of Zzzyra and Lume, through `zzzyra-update`, or of Lume alone
//! through its own program. That checks the signatures and does the work; here
//! it is started, and what it found is told.

use crate::services::sync::lock;
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, SystemTime},
};

use crate::{
    core::wake::wake,
    i18n,
    services::{notify::Poster, settings},
};

/// What does the updating: Zzzyra's own program where there is one, as it
/// updates Lume too, and otherwise the one that comes with Lume.
pub struct Backend {
    program: &'static str,
    /// Comes with the version that can be used without a terminal.
    policy: &'static str,
    timer: &'static str,
    progress: &'static str,
    report: &'static str,
}

const ZZZYRA: Backend = Backend {
    program: "/usr/bin/zzzyra-update",
    policy: "/usr/share/polkit-1/actions/org.zzzyra.update.policy",
    timer: "zzzyra-update.timer",
    progress: "/run/zzzyra-update.progress",
    report: "/var/lib/zzzyra/update",
};

const LUME: Backend = Backend {
    program: "/usr/lib/lume/update",
    policy: "/usr/share/polkit-1/actions/org.zzzyra.lume.update.policy",
    timer: "lume-update.timer",
    progress: "/run/lume-update.progress",
    report: "/var/lib/lume/update",
};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// After the session starts, so that it does not compete with it.
const FIRST: Duration = Duration::from_secs(90);
const PERIOD: Duration = Duration::from_secs(10 * 60);
/// Values of the setting.
const REMIND: usize = 1;
pub const AUTOMATIC: usize = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    pub name: String,
    pub current: String,
    pub new: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Unknown,
    Checking,
    Current,
    Available(Vec<Package>),
    /// With how far it is, in hundredths, once the password was given.
    Installing(Option<u32>),
    Installed {
        restart: bool,
    },
    /// Programs have to be updated first.
    Waiting,
    Failed(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Zzzyra,
    /// Everything that comes from Arch.
    Programs,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Zzzyra => "zzzyra",
            Self::Programs => "programs",
        }
    }

    /// Where the service writes its result.
    fn report(self) -> &'static Path {
        Path::new(match self {
            Self::Zzzyra => backend().report,
            Self::Programs => "/var/lib/zzzyra/programs",
        })
    }
}

#[derive(Default)]
struct Shared {
    zzzyra: State,
    programs: State,
    revision: u64,
}

#[derive(Clone)]
pub struct Updates(Arc<Mutex<Shared>>, Poster);

/// Whether this is Zzzyra, where the updates bring the system along and the
/// programs can be updated from here.
pub fn zzzyra() -> bool {
    Path::new(ZZZYRA.program).exists()
}

fn backend() -> &'static Backend {
    if zzzyra() { &ZZZYRA } else { &LUME }
}

pub fn supported() -> bool {
    let backend = backend();
    Path::new(backend.program).exists() && Path::new(backend.policy).exists()
}

/// Whether there is a version of Zzzyra without the parts this needs.
pub fn old() -> bool {
    zzzyra() && !supported()
}

/// Where the changes of the newest version are told.
pub fn news() -> &'static str {
    if zzzyra() {
        "https://github.com/the-sleepless/zzzyra/releases/latest"
    } else {
        "https://github.com/the-sleepless/lume/releases/latest"
    }
}

impl Updates {
    pub fn start(poster: Poster) -> Self {
        let updates = Self(Arc::default(), poster);
        let watcher = updates.clone();
        thread::spawn(move || {
            thread::sleep(FIRST);
            loop {
                if supported() {
                    watcher.watch();
                }
                thread::sleep(PERIOD);
            }
        });
        updates
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        lock(&self.0)
    }

    /// Of Zzzyra and of the programs, with a number that changes with them.
    pub fn all(&self) -> (State, State, u64) {
        let shared = self.lock();
        (
            shared.zzzyra.clone(),
            shared.programs.clone(),
            shared.revision,
        )
    }

    fn state(&self, kind: Kind) -> State {
        let (zzzyra, programs, _) = self.all();
        match kind {
            Kind::Zzzyra => zzzyra,
            Kind::Programs => programs,
        }
    }

    fn set(&self, kind: Kind, state: State) {
        let mut shared = self.lock();
        match kind {
            Kind::Zzzyra => shared.zzzyra = state,
            Kind::Programs => shared.programs = state,
        }
        shared.revision += 1;
        drop(shared);
        wake();
    }

    /// Takes the turn, unless something is already running: pacman does one
    /// thing at a time.
    fn begin(&self, kind: Kind, state: State) -> bool {
        let (zzzyra, programs, _) = self.all();
        let busy = |state: &State| matches!(state, State::Checking | State::Installing(_));
        if busy(&zzzyra) || busy(&programs) {
            return false;
        }
        self.set(kind, state);
        true
    }

    pub fn check(&self) {
        if !self.begin(Kind::Zzzyra, State::Checking) {
            return;
        }
        let updates = self.clone();
        thread::spawn(move || updates.set(Kind::Zzzyra, look()));
    }

    /// Asks for the password in the system's own dialog. A service of the
    /// system does the rest, so it goes on even if this session ends.
    pub fn install(&self, kind: Kind) {
        let before = self.state(kind);
        if !self.begin(kind, State::Installing(None)) {
            return;
        }
        let updates = self.clone();
        thread::spawn(move || {
            let started = SystemTime::now();
            let running = Arc::new(AtomicBool::new(true));
            let (watcher, watched) = (updates.clone(), running.clone());
            let follower = thread::spawn(move || watcher.follow(kind, &watched));
            let answer = elevated(&["--start", kind.name()]);
            running.store(false, Ordering::Relaxed);
            let _ = follower.join();
            let state = match answer {
                // The password was not given.
                Ok(126 | 127) => before,
                Ok(_) => outcome(kind, started),
                Err(error) => {
                    eprintln!("update: {error}");
                    State::Failed("The update could not start")
                }
            };
            if let Some((icon, title, body)) = notice(kind, &state) {
                updates.1.post(icon, i18n::tr(title), i18n::tr(body));
            }
            write(&note("installed"), "");
            let done = matches!(state, State::Installed { .. });
            updates.set(kind, state);
            // What waited for the programs may go on now.
            if kind == Kind::Programs && done && updates.state(Kind::Zzzyra) == State::Waiting {
                updates.check();
            }
        });
    }

    fn follow(&self, kind: Kind, running: &AtomicBool) {
        let mut shown = None;
        while running.load(Ordering::Relaxed) {
            let percent = fs::read_to_string(backend().progress)
                .ok()
                .and_then(|text| text.trim().parse::<u32>().ok())
                .map(|percent| percent.min(100));
            if percent.is_some() && percent != shown {
                shown = percent;
                self.set(kind, State::Installing(percent));
            }
            thread::sleep(Duration::from_millis(300));
        }
    }

    /// Turns the daily installation on or off when `value` asks for it. If it
    /// cannot, the setting goes back to `before`.
    pub fn choose(&self, before: usize, value: usize) {
        let wanted = value == AUTOMATIC;
        let updates = self.clone();
        thread::spawn(move || {
            if automatic() == wanted {
                return;
            }
            let answer = elevated(&["--automatic", if wanted { "on" } else { "off" }]);
            if !matches!(answer, Ok(0)) {
                eprintln!("automatic updates did not change: {answer:?}");
                settings::UPDATES.set(before);
                if let Err(error) = settings::save() {
                    eprintln!("failed to save settings: {error}");
                }
                updates.1.post(
                    "warning",
                    i18n::tr("Automatic updates did not change"),
                    i18n::tr("The administrator password is needed."),
                );
            }
            updates.set(Kind::Zzzyra, updates.state(Kind::Zzzyra));
        });
    }

    fn watch(&self) {
        self.tell_installed();
        if settings::UPDATES.get() != REMIND || recent(&note("checked"), DAY) {
            return;
        }
        if !self.begin(Kind::Zzzyra, State::Checking) {
            return;
        }
        let state = look();
        if !matches!(state, State::Failed(_)) {
            write(&note("checked"), "");
        }
        if let State::Available(packages) = &state {
            let versions: Vec<_> = packages
                .iter()
                .map(|package| format!("{} {}", package.name, package.new))
                .collect();
            let versions = versions.join(", ");
            // Once for each version.
            if fs::read_to_string(note("told")).ok().as_ref() != Some(&versions) {
                self.1.post(
                    "info",
                    i18n::tr("There is a new version"),
                    &i18n::fill("{}. Install it in Settings > Updates.", &[&versions]),
                );
                write(&note("told"), &versions);
            }
        }
        self.set(Kind::Zzzyra, state);
    }

    /// What the daily installation did, once.
    fn tell_installed(&self) {
        let Ok(time) = fs::metadata(Kind::Zzzyra.report()).and_then(|data| data.modified()) else {
            return;
        };
        let seen = fs::metadata(note("installed")).and_then(|data| data.modified());
        if seen.is_ok_and(|seen| seen >= time) {
            return;
        }
        let report = fs::read_to_string(Kind::Zzzyra.report()).unwrap_or_default();
        write(&note("installed"), "");
        // One asked for on the page was already seen there.
        if settings::UPDATES.get() != AUTOMATIC {
            return;
        }
        // Without a connection it fails every day, which is not worth a word.
        let state = result(Kind::Zzzyra, &report);
        if !matches!(state, State::Failed(_))
            && let Some((icon, title, body)) = notice(Kind::Zzzyra, &state)
        {
            self.1.post(icon, i18n::tr(title), i18n::tr(body));
        }
    }
}

/// What the service wrote, if it wrote it now.
fn outcome(kind: Kind, started: SystemTime) -> State {
    let written = fs::metadata(kind.report()).and_then(|data| data.modified());
    // The clock of files is a little behind the other one.
    let started = started - Duration::from_secs(1);
    if !written.is_ok_and(|time| time >= started) {
        return State::Failed(FAILED);
    }
    result(kind, &fs::read_to_string(kind.report()).unwrap_or_default())
}

const FAILED: &str = "The update failed. Nothing may have changed.";

fn result(kind: Kind, report: &str) -> State {
    let mut lines = report.lines();
    match lines.next() {
        Some("installed") => State::Installed {
            restart: match kind {
                Kind::Zzzyra => lines.any(|line| line.starts_with("lume ")),
                Kind::Programs => lines.any(|line| line == "restart"),
            },
        },
        Some("current") => State::Current,
        Some("waiting") => State::Waiting,
        _ => State::Failed(FAILED),
    }
}

/// The icon, title and text that tell how it ended.
fn notice(kind: Kind, state: &State) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match (kind, state) {
        (Kind::Zzzyra, State::Installed { restart }) => (
            "info",
            if zzzyra() {
                "Zzzyra was updated"
            } else {
                "Lume was updated"
            },
            if *restart {
                "Sign out to start the new version of Lume."
            } else {
                "Everything is ready."
            },
        ),
        (Kind::Programs, State::Installed { restart }) => (
            "info",
            "Programs were updated",
            if *restart {
                "Restart the computer to finish."
            } else {
                "Everything is ready."
            },
        ),
        (_, State::Waiting) => (
            "info",
            "There is a new version",
            "Update programs and kernel first, in Settings > Updates.",
        ),
        (_, State::Failed(error)) => ("warning", "The update did not finish", error),
        _ => return None,
    })
}

fn look() -> State {
    let output = Command::new(backend().program)
        .arg("--check")
        .stdin(Stdio::null())
        .output();
    match output {
        Ok(output) if output.status.success() => {
            let packages = packages(&String::from_utf8_lossy(&output.stdout));
            if packages.is_empty() {
                State::Current
            } else {
                State::Available(packages)
            }
        }
        Ok(output) => {
            eprint!("{}", String::from_utf8_lossy(&output.stderr));
            State::Failed("Could not check. Is there an internet connection?")
        }
        Err(error) => {
            eprintln!("update: {error}");
            State::Failed("Could not check. Is there an internet connection?")
        }
    }
}

fn packages(text: &str) -> Vec<Package> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split(' ').map(str::to_string);
            let package = Package {
                name: words.next()?,
                current: words.next()?,
                new: words.next()?,
            };
            words.next().is_none().then_some(package)
        })
        .collect()
}

fn elevated(arguments: &[&str]) -> io::Result<i32> {
    let output = Command::new("pkexec")
        .arg(backend().program)
        .args(arguments)
        .stdin(Stdio::null())
        .output()?;
    if !output.status.success() {
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
    }
    Ok(output.status.code().unwrap_or(1))
}

fn automatic() -> bool {
    Command::new("systemctl")
        .args(["is-enabled", "--quiet", backend().timer])
        .status()
        .is_ok_and(|status| status.success())
}

/// A small file that remembers what was already done.
fn note(name: &str) -> PathBuf {
    settings::directory().join(format!("update-{name}"))
}

fn write(path: &Path, text: &str) {
    if let Err(error) = fs::write(path, text) {
        eprintln!("update: {}: {error}", path.display());
    }
}

fn recent(path: &Path, period: Duration) -> bool {
    fs::metadata(path)
        .and_then(|data| data.modified())
        .is_ok_and(|time| {
            // One from the future, by a wrong clock, does not count.
            SystemTime::now()
                .duration_since(time)
                .is_ok_and(|age| age < period)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_lines_are_packages() {
        let found = packages("lume 0.1.0-17 0.1.0-18\nnoise\nzzzyra-system 1 2 3\n");
        assert_eq!(
            found,
            [Package {
                name: "lume".into(),
                current: "0.1.0-17".into(),
                new: "0.1.0-18".into(),
            }]
        );
        assert!(packages("").is_empty());
    }

    #[test]
    fn the_report_says_what_is_left_to_do() {
        let lume = result(
            Kind::Zzzyra,
            "installed\nzzzyra-system 1 -> 2\nlume 1 -> 2\n",
        );
        assert_eq!(lume, State::Installed { restart: true });
        assert!(notice(Kind::Zzzyra, &lume).unwrap().2.contains("Sign out"));
        let system = result(Kind::Zzzyra, "installed\nzzzyra-system 1 -> 2\n");
        assert_eq!(system, State::Installed { restart: false });
        let kernel = result(Kind::Programs, "installed\nrestart\n");
        assert!(
            notice(Kind::Programs, &kernel)
                .unwrap()
                .2
                .contains("Restart")
        );
        assert_eq!(result(Kind::Zzzyra, "waiting\n"), State::Waiting);
        assert_eq!(
            notice(Kind::Zzzyra, &result(Kind::Zzzyra, "current\n")),
            None
        );
        assert!(matches!(result(Kind::Programs, ""), State::Failed(_)));
    }
}
