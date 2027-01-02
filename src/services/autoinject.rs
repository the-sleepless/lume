//! "Auto inject": a library of the user's loaded into an application every time
//! Lume opens it, with `LD_PRELOAD`.
//!
//! The list and the copies of the libraries belong to root, changed only by the
//! helper with the administrator's password: any program can write to the
//! user's own settings. A library is checked before it is kept, and loaded
//! from the copy, which nobody but root can swap.

use std::{
    collections::HashSet,
    fs,
    io::{self, Read, Write},
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use crate::{
    core::wake::wake,
    i18n,
    services::{development::HELPER, dirs, sync::lock},
};

const CONFIG: &str = "/etc/lume/inject";
const STORE: &str = "/var/lib/lume/.libraries";
/// Libraries the system ships, as `<application>/<name>.so`, loaded whatever
/// the switch says: only the package puts files there.
const SYSTEM: &str = "/usr/lib/lume/libraries";
/// Loaded before the libraries, it keeps them out of what the application runs
/// (`gate/lume-gate.c`).
const GATE: &str = "/usr/lib/lume/lume-gate.so";
/// More is not a library somebody wrote to change an application.
pub const LARGEST: u64 = 64 * 1024 * 1024;
/// How long the application has to stay open with the library in it.
const TRIAL: Duration = Duration::from_secs(5);
/// Time to appear in the memory of a program, which some start through scripts.
const POLL: Duration = Duration::from_millis(100);

#[derive(Default)]
struct State {
    on: bool,
    /// Application (its desktop file, without the ending) and the file's name.
    libraries: Vec<(String, String)>,
    /// The ones of the system, by application.
    system: Vec<(String, PathBuf)>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// Applications that must not get code, as the compositor tells them.
static BLOCKED: Mutex<Option<HashSet<String>>> = Mutex::new(None);

fn user() -> Option<u32> {
    fs::metadata("/proc/self").ok().map(|data| data.uid())
}

/// A file of root's that nobody else can change.
fn trusted(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|data| {
        data.is_file() && data.uid() == 0 && data.permissions().mode() & 0o022 == 0
    })
}

fn parsed(content: &str) -> State {
    let mut state = State::default();
    for line in content.lines() {
        match line.split_once('=') {
            Some(("on", value)) => state.on = value == "1",
            Some(("library", value)) => {
                if let Some((app, name)) = value.split_once('/') {
                    state.libraries.push((app.to_string(), name.to_string()));
                }
            }
            _ => {}
        }
    }
    state
}

/// Reads the list again: after the helper changed it, and when Lume starts.
pub fn read() {
    let content = user()
        .map(|user| Path::new(CONFIG).join(user.to_string()))
        .filter(|path| trusted(path))
        .and_then(|path| fs::read_to_string(path).ok())
        .unwrap_or_default();
    let mut state = parsed(&content);
    state.system = shipped(Path::new(SYSTEM), trusted);
    *lock(&STATE) = Some(state);
}

/// The libraries under `folder`, in a stable order. A name that would change
/// the meaning of `LD_PRELOAD` or of the command is left out.
fn shipped(folder: &Path, trusted: fn(&Path) -> bool) -> Vec<(String, PathBuf)> {
    let plain = |path: &Path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(plain_name)
    };
    let inside = |folder: &Path| {
        fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| plain(path))
            .collect::<Vec<_>>()
    };
    let mut found = Vec::new();
    for app in inside(folder) {
        let Some(id) = app.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        for library in inside(&app) {
            if library.extension().is_some_and(|ending| ending == "so") && trusted(&library) {
                found.push((id.to_string(), library));
            }
        }
    }
    found.sort();
    found
}

/// The system's libraries: application and file.
pub fn system() -> Vec<(String, PathBuf)> {
    with_state(|state| state.system.clone())
}

fn with_state<T>(ask: impl FnOnce(&State) -> T) -> T {
    ask(lock(&STATE).get_or_insert_default())
}

pub fn on() -> bool {
    with_state(|state| state.on)
}

pub fn libraries() -> Vec<(String, String)> {
    with_state(|state| state.libraries.clone())
}

/// The application's id as the list keeps it.
pub fn bare(id: &str) -> &str {
    id.strip_suffix(".desktop").unwrap_or(id)
}

/// The kept copy of an application's library.
pub fn copy(app: &str) -> Option<PathBuf> {
    let path = Path::new(STORE)
        .join(user()?.to_string())
        .join(format!("{}.so", bare(app)));
    trusted(&path).then_some(path)
}

pub fn set_blocked(apps: HashSet<String>) {
    *lock(&BLOCKED) = Some(apps);
}

/// The command with the application's libraries put in, the system's first,
/// when it may have any.
pub fn preloaded(id: &str, exec: String) -> String {
    let app = bare(id);
    let (mut paths, wanted) = with_state(|state| {
        let system: Vec<PathBuf> = state
            .system
            .iter()
            .filter(|(listed, _)| listed == app)
            .map(|(_, path)| path.clone())
            .collect();
        let own = state.on && state.libraries.iter().any(|(listed, _)| listed == app);
        (system, own)
    });
    if wanted {
        paths.extend(copy(app));
    }
    if paths.is_empty() || lock(&BLOCKED).as_ref().is_some_and(|set| set.contains(app)) {
        return exec;
    }
    format!("env LD_PRELOAD={} {exec}", joined(&paths))
}

/// Paths as `LD_PRELOAD` takes them, behind the gate where it is installed.
pub fn joined(paths: &[PathBuf]) -> String {
    let gate = Some(PathBuf::from(GATE)).filter(|path| trusted(path));
    gate.iter()
        .chain(paths)
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(":")
}

/// A change to the list that needs no library: turning it on or off, or taking
/// an application off. Only turning on asks for the password.
pub fn change(arguments: Vec<String>) -> mpsc::Receiver<bool> {
    run_helper(arguments, Vec::new())
}

/// Keeps a library that passed the check.
pub fn keep(app: &str, name: &str, bytes: Arc<Vec<u8>>) -> mpsc::Receiver<bool> {
    let arguments = vec![
        "library".to_string(),
        bare(app).to_string(),
        name.to_string(),
        bytes.len().to_string(),
    ];
    run_helper(arguments, bytes.to_vec())
}

fn run_helper(arguments: Vec<String>, input: Vec<u8>) -> mpsc::Receiver<bool> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let done = helper(&arguments, &input).unwrap_or_else(|error| {
            eprintln!("auto inject: {error}");
            false
        });
        read();
        let _ = sender.send(done);
        wake();
    });
    receiver
}

fn helper(arguments: &[String], input: &[u8]) -> io::Result<bool> {
    let mut child = Command::new("pkexec")
        .arg(HELPER)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        // A refused password closes the pipe: the status says what happened.
        let _ = stdin.write_all(input);
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
    }
    Ok(output.status.success())
}

/// The applications that have a library, the user's or the system's.
pub fn receivers() -> HashSet<String> {
    with_state(|state| {
        let own = state.libraries.iter().map(|(app, _)| app.clone());
        own.chain(state.system.iter().map(|(app, _)| app.clone()))
            .collect()
    })
}

/// Listed applications whose copy is gone or misses a library of the system.
pub fn broken() -> Vec<String> {
    libraries()
        .into_iter()
        .map(|(app, _)| app)
        .filter(|app| {
            let Some(path) = copy(app) else {
                return true;
            };
            !Command::new("ldd")
                .arg(path)
                .env("LC_ALL", "C")
                .env_remove("LD_PRELOAD")
                .output()
                .is_ok_and(|output| {
                    output.status.success()
                        && !String::from_utf8_lossy(&output.stdout).contains("not found")
                })
        })
        .collect()
}

/// How a line of the check is shown.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    /// Something that is being done.
    Step,
    Passed,
    Failed,
    /// What to do about a failure.
    Advice,
}

pub enum Event {
    Line(Kind, String),
    /// How far the check is, from 0 to 100.
    Progress(u32),
    /// The library passed: these are the bytes that did.
    Passed(Arc<Vec<u8>>),
    Failed,
}

/// A check in progress. Dropping it ends the trial.
pub struct Check {
    pub events: mpsc::Receiver<Event>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Check {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

/// Where a library is copied to be tried, apart from the one of the user, which
/// can change during the check. Made anew for each try.
pub fn trial_path(name: &str) -> PathBuf {
    static NUMBER: AtomicU32 = AtomicU32::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::data().join("lume"));
    base.join(format!("lume-inject-{}-{number}", std::process::id()))
        .join(name)
}

/// Whether a name can be told to the helper and put in a command.
pub fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c))
}

/// Checks a library in a thread. `allowed` is why the application may not get
/// code, if it may not; `trial` opens the application with the library at
/// `staged`.
pub fn check(
    source: PathBuf,
    staged: PathBuf,
    app: String,
    allowed: Result<(), String>,
    trial: Command,
) -> Check {
    let (sender, events) = mpsc::channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    let stop = cancelled.clone();
    thread::spawn(move || {
        let job = Job {
            sender,
            cancelled: stop,
        };
        let result = job.run(&source, &staged, &app, allowed, trial);
        if let Some(folder) = staged.parent() {
            let _ = fs::remove_dir_all(folder);
        }
        match result {
            Ok(bytes) => job.send(Event::Passed(Arc::new(bytes))),
            Err(Stop::Cancelled) => {}
            Err(Stop::Failed(line, advice)) => {
                job.line(Kind::Failed, line);
                job.line(Kind::Advice, advice);
                job.send(Event::Failed);
            }
        }
    });
    Check { events, cancelled }
}

enum Stop {
    Cancelled,
    Failed(String, String),
}

fn failed(line: impl Into<String>, advice: &str) -> Stop {
    Stop::Failed(line.into(), i18n::tr(advice).to_string())
}

struct Job {
    sender: mpsc::Sender<Event>,
    cancelled: Arc<AtomicBool>,
}

impl Job {
    fn send(&self, event: Event) {
        let _ = self.sender.send(event);
        wake();
    }

    fn line(&self, kind: Kind, text: String) {
        self.send(Event::Line(kind, text));
    }

    fn step(&self, text: &str, values: &[&str]) {
        self.line(Kind::Step, i18n::fill(text, values));
    }

    fn passed(&self, text: &str, values: &[&str]) {
        self.line(Kind::Passed, i18n::fill(text, values));
    }

    fn live(&self) -> Result<(), Stop> {
        if self.cancelled.load(Ordering::Relaxed) {
            Err(Stop::Cancelled)
        } else {
            Ok(())
        }
    }

    fn run(
        &self,
        source: &Path,
        staged: &Path,
        app: &str,
        allowed: Result<(), String>,
        trial: Command,
    ) -> Result<Vec<u8>, Stop> {
        let name = source
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| plain_name(name))
            .ok_or_else(|| {
                failed(
                    i18n::tr("The file name has unusual characters"),
                    "Rename it with only letters, digits and ._+- and choose it again.",
                )
            })?;
        let bytes = read_library(source)?;
        let size = (bytes.len() as u64).div_ceil(1024).to_string();
        self.step("reading {} ({} KB)", &[name, &size]);
        elf_fits(&bytes)?;
        self.passed("64-bit ELF library for x86-64", &[]);
        self.send(Event::Progress(20));
        self.live()?;

        stage(staged, &bytes).map_err(|error| {
            failed(
                i18n::fill("Could not prepare the test: {}", &[&error.to_string()]),
                "Free some space and try again.",
            )
        })?;
        self.step("looking for dependencies", &[]);
        self.dependencies(staged)?;
        self.send(Event::Progress(50));
        self.live()?;

        allowed.map_err(|reason| {
            failed(
                i18n::tr(&reason),
                "This application cannot get a library. Choose another one.",
            )
        })?;
        self.passed("{} may receive a library", &[app]);
        self.send(Event::Progress(60));
        self.live()?;

        self.step("opening a test of {}", &[app]);
        self.try_out(staged, app, trial)?;
        self.send(Event::Progress(100));
        self.line(Kind::Passed, i18n::tr("Compatible.").to_string());
        Ok(bytes)
    }

    fn dependencies(&self, staged: &Path) -> Result<(), Stop> {
        let output = Command::new("ldd")
            .arg(staged)
            .env("LC_ALL", "C")
            .env_remove("LD_PRELOAD")
            .stdin(Stdio::null())
            .output()
            .map_err(|error| {
                failed(
                    i18n::fill("Could not run ldd: {}", &[&error.to_string()]),
                    "Install glibc again and choose the library again.",
                )
            })?;
        let text = String::from_utf8_lossy(&output.stdout);
        if !output.status.success() {
            return Err(failed(
                i18n::tr("The loader refuses this file"),
                "Build it again as a shared library and choose it again.",
            ));
        }
        let mut found = 0;
        for (name, path) in dependencies(&text) {
            match path {
                Some(path) => {
                    found += 1;
                    self.line(Kind::Passed, format!("{name} → {path}"));
                }
                None => {
                    return Err(Stop::Failed(
                        i18n::fill("{} → not found", &[name]),
                        i18n::fill(
                            "Install the package that brings {} and choose the library again.",
                            &[name],
                        ),
                    ));
                }
            }
        }
        self.passed("dependencies found: {}", &[&found.to_string()]);
        Ok(())
    }

    /// Opens the application with the library and watches it for a while.
    fn try_out(&self, staged: &Path, app: &str, mut trial: Command) -> Result<(), Stop> {
        trial
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = trial.spawn().map_err(|error| {
            failed(
                i18n::fill("Could not open {}: {}", &[app, &error.to_string()]),
                "Open it once from the menu and try again.",
            )
        })?;
        let result = self.watch(staged, app, &mut child);
        end(&mut child, staged);
        result
    }

    fn watch(&self, staged: &Path, app: &str, child: &mut Child) -> Result<(), Stop> {
        let start = Instant::now();
        let mut loaded = false;
        while start.elapsed() < TRIAL {
            self.live()?;
            let present = !holders(staged).is_empty();
            if present && !loaded {
                loaded = true;
                self.passed("library loaded", &[]);
                self.send(Event::Progress(70));
            }
            let ended = child.try_wait().ok().flatten().is_some();
            if ended && !present {
                return Err(if loaded {
                    failed(
                        i18n::fill("{} closed with the library in it", &[app]),
                        "The library is not compatible with this application.",
                    )
                } else {
                    failed(
                        i18n::fill("{} closed before loading the library", &[app]),
                        "Close its open windows and try again. Some applications cannot load one.",
                    )
                });
            }
            thread::sleep(POLL);
        }
        if !loaded {
            return Err(failed(
                i18n::fill("{} did not load the library", &[app]),
                "It may be a script or a sandboxed program that drops it. Choose another one.",
            ));
        }
        self.passed("the application stayed open for {} s", &["5"]);
        self.passed("test closed", &[]);
        Ok(())
    }
}

/// Ends the trial with all that it started, including what left its group.
fn end(child: &mut Child, staged: &Path) {
    let group = child.id();
    let _ = Command::new("kill")
        .args(["-TERM", "--", &format!("-{group}")])
        .stderr(Stdio::null())
        .status();
    thread::sleep(Duration::from_millis(500));
    let _ = Command::new("kill")
        .args(["-KILL", "--", &format!("-{group}")])
        .stderr(Stdio::null())
        .status();
    // What started a group of its own still has the file of this test.
    for pid in holders(staged) {
        let _ = Command::new("kill")
            .args(["-KILL", &pid.to_string()])
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.wait();
}

/// The processes that have the file in memory.
fn holders(path: &Path) -> Vec<u32> {
    let Some(wanted) = path.to_str() else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            fs::read_to_string(format!("/proc/{pid}/maps")).is_ok_and(|maps| maps.contains(wanted))
        })
        .collect()
}

fn read_library(source: &Path) -> Result<Vec<u8>, Stop> {
    let cannot = |error: io::Error| {
        failed(
            i18n::fill("Could not read the file: {}", &[&error.to_string()]),
            "Choose a file you can read.",
        )
    };
    let file = fs::File::open(source).map_err(cannot)?;
    if !file.metadata().map_err(cannot)?.is_file() {
        return Err(failed(
            i18n::tr("That is not a file"),
            "Choose a .so library.",
        ));
    }
    let mut bytes = Vec::new();
    file.take(LARGEST + 1)
        .read_to_end(&mut bytes)
        .map_err(cannot)?;
    if bytes.len() as u64 > LARGEST {
        return Err(failed(
            i18n::tr("The file is larger than 64 MB"),
            "Choose a smaller library.",
        ));
    }
    Ok(bytes)
}

fn elf_fits(bytes: &[u8]) -> Result<(), Stop> {
    let field = |at: usize| {
        bytes
            .get(at..at + 2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
    };
    if !bytes.starts_with(b"\x7fELF") {
        return Err(failed(
            i18n::tr("That is not a library"),
            "Choose a .so built for Linux.",
        ));
    }
    // Class 2 is 64 bits, type 3 a shared object and machine 62 x86-64.
    if bytes.get(4) != Some(&2) || field(18) != Some(62) {
        return Err(failed(
            i18n::tr("It is not built for 64-bit x86"),
            "Build it for x86-64 and choose it again.",
        ));
    }
    if field(16) != Some(3) {
        return Err(failed(
            i18n::tr("It is a program, not a shared library"),
            "Build it with -shared and choose it again.",
        ));
    }
    Ok(())
}

fn stage(staged: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(folder) = staged.parent() {
        fs::create_dir_all(folder)?;
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
    }
    fs::write(staged, bytes)?;
    fs::set_permissions(staged, fs::Permissions::from_mode(0o755))
}

/// What `ldd` tells: each name with where it was found, if it was.
fn dependencies(output: &str) -> Vec<(&str, Option<&str>)> {
    output
        .lines()
        .filter_map(|line| {
            let (name, rest) = line.trim().split_once(" => ")?;
            if rest.starts_with("not found") {
                return Some((name, None));
            }
            let path = rest.split_once(" (").map_or(rest, |(path, _)| path);
            Some((name, Some(path)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_of_root_is_read() {
        let state = parsed("on=1\nlibrary=mpv/libfps.so\nlibrary=broken\n");
        assert!(state.on);
        assert_eq!(state.libraries, [("mpv".into(), "libfps.so".into())]);
        assert!(!parsed("").on);
    }

    #[test]
    fn only_64_bit_x86_libraries_fit() {
        let mut elf = [0u8; 20];
        elf[..4].copy_from_slice(b"\x7fELF");
        elf[4] = 2;
        elf[16] = 3;
        elf[18] = 62;
        assert!(elf_fits(&elf).is_ok());
        elf[4] = 1;
        assert!(elf_fits(&elf).is_err());
        elf[4] = 2;
        elf[16] = 2;
        assert!(elf_fits(&elf).is_err());
        assert!(elf_fits(b"#!/bin/sh").is_err());
    }

    #[test]
    fn dependencies_are_told_apart() {
        let found = dependencies(
            "\tlinux-vdso.so.1 (0x1)\n\tlibc.so.6 => /usr/lib/libc.so.6 (0x2)\n\tlibfoo.so.2 => not found\n",
        );
        assert_eq!(
            found,
            [
                ("libc.so.6", Some("/usr/lib/libc.so.6")),
                ("libfoo.so.2", None)
            ]
        );
    }

    #[test]
    fn only_plain_names_are_taken() {
        assert!(plain_name("libfps.so.1"));
        assert!(!plain_name("my lib.so"));
        assert!(!plain_name("a/b.so"));
        assert!(!plain_name(""));
    }

    #[test]
    fn the_system_libraries_are_the_ones_filed_under_an_application() {
        let folder = std::env::temp_dir().join(format!("lume-shipped-{}", std::process::id()));
        let app = folder.join("org.kde.konsole");
        fs::create_dir_all(&app).unwrap();
        for name in ["theme.so", "a.so", "notes.txt", "with space.so", "x:y.so"] {
            fs::write(app.join(name), "").unwrap();
        }
        fs::write(folder.join("loose.so"), "").unwrap();
        let found: Vec<_> = shipped(&folder, |_| true)
            .into_iter()
            .map(|(app, path)| (app, path.file_name().unwrap().to_owned()))
            .collect();
        assert_eq!(shipped(&folder, |_| false), Vec::new());
        assert_eq!(shipped(&folder.join("missing"), |_| true), Vec::new());
        fs::remove_dir_all(&folder).unwrap();
        let konsole = |name: &str| ("org.kde.konsole".to_string(), name.into());
        assert_eq!(found, [konsole("a.so"), konsole("theme.so")]);
    }
}
