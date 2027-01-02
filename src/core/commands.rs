//! What an assistant runs: a command as the user, one as root, and code inside
//! another program. Each is shown whole before it is accepted.

use std::{
    io::{Read, Write},
    os::unix::process::CommandExt,
    path::Path,
    process::{Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use smithay::desktop::Window;

use crate::{
    core::framegen,
    core::tools::SECRET,
    services::{
        apps::{self, SCREENSHOT_APP, SETTINGS_APP},
        autoinject,
        development::{self, HELPER, Permission, Request, Ticket},
        process::installed,
    },
    shell::decor::title_and_app,
    state::Lume,
};

const SECONDS: u64 = 20;
/// `lume-mcp` keeps those that the assistant waits for much shorter.
const MOST_SECONDS: u64 = 3600;
/// The end of the output that is told.
const TOLD: usize = 12_000;
/// What fits, whole, in a question.
const LONGEST: usize = 700;
const MOST_LINES: usize = 12;
/// What fits in a pipe, with room to spare.
const LONGEST_AS_ROOT: usize = 60_000;
const GDB: &str = "/usr/bin/gdb";
/// The category of games, in `apps::CATEGORIES`.
const GAMES: usize = 0;
const PRIVATE: &str = "never into browsers, password managers or Lume itself";
const ONLINE: &str = "only into games that the user marked as offline, in Settings > Developer";

/// Programs that keep logins, by a part of their name.
const BROWSERS: [&str; 13] = [
    "firefox",
    "chrom",
    "brave",
    "vivaldi",
    "opera",
    "librewolf",
    "waterfox",
    "zen-browser",
    "epiphany",
    "falkon",
    "konqueror",
    "edge",
    "thunderbird",
];

/// The text to show for a request, or why it cannot be asked. `target` is the
/// window it names, with its program.
pub fn exact(request: &Request, target: Option<&Window>) -> Result<String, String> {
    let arguments = &request.arguments;
    let text = if request.tool == "inject" {
        let library = arguments["library"].as_str().unwrap_or_default();
        library_fits(library)?;
        let target = match (&arguments["app"], &arguments["window"]) {
            (Value::String(app), _) => app.clone(),
            (_, Value::Number(_)) => {
                let window = target.ok_or("there is no such window: call windows")?;
                let (title, app) = title_and_app(window);
                let title: String = title.chars().filter(|c| !hidden(*c)).take(80).collect();
                format!("{app} ({title})")
            }
            _ => return Err("inject needs app or window".into()),
        };
        format!("{library} -> {target}")
    } else {
        arguments["command"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    if text.trim().is_empty() {
        return Err("command is needed".into());
    }
    if text.chars().any(hidden) {
        return Err("the command has characters that cannot be shown".into());
    }
    if text.len() > LONGEST || text.lines().count() > MOST_LINES {
        return Err("the command is too long to be shown whole: use shorter ones".into());
    }
    Ok(text)
}

/// What would make the question show something other than what runs.
fn hidden(c: char) -> bool {
    (c.is_control() && c != '\n')
        || matches!(
            u32::from(c),
            0x00ad | 0x034f | 0x061c | 0x115f | 0x1160 | 0x17b4 | 0x17b5 | 0x180b..=0x180f
                | 0x200b..=0x200f | 0x2028..=0x202e | 0x2060..=0x206f | 0x3164
                | 0xfe00..=0xfe0f | 0xfeff | 0xffa0 | 0xfff0..=0xfffb | 0xe0000..=0xe0fff
        )
}

fn library_fits(path: &str) -> Result<(), String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || "._/+-".contains(c);
    if !path.starts_with('/') || !path.chars().all(plain) {
        return Err("library is a whole path, with only letters, digits and ._/+-".into());
    }
    if !Path::new(path).is_file() {
        return Err("there is no such library".into());
    }
    Ok(())
}

/// Whether a program must not get code of others: it keeps logins.
fn keeps_logins(names: &str) -> bool {
    // Options name no program: mpv's `--player-operation-mode` is not Opera.
    let names = names
        .split(|c: char| c.is_whitespace() || c == '\0')
        .filter(|word| !word.starts_with('-'))
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    SECRET
        .iter()
        .chain(&BROWSERS)
        .any(|name| names.contains(name))
}

/// Programs that run games, by a part of their names.
const RUNNERS: [&str; 6] = ["steam", "wine", "proton", ".exe", "gamescope", "lutris"];

impl Lume {
    /// Whether something is a game, as far as it can be told: by what runs it,
    /// by its entry in the menu, or by being marked for frame generation.
    fn is_game(&self, app: &str, names: &str) -> bool {
        let names = names.to_lowercase();
        let keys = self.framegen_keys(app);
        RUNNERS.iter().any(|runner| names.contains(runner))
            || self.framegen_marked(app)
            || apps::list().iter().any(|entry| {
                entry.category == GAMES
                    && keys.iter().any(|key| {
                        *key == framegen::key_of(entry)
                            || *key == entry.id.trim_end_matches(".desktop")
                    })
            })
    }

    fn is_offline_game(&self, app: &str) -> bool {
        let marked = development::games();
        self.framegen_keys(app)
            .iter()
            .any(|key| marked.contains(key))
    }

    /// Why an installed application must not get a library, if it must not:
    /// the same rules as for the assistants.
    pub fn injection_refusal(&self, id: &str, exec: &str) -> Result<(), &'static str> {
        let bare = autoinject::bare(id);
        let names = format!("{id} {exec}");
        if id == SETTINGS_APP || id == SCREENSHOT_APP || keeps_logins(&names) {
            return Err(PRIVATE);
        }
        if names.contains("flatpak") {
            return Err("A sandboxed application cannot use a library of the system");
        }
        if self.is_game(bare, &names) && !self.is_offline_game(bare) {
            return Err(ONLINE);
        }
        Ok(())
    }

    /// Tells the launcher which of the listed applications get no library.
    pub fn refresh_injection_refusals(&self) {
        let blocked = autoinject::libraries()
            .into_iter()
            .map(|(app, _)| app)
            .chain(autoinject::system().into_iter().map(|(app, _)| app))
            .filter(|app| {
                let file = format!("{app}.desktop");
                apps::list()
                    .iter()
                    .find(|entry| entry.id == file)
                    .is_none_or(|entry| self.injection_refusal(&entry.id, &entry.exec).is_err())
            })
            .collect();
        autoinject::set_blocked(blocked);
    }

    /// Runs what was accepted. The answer comes from a thread.
    pub fn run_command_for(&mut self, request: Request) {
        let command = request.arguments["command"].as_str().unwrap_or_default();
        let elevated = request.tool == "admin";
        let allowed = Permission::Administrator.level() == 2;
        let mut run = if elevated {
            match self.as_root(command) {
                Ok(run) => run,
                Err(error) => return request.refuse(&error),
            }
        } else {
            let mut run = self.client_command("sh");
            run.args(["-c", command]);
            Run {
                command: run,
                root: None,
            }
        };
        if let Some(home) = std::env::home_dir() {
            run.command.current_dir(home);
        }
        let seconds = request.arguments["seconds"].as_u64().unwrap_or(SECONDS);
        // The password takes time too.
        let extra = if elevated && !allowed { 60 } else { 0 };
        let limit = Duration::from_secs(seconds.clamp(1, MOST_SECONDS) + extra);
        thread::spawn(move || answer(&request, run, limit));
    }

    /// A command as root, with the password unless the user allowed it without.
    /// The helper decides that again by itself, from the file of root's.
    fn as_root(&self, command: &str) -> Result<Run, String> {
        if command.trim().is_empty() {
            return Err("command is needed".into());
        }
        if command.len() > LONGEST_AS_ROOT {
            return Err("the command is too long: put it in a file and run that".into());
        }
        let allowed = Permission::Administrator.level() == 2;
        let mut run = self.client_command("pkexec");
        run.arg(HELPER)
            .arg(if allowed { "admin" } else { "ask" })
            .arg(command.len().to_string());
        Ok(Run {
            command: run,
            root: Some(command.to_string()),
        })
    }

    pub fn inject(&mut self, request: Request) {
        match self.injection(&request) {
            Ok(run) => {
                thread::spawn(move || answer(&request, run, Duration::from_secs(90)));
            }
            Err(error) => request.refuse(&error),
        }
    }

    fn injection(&mut self, request: &Request) -> Result<Run, String> {
        let library = request.arguments["library"].as_str().unwrap_or_default();
        library_fits(library)?;
        if let Some(app) = request.arguments["app"].as_str() {
            let index = self.shell.menu.find(app).ok_or(
                "no installed application has this id: it is the name of its .desktop file",
            )?;
            let id = self.shell.menu.id(index).to_string();
            let (exec, _) = self.shell.menu.app(index);
            let exec = exec.to_string();
            let bare = id.trim_end_matches(".desktop").to_string();
            let names = format!("{id} {exec}");
            if keeps_logins(&names) {
                return Err(PRIVATE.into());
            }
            if self.is_game(&bare, &names) && !self.is_offline_game(&bare) {
                return Err(ONLINE.into());
            }
            // Detached, so that the application does not end with this command.
            // `env` after `setsid`, so the libraries start with the shell.
            let mut run = self.app_command(&bare, "setsid");
            run.args(["--fork", "env"])
                .arg(format!(
                    "LD_PRELOAD={}",
                    autoinject::joined(&[library.into()])
                ))
                .args(["sh", "-c", &exec]);
            return Ok(Run {
                command: run,
                root: None,
            });
        }
        let id = request.arguments["window"].as_u64().unwrap_or(0);
        let window = self
            .assistants
            .known
            .window(id)
            .ok_or("there is no such window: call windows")?;
        let app = title_and_app(&window).1;
        let pid = self
            .pid_of(&window)
            .ok_or("the program of this window is not known")?;
        let read = |name: &str| std::fs::read_to_string(format!("/proc/{pid}/{name}"));
        let program = std::fs::read_link(format!("/proc/{pid}/exe")).unwrap_or_default();
        let names = format!(
            "{app} {} {} {}",
            program.display(),
            read("comm").unwrap_or_default(),
            read("cmdline").unwrap_or_default()
        );
        if pid as u32 == std::process::id() || keeps_logins(&names) || self.owns_settings(&window) {
            return Err(PRIVATE.into());
        }
        if self.is_game(&app, &names) && !self.is_offline_game(&app) {
            return Err(ONLINE.into());
        }
        if !installed("gdb") {
            return Err(
                "gdb is not installed, and an open program needs it. With app, the library goes \
                 in when the application opens"
                    .into(),
            );
        }
        // Nothing here needs more quoting: a path is plain, and the rest is ours.
        self.as_root(&format!(
            "exec {GDB} --batch -nx -iex 'set auto-load off' -p {pid} \
             -ex 'print ((void*(*)(const char*,int))dlopen)(\"{library}\", 2)'"
        ))
    }
}

/// Something to run. What goes as root is told to the helper on its input, which
/// stays open: when it closes, the helper ends the command. Nobody else could.
struct Run {
    command: Command,
    root: Option<String>,
}

fn answer(request: &Request, run: Run, limit: Duration) {
    let elevated = run.root.is_some();
    match finish(run, limit, &request.ticket) {
        // What pkexec says when the password was not given.
        Ok((Some(status), output))
            if elevated
                && matches!(status.code(), Some(126 | 127))
                && (output.contains("Not authorized") || output.contains("dismissed")) =>
        {
            request.refuse("the user did not give the password");
        }
        Ok((status, output)) => request.answer(told(status, &output)),
        Err(error) => request.refuse(&format!("it could not run: {error}")),
    }
}

/// Runs to the end, or to the limit or a cancel, which end everything it started.
fn finish(
    run: Run,
    limit: Duration,
    ticket: &Ticket,
) -> std::io::Result<(Option<ExitStatus>, String)> {
    let Run {
        command: mut run,
        root,
    } = run;
    let (mut reader, writer) = std::io::pipe()?;
    let input = if root.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    let mut child = run
        .stdin(input)
        .stdout(writer.try_clone()?)
        .stderr(writer)
        .process_group(0)
        .spawn()?;
    // It holds the other ends of the pipe, which would never close.
    drop(run);
    let mut input = child.stdin.take();
    if let (Some(input), Some(command)) = (&mut input, root) {
        // It fits in the pipe, so this does not wait for the password.
        input.write_all(command.as_bytes())?;
    }
    let (send, received) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let mut part = [0; 8192];
        while let Ok(read) = reader.read(&mut part)
            && read > 0
            && send.send(part[..read].to_vec()).is_ok()
        {}
    });
    let end = Instant::now() + limit;
    let mut output: Vec<u8> = Vec::new();
    let mut status = None;
    loop {
        while let Ok(part) = received.recv_timeout(Duration::from_millis(50)) {
            output.extend(part);
            if output.len() > TOLD * 4 {
                output.drain(..output.len() - TOLD * 2);
            }
            if Instant::now() >= end || ticket.cancelled() {
                break;
            }
        }
        // What it left in the background may keep the output open.
        if status.is_some() {
            break;
        }
        status = child.try_wait()?;
        if status.is_none() && (Instant::now() >= end || ticket.cancelled()) {
            let elevated = input.is_some();
            drop(input.take());
            let group = rustix::process::Pid::from_child(&child);
            if elevated {
                // Killed at once, the helper would leave the command behind.
                let patience = Instant::now() + Duration::from_secs(2);
                while child.try_wait()?.is_none() && Instant::now() < patience {
                    thread::sleep(Duration::from_millis(20));
                }
            }
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
            // Still there, it is of root: nothing here waits for that.
            thread::spawn(move || child.wait());
            break;
        }
    }
    Ok((status, String::from_utf8_lossy(&output).into_owned()))
}

fn told(status: Option<ExitStatus>, output: &str) -> Value {
    let from = output.len().saturating_sub(TOLD);
    let from = (from..=output.len())
        .find(|&at| output.is_char_boundary(at))
        .unwrap_or(0);
    let mut told = json!({ "output": &output[from..] });
    if from > 0 {
        told["cut"] = "only the end is here".into();
    }
    match status {
        Some(status) => told["exit"] = status.code().into(),
        None => told["ended"] = "it took too long and was ended".into(),
    }
    told
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(command: &str) -> Run {
        let mut run = Command::new("sh");
        run.args(["-c", command]);
        Run {
            command: run,
            root: None,
        }
    }

    #[test]
    fn a_command_tells_its_output_and_how_it_ended() {
        let limit = Duration::from_secs(5);
        let (status, output) = finish(
            sh("echo one; echo two >&2; exit 3"),
            limit,
            &Ticket::default(),
        )
        .unwrap();
        let told = told(status, &output);
        assert_eq!(
            (told["output"].as_str(), told["exit"].as_i64()),
            (Some("one\ntwo\n"), Some(3))
        );
        // Something left behind does not hold the answer.
        let start = Instant::now();
        finish(sh("sleep 4 & echo done"), limit, &Ticket::default()).unwrap();
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_long_command_ends_with_all_it_started() {
        let start = Instant::now();
        let (status, _) = finish(
            sh("sleep 30 | sleep 30"),
            Duration::from_millis(300),
            &Ticket::default(),
        )
        .unwrap();
        assert!(status.is_none() && start.elapsed() < Duration::from_secs(3));
        let (_, output) = finish(
            sh("yes | head -c 200000"),
            Duration::from_secs(5),
            &Ticket::default(),
        )
        .unwrap();
        assert!(told(None, &output)["output"].as_str().unwrap().len() <= TOLD);
    }

    #[test]
    fn a_helper_hears_the_command_and_then_the_end() {
        // As the helper: the command first, and the end of the input at the end.
        let mut run = sh("read -r line; echo \"$line\"; cat; echo over");
        run.root = Some("told\n".into());
        let limit = Duration::from_millis(300);
        let start = Instant::now();
        let (status, output) = finish(run, limit, &Ticket::default()).unwrap();
        assert!(status.is_none() && output.starts_with("told\n"), "{output}");
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_cancelled_command_ends_at_once() {
        let ticket = std::sync::Arc::new(Ticket::default());
        let theirs = ticket.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            theirs.cancel();
        });
        let start = Instant::now();
        let (status, _) = finish(sh("sleep 30"), Duration::from_secs(30), &ticket).unwrap();
        assert!(status.is_none() && start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn what_cannot_be_shown_is_not_asked() {
        for c in [
            '\u{202e}',
            '\u{200b}',
            '\u{1b}',
            '\r',
            '\u{feff}',
            '\u{e0041}',
        ] {
            assert!(hidden(c), "{c:?}");
        }
        assert!(!hidden('é') && !hidden('\n') && !hidden(' '));
        assert!(library_fits("relative.so").is_err());
        assert!(library_fits("/tmp/a\"b.so").is_err());
        assert!(library_fits("/nonexistent/a.so").is_err());
    }

    #[test]
    fn programs_with_logins_are_left_alone() {
        for name in [
            "Firefox",
            "google-chrome",
            "org.keepassxc.KeePassXC",
            "kwalletd6",
        ] {
            assert!(keeps_logins(name), "{name}");
        }
        assert!(!keeps_logins("org.kde.dolphin dolphin"));
        assert!(!keeps_logins(
            "mpv.desktop mpv --player-operation-mode=pseudo-gui --"
        ));
        assert!(keeps_logins("app.desktop /usr/bin/opera --new-window"));
    }
}
