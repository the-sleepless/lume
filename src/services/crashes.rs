//! Tells the user when one of their programs crashes, which would otherwise
//! only be seen in the journal.

use std::{
    collections::HashMap,
    fs,
    io::{self, BufRead, BufReader},
    os::unix::fs::MetadataExt,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::{
    i18n,
    services::{apps, notify::Poster},
};

/// The message systemd-coredump writes for each crash.
const COREDUMP: &str = "MESSAGE_ID=fc2e22bc6ee647b6b90729ab34a250b1";
/// A program that restarts its helpers crashes many times in a row.
const QUIET: Duration = Duration::from_secs(60);
/// Stops the journal reader once Lume is gone, even if it was killed: only
/// then does the standard input close.
const FOLLOW: &str = "\"$@\" & exec >&-; read -r _; kill $!";

pub fn start(notices: Poster) {
    thread::spawn(move || {
        if let Err(error) = follow(&notices) {
            eprintln!("crash notifications: {error}");
        }
    });
}

fn follow(notices: &Poster) -> io::Result<()> {
    let user = fs::metadata("/proc/self")?.uid().to_string();
    let mut child = Command::new("sh")
        .args(["-c", FOLLOW, "sh", "journalctl", "--follow", "--lines=0"])
        .args(["--quiet", "--output=json"])
        .arg("--output-fields=COREDUMP_UID,COREDUMP_EXE,COREDUMP_SIGNAL_NAME")
        .arg(COREDUMP)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let lifeline = child.stdin.take();
    let mut told: HashMap<String, Instant> = HashMap::new();
    if let Some(output) = child.stdout.take() {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            let Some((program, signal)) = crash(&line, &user) else {
                continue;
            };
            if told.get(&program).is_some_and(|at| at.elapsed() < QUIET) {
                continue;
            }
            notices.post(
                "warning",
                &i18n::fill(
                    "\"{}\" stopped unexpectedly",
                    &[&apps::program_name(&program)],
                ),
                &i18n::fill("It was closed by an error ({}).", &[&signal]),
            );
            told.insert(program, Instant::now());
        }
    }
    drop(lifeline);
    child.wait()?;
    Ok(())
}

/// The program and signal of a journal entry about a crash of `user`.
fn crash(line: &str, user: &str) -> Option<(String, String)> {
    let entry: Value = serde_json::from_str(line).ok()?;
    if entry["COREDUMP_UID"].as_str()? != user {
        return None;
    }
    let path = Path::new(entry["COREDUMP_EXE"].as_str()?);
    let program = path.file_name()?.to_str()?;
    let signal = entry["COREDUMP_SIGNAL_NAME"].as_str().unwrap_or("?");
    Some((program.to_string(), signal.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_users_own_crashes_are_told() {
        let line = r#"{"COREDUMP_UID":"1000","COREDUMP_EXE":"/opt/app/app","COREDUMP_SIGNAL_NAME":"SIGILL"}"#;
        assert_eq!(
            crash(line, "1000"),
            Some(("app".to_string(), "SIGILL".to_string()))
        );
        assert_eq!(crash(line, "1001"), None);
        assert_eq!(crash("not json", "1000"), None);
    }
}
