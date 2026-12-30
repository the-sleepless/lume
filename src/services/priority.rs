//! Shares the processor by what the user is doing: the application in front
//! gets more when it is wanted elsewhere too, one left running without a
//! window gets less. Weights only count under load and nothing is stopped,
//! frozen or swapped out, so notifications and calls go on.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
    process::Command,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const FRONT: u32 = 200;
const USUAL: u32 = 100;
const BACKGROUND: u32 = 30;
/// How long an application has no window before it counts as left behind: one
/// that is still opening has none yet.
const GRACE: Duration = Duration::from_secs(60);

/// The processes of the windows there are.
#[derive(Default, PartialEq)]
pub struct Sight {
    pub front: Option<i32>,
    pub windowed: HashSet<i32>,
    /// Something records, so nothing is slowed: it may be a call.
    pub recording: bool,
}

#[derive(Default)]
struct Known {
    weight: u32,
    alone_since: Option<Instant>,
}

/// The weight an application with these processes should have now.
fn weight(known: &mut Known, processes: &[i32], sight: &Sight, now: Instant) -> u32 {
    if sight.front.is_some_and(|front| processes.contains(&front)) {
        known.alone_since = None;
        return FRONT;
    }
    if processes.iter().any(|pid| sight.windowed.contains(pid)) || sight.recording {
        known.alone_since = None;
        return USUAL;
    }
    let since = *known.alone_since.get_or_insert(now);
    if now.duration_since(since) >= GRACE {
        BACKGROUND
    } else {
        USUAL
    }
}

/// The scopes of the applications this Lume opened, with their processes.
fn scopes() -> Vec<(String, Vec<i32>)> {
    let user = rustix::process::getuid().as_raw();
    let slice = PathBuf::from(format!(
        "/sys/fs/cgroup/user.slice/user-{user}.slice/user@{user}.service/app.slice"
    ));
    let session = std::process::id().to_string();
    let ours = |name: &str| {
        name.strip_suffix(".scope")
            .and_then(|name| name.rsplit_once('-'))
            .is_some_and(|(app, number)| {
                app.starts_with("app-")
                    && number
                        .strip_prefix(&session)
                        .is_some_and(|rest| rest.len() >= 4)
            })
    };
    fs::read_dir(slice)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if !ours(&name) {
                return None;
            }
            let listed = fs::read_to_string(entry.path().join("cgroup.procs")).ok()?;
            let processes = listed.lines().filter_map(|pid| pid.parse().ok()).collect();
            Some((name, processes))
        })
        .collect()
}

fn work(receiver: &mpsc::Receiver<Sight>) {
    let mut known: HashMap<String, Known> = HashMap::new();
    while let Ok(sight) = receiver.recv() {
        let now = Instant::now();
        let scopes = scopes();
        known.retain(|name, _| scopes.iter().any(|(other, _)| other == name));
        for (name, processes) in scopes {
            let app = known.entry(name.clone()).or_insert_with(|| Known {
                weight: USUAL,
                alone_since: None,
            });
            let wanted = weight(app, &processes, &sight, now);
            if wanted == app.weight {
                continue;
            }
            let status = Command::new("systemctl")
                .args(["--user", "--runtime", "set-property", &name])
                .arg(format!("CPUWeight={wanted}"))
                .status();
            if status.is_ok_and(|status| status.success()) {
                app.weight = wanted;
            }
        }
    }
}

pub fn start() -> mpsc::Sender<Sight> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || work(&receiver));
    sender
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_was_left_without_a_window_is_slowed() {
        let mut known = Known::default();
        let mut sight = Sight::default();
        let start = Instant::now();
        assert_eq!(weight(&mut known, &[7], &sight, start), USUAL);
        assert_eq!(weight(&mut known, &[7], &sight, start + GRACE), BACKGROUND);
        sight.recording = true;
        assert_eq!(weight(&mut known, &[7], &sight, start + GRACE), USUAL);
        sight.recording = false;
        sight.windowed.insert(7);
        assert_eq!(weight(&mut known, &[7], &sight, start + GRACE * 2), USUAL);
        sight.front = Some(7);
        assert_eq!(weight(&mut known, &[7], &sight, start + GRACE * 2), FRONT);
    }
}
