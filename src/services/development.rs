//! What assistants may do, and the socket they come through. The permissions
//! are kept in a file of root's, which only the administrator's password
//! changes. Everything asked for is decided in `core::development`.

use std::{
    collections::{HashMap, VecDeque},
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

use serde_json::{Value, json};

use crate::{
    core::wake::wake,
    services::{
        elements::Place,
        process::nested,
        settings::{self, Setting},
    },
};

pub const HELPER: &str = "/usr/lib/lume/development";
const FOLDER: &str = "/etc/lume/development";
const SOCKET: &str = "lume-mcp.sock";
/// Connections at the same time.
const MOST: usize = 4;
/// Requests of one connection at the same time; more is a program out of control.
const OPEN: usize = 16;
const LONGEST: u64 = 1024 * 1024;
/// Entries of the log that the page shows.
const SHOWN: usize = 8;
/// The log starts again after this size, keeping the one before.
const LOG_LIMIT: u64 = 1024 * 1024;

/// What an assistant may be allowed to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Permission {
    Logs,
    State,
    Screen,
    Applications,
    Elements,
    Input,
    ForceInput,
    Settings,
    Commands,
    Injection,
    Administrator,
}

/// With its name in the file, its setting, its title and what it gives.
pub const PERMISSIONS: [(Permission, &str, &Setting, &str, &str); 11] = [
    (
        Permission::Logs,
        "logs",
        &settings::DEV_LOGS,
        "Logs",
        "The journal, the log of Lume and crashes",
    ),
    (
        Permission::State,
        "state",
        &settings::DEV_STATE,
        "State",
        "Windows, screens, settings and usage",
    ),
    (
        Permission::Screen,
        "screen",
        &settings::DEV_SCREEN,
        "Screen",
        "Pictures of a screen or window",
    ),
    (
        Permission::Applications,
        "applications",
        &settings::DEV_APPLICATIONS,
        "Applications",
        "Open, focus, move and close windows",
    ),
    (
        Permission::Elements,
        "elements",
        &settings::DEV_ELEMENTS,
        "Elements",
        "Read the buttons, fields and texts of windows",
    ),
    (
        Permission::Input,
        "input",
        &settings::DEV_INPUT,
        "Input",
        "Keys, text and pointer: all you can do with them",
    ),
    (
        Permission::ForceInput,
        "force-input",
        &settings::DEV_FORCE_INPUT,
        "Force input",
        "Your mouse and keyboard do not stop it. The shortcut that cuts it still does",
    ),
    (
        Permission::Settings,
        "settings",
        &settings::DEV_SETTINGS,
        "Settings",
        "Change the settings, except this page",
    ),
    (
        Permission::Commands,
        "commands",
        &settings::DEV_COMMANDS,
        "Commands",
        "Run any program as you",
    ),
    (
        Permission::Injection,
        "injection",
        &settings::DEV_INJECTION,
        "Code injection",
        "Runs code inside another program",
    ),
    (
        Permission::Administrator,
        "administrator",
        &settings::DEV_ADMINISTRATOR,
        "Administrator",
        "Commands as root. Allow wants no password",
    ),
];

pub const INJECTION: usize = 9;

/// The other values of the file.
const OTHERS: [(&str, &Setting); 5] = [
    ("on", &settings::DEVELOPMENT),
    ("server", &settings::DEV_SERVER),
    ("time", &settings::DEV_TIME),
    ("injection-time", &settings::DEV_INJECTION_TIME),
    ("administrator-time", &settings::DEV_ADMINISTRATOR_TIME),
];

impl Permission {
    pub fn index(self) -> usize {
        self as usize
    }

    /// 0 is off, 1 asks and 2 allows.
    pub fn level(self) -> usize {
        PERMISSIONS[self.index()].2.get()
    }

    pub fn title(self) -> &'static str {
        PERMISSIONS[self.index()].3
    }
}

fn values() -> impl Iterator<Item = (&'static str, &'static Setting)> {
    OTHERS
        .into_iter()
        .chain(PERMISSIONS.into_iter().map(|entry| (entry.1, entry.2)))
}

/// Kept out of the user's own settings, where any program could change it.
pub fn guarded(key: &str) -> bool {
    key == settings::DEVELOPMENT.key || key.starts_with("development-")
}

/// How long something chosen in a time setting lasts. `None` has no end.
pub fn lasts(setting: &Setting) -> Option<Duration> {
    const MINUTE: u64 = 60;
    match setting.get() {
        1 => Some(Duration::from_secs(30 * MINUTE)),
        2 => Some(Duration::from_secs(60 * MINUTE)),
        3 => Some(Duration::from_secs(240 * MINUTE)),
        _ => None,
    }
}

/// The value of a time setting that ends with the session.
const SESSION: usize = 4;

pub fn supported() -> bool {
    Path::new(HELPER).exists()
}

fn file() -> Option<PathBuf> {
    let user = fs::metadata("/proc/self").ok()?.uid();
    Some(Path::new(FOLDER).join(user.to_string()))
}

/// Reads the file into the settings. Anything wrong with it is all off.
fn read() {
    let content = file()
        .filter(|path| {
            fs::symlink_metadata(path).is_ok_and(|data| {
                data.is_file() && data.uid() == 0 && data.permissions().mode() & 0o022 == 0
            })
        })
        .and_then(|path| fs::read_to_string(path).ok())
        .unwrap_or_default();
    for (key, setting) in values() {
        setting.set(value_in(&content, key).unwrap_or(setting.default_value()));
    }
    *lock(&PROGRAMS) = programs_in(&content);
    *lock(&GAMES) = games_in(&content);
}

/// The games that the user marked as offline: only into those goes code.
static GAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn games_in(content: &str) -> Vec<String> {
    let lines = content.lines().filter_map(|line| line.split_once('='));
    lines
        .filter(|(name, app)| *name == "game" && !app.is_empty())
        .map(|(_, app)| app.to_string())
        .collect()
}

pub fn games() -> Vec<String> {
    lock(&GAMES).clone()
}

/// The programs that connect without a question.
static PROGRAMS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn programs_in(content: &str) -> Vec<String> {
    let lines = content.lines().filter_map(|line| line.split_once('='));
    lines
        .filter(|(name, path)| *name == "program" && path.starts_with('/'))
        .map(|(_, path)| path.to_string())
        .collect()
}

pub fn programs() -> Vec<String> {
    lock(&PROGRAMS).clone()
}

fn value_in(content: &str, key: &str) -> Option<usize> {
    content
        .lines()
        .filter_map(|line| line.split_once('='))
        .find(|(name, _)| *name == key)
        .and_then(|(_, value)| value.parse().ok())
}

/// A program at the other end of the socket.
#[derive(Clone)]
pub struct Client {
    pub id: u32,
    pub pid: i32,
    pub name: String,
    /// What the user can remember it by.
    pub program: Option<String>,
    pub since: Instant,
    pub last: String,
    stream: Arc<UnixStream>,
}

/// How a request is going, for those who only have to know that.
#[derive(Default)]
pub struct Ticket {
    cancelled: AtomicBool,
    done: AtomicBool,
}

impl Ticket {
    /// Nobody waits for the answer any more: what it started has to stop.
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn done(&self) -> bool {
        self.done.load(Ordering::Relaxed)
    }
}

/// An answer on its way to the program, with the line for the log.
struct Reply {
    /// What the program called the request, sent back as it came.
    id: Value,
    told: String,
    answer: Value,
}

pub struct Request {
    pub client: u32,
    pub tool: String,
    pub arguments: Value,
    pub ticket: Arc<Ticket>,
    pub since: Instant,
    id: Value,
    reply: mpsc::Sender<Reply>,
}

impl Request {
    fn send(&self, answer: Value) {
        // Only the first answer counts.
        if self.ticket.done.swap(true, Ordering::Relaxed) {
            return;
        }
        let _ = self.reply.send(Reply {
            id: self.id.clone(),
            told: summary(&self.tool, &self.arguments),
            answer,
        });
        // The next one may be waiting for this one to end.
        wake();
    }

    pub fn answer(&self, value: Value) {
        self.send(json!({ "ok": value }));
    }

    pub fn refuse(&self, reason: &str) {
        self.send(json!({ "error": reason }));
    }

    #[cfg(test)]
    pub fn for_test() -> Self {
        Self {
            client: 0,
            tool: String::new(),
            arguments: Value::Null,
            ticket: Arc::default(),
            id: Value::Null,
            reply: mpsc::channel().0,
            since: Instant::now(),
        }
    }

    /// Whether it asks for its input to go on whatever the user touches.
    pub fn forced(&self) -> bool {
        matches!(
            self.tool.as_str(),
            "pointer" | "keys" | "text" | "click" | "fill" | "choose"
        ) && self.arguments["force"] == true
    }

    /// Refuses, and ends the connection once that was said.
    pub fn dismiss(&self, reason: &str) {
        self.send(json!({ "error": reason, "closed": true }));
    }
}

/// Whoever dropped it, the program does not wait for ever.
impl Drop for Request {
    fn drop(&mut self) {
        self.refuse("Lume did not answer");
    }
}

/// A line of the log. The page shows it in the language of the user.
#[derive(Clone)]
pub struct Entry {
    pub program: String,
    pub action: String,
    pub result: &'static str,
}

pub enum Event {
    Asked(Request),
    /// Some requests were cancelled, as their tickets tell.
    Cancelled,
    Left(u32),
    /// Where the element of a request is, inside its window.
    Placed(Request, u32, Result<Place, String>),
    /// Whether the text of a request would go to a password field.
    Looked(Request, bool),
}

struct Server {
    since: Instant,
    open: Arc<AtomicBool>,
    path: PathBuf,
}

#[derive(Default)]
struct Shared {
    clients: Vec<Client>,
    log: VecDeque<Entry>,
    /// Lines equal to the last one, still not in the file.
    repeated: usize,
    revision: u64,
}

pub struct Development {
    shared: Arc<Mutex<Shared>>,
    events: mpsc::Receiver<Event>,
    sender: mpsc::Sender<Event>,
    server: Option<Server>,
    /// Turned off here, before the file says so.
    halted: Arc<AtomicBool>,
    injecting: Option<Instant>,
    administrating: Option<Instant>,
    /// One inside another desktop leaves the assistants to that one.
    nested: bool,
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Development {
    pub fn new() -> Self {
        read();
        let (sender, events) = mpsc::channel();
        let development = Self {
            shared: Arc::default(),
            events,
            sender,
            server: None,
            halted: Arc::default(),
            injecting: None,
            administrating: None,
            nested: nested(),
        };
        if development.nested {
            return development;
        }
        // What was to end with the session before this one.
        if settings::DEV_SERVER.get() == 1 && settings::DEV_TIME.get() == SESSION {
            development.stop("server");
        }
        if settings::DEV_INJECTION.get() > 0 && settings::DEV_INJECTION_TIME.get() == SESSION {
            development.stop("injection");
        }
        if settings::DEV_ADMINISTRATOR.get() == 2
            && settings::DEV_ADMINISTRATOR_TIME.get() == SESSION
        {
            development.stop("administrator");
        }
        development
    }

    pub fn clients(&self) -> Vec<Client> {
        lock(&self.shared).clients.clone()
    }

    pub fn log(&self) -> Vec<Entry> {
        lock(&self.shared).log.iter().cloned().collect()
    }

    pub fn revision(&self) -> u64 {
        lock(&self.shared).revision
    }

    pub fn serving(&self) -> bool {
        self.server.is_some()
    }

    /// For what is found out in a thread and goes on in the compositor.
    pub fn sender(&self) -> mpsc::Sender<Event> {
        self.sender.clone()
    }

    pub fn next(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    /// Starts and ends the server and what has a time, as the settings say.
    pub fn sync(&mut self) {
        let on = settings::DEVELOPMENT.get() == 1 && !self.nested;
        let wanted = on && settings::DEV_SERVER.get() == 1 && !self.halted.load(Ordering::Relaxed);
        match &self.server {
            None if wanted => match self.listen() {
                Ok(server) => {
                    self.server = Some(server);
                    self.changed();
                }
                Err(error) => {
                    eprintln!("assistants cannot connect: {error}");
                    self.halted.store(true, Ordering::Relaxed);
                }
            },
            Some(_) if !wanted => self.close(),
            Some(server)
                if lasts(&settings::DEV_TIME)
                    .is_some_and(|time| server.since.elapsed() >= time) =>
            {
                log_line(&self.shared, "Lume", "Server", "its time ended", "");
                self.halt();
            }
            _ => {}
        }
        if on && settings::DEV_INJECTION.get() > 0 {
            let since = *self.injecting.get_or_insert_with(Instant::now);
            if lasts(&settings::DEV_INJECTION_TIME).is_some_and(|time| since.elapsed() >= time) {
                self.stop_injection();
            }
        } else {
            self.injecting = None;
        }
        if on && settings::DEV_ADMINISTRATOR.get() == 2 {
            let since = *self.administrating.get_or_insert_with(Instant::now);
            if lasts(&settings::DEV_ADMINISTRATOR_TIME).is_some_and(|time| since.elapsed() >= time)
            {
                log_line(&self.shared, "Lume", "Administrator", "its time ended", "");
                self.stop("administrator");
                self.changed();
            }
        } else {
            self.administrating = None;
        }
    }

    fn changed(&self) {
        lock(&self.shared).revision += 1;
        wake();
    }

    fn listen(&self) -> io::Result<Server> {
        let folder = std::env::var_os("XDG_RUNTIME_DIR")
            .ok_or_else(|| io::Error::other("XDG_RUNTIME_DIR is not set"))?;
        let path = PathBuf::from(folder).join(SOCKET);
        // Left by a session that did not end well.
        let _ = fs::remove_file(&path);
        let listener = UnixListener::bind(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        let open = Arc::new(AtomicBool::new(true));
        let (shared, sender, listening) = (self.shared.clone(), self.sender.clone(), open.clone());
        thread::spawn(move || {
            static NEXT: AtomicU32 = AtomicU32::new(1);
            for stream in listener.incoming() {
                if !listening.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(stream) = stream else {
                    continue;
                };
                let id = NEXT.fetch_add(1, Ordering::Relaxed);
                let (shared, sender) = (shared.clone(), sender.clone());
                thread::spawn(move || {
                    if let Err(error) = serve(id, stream, &shared, &sender) {
                        eprintln!("assistant: {error}");
                    }
                    lock(&shared).clients.retain(|client| client.id != id);
                    lock(&shared).revision += 1;
                    let _ = sender.send(Event::Left(id));
                    wake();
                });
            }
        });
        Ok(Server {
            since: Instant::now(),
            open,
            path,
        })
    }

    fn close(&mut self) {
        let Some(server) = self.server.take() else {
            return;
        };
        server.open.store(false, Ordering::Relaxed);
        // Wakes the thread that waits for the next one, so that it ends.
        let _ = UnixStream::connect(&server.path);
        let _ = fs::remove_file(&server.path);
        for client in self.clients() {
            self.disconnect(client.id);
        }
        self.changed();
    }

    pub fn disconnect(&self, id: u32) {
        let shared = lock(&self.shared);
        if let Some(client) = shared.clients.iter().find(|client| client.id == id) {
            let _ = client.stream.shutdown(std::net::Shutdown::Both);
        }
    }

    /// Cuts everything at once. No password: this only turns things off.
    pub fn halt(&mut self) {
        self.halted.store(true, Ordering::Relaxed);
        self.close();
        self.stop("server");
    }

    pub fn stop_injection(&self) {
        settings::DEV_INJECTION.set(0);
        self.stop("injection");
        self.changed();
    }

    fn stop(&self, what: &'static str) {
        match what {
            "server" => settings::DEV_SERVER.set(0),
            "injection" => settings::DEV_INJECTION.set(0),
            // Each command needs the password again.
            _ => settings::DEV_ADMINISTRATOR.set(1),
        }
        thread::spawn(move || match elevated(&["stop".into(), what.into()]) {
            Ok(true) => {}
            answer => eprintln!("{what} may be on in the next session: {answer:?}"),
        });
    }

    /// Changes the file, with the administrator's password. The settings follow
    /// what the file says in the end, whatever was typed.
    pub fn save(&self, wanted: Vec<(String, usize)>) {
        let inject = wanted
            .iter()
            .find(|(key, value)| key == settings::DEV_INJECTION.key && *value > 0)
            .map(|(_, value)| value.to_string());
        let stop = wanted
            .iter()
            .any(|(key, value)| key == settings::DEV_INJECTION.key && *value == 0);
        let mut arguments = vec!["set".to_string()];
        arguments.extend(wanted.iter().filter_map(|(key, value)| {
            let (name, _) = values().find(|(_, setting)| setting.key == key)?;
            (name != "injection").then(|| format!("{name}={value}"))
        }));
        let (shared, halted) = (self.shared.clone(), self.halted.clone());
        thread::spawn(move || {
            let mut fine = arguments.len() == 1 || matches!(elevated(&arguments), Ok(true));
            if stop {
                fine &= matches!(elevated(&["stop".into(), "injection".into()]), Ok(true));
            }
            if fine && let Some(level) = inject {
                fine = matches!(elevated(&["inject".into(), level]), Ok(true));
            }
            if fine {
                halted.store(false, Ordering::Relaxed);
            } else {
                eprintln!("the permissions of assistants did not change");
            }
            read();
            lock(&shared).revision += 1;
            wake();
        });
    }

    /// Lets a program connect without a question from now on, or asks again.
    /// Only the first needs the password.
    pub fn mark_game(&self, app: String, offline: bool) {
        let verb = if offline { "game" } else { "forget-game" };
        self.list(verb, app);
    }

    pub fn remember(&self, program: String, remembered: bool) {
        let verb = if remembered { "accept" } else { "forget" };
        self.list(verb, program);
    }

    /// Changes one of the lists of the file of root's, aside.
    fn list(&self, verb: &'static str, value: String) {
        let shared = self.shared.clone();
        thread::spawn(move || {
            if !matches!(elevated(&[verb.into(), value]), Ok(true)) {
                eprintln!("a list of the assistants did not change");
            }
            read();
            lock(&shared).revision += 1;
            wake();
        });
    }

    /// Adds to the log: who did what, and how it went.
    pub fn note(&self, client: &Client, action: &str, result: &'static str) {
        note(&self.shared, client.id, action, result, "");
    }
}

/// Adds a request to the log and to what is known of who made it.
fn note(shared: &Mutex<Shared>, client: u32, action: &str, result: &'static str, why: &str) {
    let name = {
        let mut shared = lock(shared);
        let Some(client) = shared.clients.iter_mut().find(|known| known.id == client) else {
            return;
        };
        client.last = action.chars().take(60).collect();
        client.name.clone()
    };
    log_line(shared, &name, action, result, why);
}

/// A request for the log: the tool and what it was about. What is typed stays
/// out, since it may be private.
fn summary(tool: &str, arguments: &Value) -> String {
    let mut told = tool.to_string();
    for (name, value) in arguments.as_object().into_iter().flatten() {
        let value = match value {
            Value::String(_) if name == "text" => "…".to_string(),
            Value::String(text) => text.clone(),
            Value::Null => continue,
            value => value.to_string(),
        };
        told.push_str(&format!(" {name}={value}"));
    }
    told.chars().take(900).collect()
}

fn log_line(shared: &Mutex<Shared>, program: &str, action: &str, result: &'static str, why: &str) {
    let clean = |text: &str| -> String {
        text.chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(1000)
            .collect()
    };
    let entry = Entry {
        program: clean(program),
        action: clean(action),
        result,
    };
    // To wait for something is to ask for the windows again and again.
    let looks = action == "windows" && result == "done";
    let mut line = format!("{}: {}: {result}", entry.program, entry.action);
    if !why.is_empty() {
        line.push_str(&format!(" ({})", clean(why)));
    }
    let mut shared = lock(shared);
    // A tool used again and again, as to wait for something, is one line here.
    let same = |last: &Entry| last.program == entry.program && last.action == entry.action;
    let again = shared.log.front().is_some_and(same);
    if again {
        shared.log.pop_front();
    }
    let mut repeated = 0;
    if again && looks {
        shared.repeated += 1;
    } else {
        repeated = std::mem::take(&mut shared.repeated);
    }
    shared.log.push_front(entry);
    shared.log.truncate(SHOWN);
    shared.revision += 1;
    drop(shared);
    if again && looks {
        return;
    }
    if repeated > 0 {
        line = format!("the line above, {repeated} more times\n{line}");
    }
    if let Err(error) = record(&line) {
        eprintln!("the log of assistants: {error}");
    }
}

/// Where Lume keeps its logs.
pub fn state_folder() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state")
        })
        .join("lume")
}

pub fn log_path() -> PathBuf {
    state_folder().join("assistants.log")
}

fn record(line: &str) -> io::Result<()> {
    let path = log_path();
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    if fs::metadata(&path).is_ok_and(|data| data.len() > LOG_LIMIT) {
        fs::rename(&path, path.with_extension("log.1"))?;
    }
    let time = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs());
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    let lines: String = line
        .lines()
        .map(|line| format!("{time} {line}\n"))
        .collect();
    file.write_all(lines.as_bytes())
}

fn elevated(arguments: &[String]) -> io::Result<bool> {
    let output = Command::new("pkexec")
        .arg(HELPER)
        .args(arguments)
        .stdin(Stdio::null())
        .output()?;
    if !output.status.success() {
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
    }
    Ok(output.status.success())
}

/// The program that started another one.
fn parent_of(pid: i32) -> Option<i32> {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let parent = status.lines().find_map(|line| line.strip_prefix("PPid:"))?;
    parent.trim().parse().ok()
}

/// Whether `pid` is of `other`, or was started by it, directly or not.
pub fn comes_from(pid: i32, other: i32) -> bool {
    std::iter::successors(Some(pid), |pid| {
        parent_of(*pid).filter(|parent| *parent > 1)
    })
    .take(64)
    .any(|pid| pid == other)
}

/// The program that started `lume-mcp`, or the one that connected.
fn name_of(pid: i32) -> String {
    let command = |pid: i32| {
        let name = fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
        Some(name.trim().to_string()).filter(|name| !name.is_empty())
    };
    let parent = || command(parent_of(pid)?);
    let own = command(pid).unwrap_or_else(|| "?".into());
    let name = if own == "lume-mcp" {
        parent().unwrap_or(own)
    } else {
        own
    };
    name.chars().filter(|c| !c.is_control()).take(40).collect()
}

/// The requests of a program still without an answer, by what it calls them.
type Open = Arc<Mutex<HashMap<String, Arc<Ticket>>>>;

/// Programs that run others, which are the ones to remember.
const RUNNERS: [&str; 10] = [
    "node", "bun", "deno", "python", "ruby", "perl", "bash", "sh", "zsh", "fish",
];

/// The path of the program that started `lume-mcp`. Without what changes with
/// every update, or it would be asked about again after each.
fn program_of(pid: i32) -> Option<String> {
    let link = |pid: i32| fs::read_link(format!("/proc/{pid}/exe")).ok();
    let mut pid = pid;
    let mut path = link(pid)?;
    if path.file_name().is_some_and(|name| name == "lume-mcp") {
        pid = parent_of(pid)?;
        path = link(pid)?;
    }
    let name = path.file_name()?.to_str()?;
    let bare = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    if RUNNERS.contains(&bare) {
        let line = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        let script = line
            .split(|byte| *byte == 0)
            .skip(1)
            .find(|part| !part.starts_with(b"-"))?;
        let script = PathBuf::from(std::str::from_utf8(script).ok()?);
        path = if script.is_absolute() {
            script
        } else {
            fs::read_link(format!("/proc/{pid}/cwd")).ok()?.join(script)
        };
        if !path.is_file() {
            return None;
        }
    }
    lasting(path.to_str()?)
}

/// A path with `*` for the folders that are a version.
fn lasting(path: &str) -> Option<String> {
    let version = |part: &str| {
        let digits = part.chars().filter(char::is_ascii_digit).count();
        let numbered = part.starts_with(|c: char| c.is_ascii_digit())
            && part.contains('.')
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c));
        let hash = part.len() >= 8 && digits > 0 && part.chars().all(|c| c.is_ascii_hexdigit());
        numbered || hash
    };
    let parts: Vec<&str> = path
        .split('/')
        .map(|part| if version(part) { "*" } else { part })
        .collect();
    let path = parts.join("/");
    // As the helper wants it. A program replaced since it started is not known.
    let plain = !path.contains(|c: char| c.is_control()) && !path.ends_with(" (deleted)");
    (plain && path.len() <= 400).then_some(path)
}

/// Talks to one program until it leaves: a line of JSON for each request, and
/// one for each answer, in the order in which they are ready.
fn serve(
    id: u32,
    stream: UnixStream,
    shared: &Arc<Mutex<Shared>>,
    sender: &mpsc::Sender<Event>,
) -> io::Result<()> {
    let peer = rustix::net::sockopt::socket_peercred(&stream)?;
    if peer.uid.as_raw() != fs::metadata("/proc/self")?.uid() {
        return Err(io::Error::other("another user was refused"));
    }
    let mut writer = stream.try_clone()?;
    {
        let mut shared = lock(shared);
        if shared.clients.len() >= MOST {
            drop(shared);
            return writeln!(writer, "{}", json!({ "error": "too many connections" }));
        }
        shared.clients.push(Client {
            id,
            pid: peer.pid.as_raw_nonzero().get(),
            name: name_of(peer.pid.as_raw_nonzero().get()),
            program: program_of(peer.pid.as_raw_nonzero().get()),
            since: Instant::now(),
            last: String::new(),
            stream: Arc::new(stream.try_clone()?),
        });
        shared.revision += 1;
    }
    wake();
    let open = Open::default();
    let (reply, replies) = mpsc::channel();
    // Ends with the last request, which may outlive the connection.
    let (known, waited) = (shared.clone(), open.clone());
    thread::spawn(move || send_replies(id, writer, &replies, &known, &waited));
    let result = listen_to(id, stream, &open, &reply, sender);
    for ticket in open_of(&open).values() {
        ticket.cancel();
    }
    result
}

fn open_of(open: &Open) -> MutexGuard<'_, HashMap<String, Arc<Ticket>>> {
    open.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Writes answers in a thread, so that a slow program holds nothing else.
fn send_replies(
    client: u32,
    mut writer: UnixStream,
    replies: &mpsc::Receiver<Reply>,
    shared: &Mutex<Shared>,
    open: &Open,
) {
    for reply in replies {
        open_of(open).remove(&reply.id.to_string());
        let mut answer = reply.answer;
        let error = answer["error"].as_str().unwrap_or_default();
        let result = if error.is_empty() { "done" } else { "refused" };
        if !reply.told.is_empty() {
            note(shared, client, &reply.told, result, error);
        }
        answer["id"] = reply.id;
        if writeln!(writer, "{answer}").is_err() || answer["closed"] == true {
            let _ = writer.shutdown(std::net::Shutdown::Both);
        }
    }
}

fn listen_to(
    client: u32,
    stream: UnixStream,
    open: &Open,
    reply: &mpsc::Sender<Reply>,
    sender: &mpsc::Sender<Event>,
) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let mut reader = BufReader::new(stream);
    loop {
        let mut line = Vec::new();
        let read = (&mut reader).take(LONGEST).read_until(b'\n', &mut line)?;
        if read == 0 {
            return Ok(());
        }
        if line.last() != Some(&b'\n') {
            return Err(io::Error::other("a request was too long"));
        }
        let mut message = serde_json::from_slice(&line)
            .ok()
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        if let Some(cancelled) = message.get("cancel") {
            if let Some(ticket) = open_of(open).get(&cancelled.to_string()) {
                ticket.cancel();
            }
            let _ = sender.send(Event::Cancelled);
            wake();
            continue;
        }
        let refuse = |id: Value, reason: &str| {
            let _ = reply.send(Reply {
                id,
                told: String::new(),
                answer: json!({ "error": reason }),
            });
        };
        let id = message["id"].take();
        let Some(tool) = message["tool"].as_str().map(str::to_string) else {
            refuse(id, "not a request");
            continue;
        };
        // One that says no name has one of its own here, to be cancelled with
        // the connection.
        let name = if id.is_null() {
            format!("unnamed {}", NEXT.fetch_add(1, Ordering::Relaxed))
        } else {
            id.to_string()
        };
        let ticket = Arc::<Ticket>::default();
        let full = {
            let mut open = open_of(open);
            open.retain(|_, ticket| !ticket.done());
            let full = open.len() >= OPEN || open.contains_key(&name);
            if !full {
                open.insert(name, ticket.clone());
            }
            full
        };
        if full {
            refuse(id, "too many requests at once");
            continue;
        }
        let asked = Event::Asked(Request {
            client,
            tool,
            arguments: message["arguments"].take(),
            ticket,
            since: Instant::now(),
            id,
            reply: reply.clone(),
        });
        if sender.send(asked).is_err() {
            return Ok(());
        }
        wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_permission_is_where_its_number_says() {
        for (index, entry) in PERMISSIONS.iter().enumerate() {
            assert_eq!(entry.0.index(), index);
            assert!(guarded(entry.2.key), "{}", entry.2.key);
        }
        assert_eq!(PERMISSIONS[INJECTION].0, Permission::Injection);
        assert!(PERMISSIONS.iter().all(|entry| entry.2.max == 2));
        assert!(guarded("development") && !guarded("theme"));
    }

    #[test]
    fn only_input_can_be_forced() {
        let mut request = Request::for_test();
        request.arguments = json!({ "force": true });
        for (tool, forced) in [("text", true), ("click", true), ("run", false)] {
            request.tool = tool.into();
            assert_eq!(request.forced(), forced, "{tool}");
        }
        request.arguments = json!({ "force": "true" });
        request.tool = "text".into();
        assert!(!request.forced());
    }

    #[test]
    fn nonsense_in_the_file_is_off() {
        assert_eq!(value_in("logs=2\nstate=1\n", "state"), Some(1));
        assert_eq!(value_in("logs=2\nstate=x\n", "state"), None);
        assert_eq!(value_in("", "on"), None);
        for (key, setting) in values() {
            // Without a line, the administrator is not allowed without an end.
            let ends = key == "administrator-time";
            assert_eq!(
                setting.default_value(),
                if ends { SESSION } else { 0 },
                "{key}"
            );
        }
        let programs = programs_in("program=/usr/bin/a b\non=1\nprogram=relative\n");
        assert_eq!(programs, ["/usr/bin/a b"]);
    }

    #[test]
    fn a_program_is_the_same_after_an_update() {
        let claude = "/home/a/.config/Claude/claude-code/2.1.358/b6c7bb2d1f4e/claude";
        assert_eq!(
            lasting(claude).unwrap(),
            "/home/a/.config/Claude/claude-code/*/*/claude"
        );
        assert_eq!(
            lasting("/usr/bin/python3.14").unwrap(),
            "/usr/bin/python3.14"
        );
        assert_eq!(lasting("/opt/deadbeef/x").unwrap(), "/opt/deadbeef/x");
        assert!(lasting("/usr/bin/a (deleted)").is_none());
        assert!(lasting("/usr/bin/a\nb").is_none());
        assert!(program_of(std::process::id() as i32).is_some());
    }

    #[test]
    fn a_program_talks_and_leaves() {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (sender, events) = mpsc::channel();
        let (mut mine, theirs) = UnixStream::pair().unwrap();
        let known = shared.clone();
        let server = thread::spawn(move || serve(7, theirs, &known, &sender));
        mine.write_all(b"[1]\n{\"tool\":\"windows\",\"arguments\":{\"a\":1}}\n")
            .unwrap();
        let Event::Asked(request) = events.recv().unwrap() else {
            panic!("it left");
        };
        assert_eq!((request.client, request.tool.as_str()), (7, "windows"));
        assert_eq!(request.arguments["a"], 1);
        assert_eq!(lock(&shared).clients.len(), 1);
        request.refuse("no");
        let mut lines = BufReader::new(mine.try_clone().unwrap()).lines();
        assert!(lines.next().unwrap().unwrap().contains("not a request"));
        assert!(lines.next().unwrap().unwrap().contains("no"));
        // Several at once, answered in another order, each with its name.
        mine.write_all(
            b"{\"id\":1,\"tool\":\"wait\"}\n{\"id\":2,\"tool\":\"state\"}\n{\"cancel\":1}\n",
        )
        .unwrap();
        let asked = || match events.recv().unwrap() {
            Event::Asked(request) => request,
            _ => panic!("not a request"),
        };
        let (first, second) = (asked(), asked());
        second.answer("two".into());
        assert_eq!(
            serde_json::from_str::<Value>(&lines.next().unwrap().unwrap()).unwrap(),
            json!({ "id": 2, "ok": "two" })
        );
        assert!(matches!(events.recv().unwrap(), Event::Cancelled));
        assert!(first.ticket.cancelled() && !second.ticket.cancelled());
        drop(first);
        assert!(lines.next().unwrap().unwrap().contains("did not answer"));
        // It leaves in the middle of a question.
        mine.write_all(b"{\"tool\":\"screenshot\"}\n").unwrap();
        let Event::Asked(held) = events.recv().unwrap() else {
            panic!("it left");
        };
        mine.shutdown(std::net::Shutdown::Both).unwrap();
        drop((mine, lines));
        server.join().unwrap().unwrap();
        assert!(held.ticket.cancelled());
        drop(held);
    }
}
