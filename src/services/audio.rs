use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    sync::{Arc, LazyLock, Mutex, mpsc},
    thread,
    time::Duration,
};

use crate::{
    core::wake::wake,
    services::{apps, settings, voice},
};
use serde_json::Value;

const NAME_LIMIT: usize = 60;
const STREAM_LIMIT: usize = 12;
pub const LOUDEST: u32 = 100;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Target {
    Speaker,
    Microphone,
    App(u32),
}

#[derive(Clone, PartialEq, Debug)]
pub enum Action {
    ToggleMute(Target),
    /// Every microphone, whichever one an application chose.
    MuteMicrophones(bool),
    Volume(Target, u32),
    Step(Target, i32),
    Default(Target, String),
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Level {
    pub volume: u32,
    pub muted: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Device {
    pub name: String,
    pub description: String,
    pub level: Level,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Stream {
    pub index: u32,
    pub name: String,
    pub level: Level,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct State {
    pub outputs: Vec<Device>,
    pub inputs: Vec<Device>,
    pub streams: Vec<Stream>,
    pub output: String,
    pub input: String,
    /// Whether an application is capturing a microphone.
    pub recording: bool,
}

impl State {
    pub fn device(&self, target: Target) -> Option<&Device> {
        match target {
            Target::Speaker => self.outputs.iter().find(|d| d.name == self.output),
            Target::Microphone => self.inputs.iter().find(|d| d.name == self.input),
            Target::App(_) => None,
        }
    }

    pub fn microphones_muted(&self) -> bool {
        !self.inputs.is_empty() && self.inputs.iter().all(|device| device.level.muted)
    }

    pub fn level(&self, target: Target) -> Option<Level> {
        match target {
            Target::App(index) => self
                .streams
                .iter()
                .find(|s| s.index == index)
                .map(|s| s.level),
            device => self.device(device).map(|d| d.level),
        }
    }

    fn level_mut(&mut self, target: Target) -> Option<&mut Level> {
        let (list, name) = match target {
            Target::App(index) => {
                return self
                    .streams
                    .iter_mut()
                    .find(|s| s.index == index)
                    .map(|s| &mut s.level);
            }
            Target::Speaker => (&mut self.outputs, &self.output),
            Target::Microphone => (&mut self.inputs, &self.input),
        };
        list.iter_mut()
            .find(|d| &d.name == name)
            .map(|d| &mut d.level)
    }

    fn predict(&mut self, action: &Action) {
        match action {
            Action::MuteMicrophones(muted) => {
                for device in &mut self.inputs {
                    device.level.muted = *muted;
                }
            }
            Action::ToggleMute(target) => {
                if let Some(level) = self.level_mut(*target) {
                    level.muted = !level.muted;
                }
            }
            Action::Volume(target, volume) => {
                if let Some(level) = self.level_mut(*target) {
                    level.volume = (*volume).min(LOUDEST);
                }
            }
            Action::Step(..) => {}
            Action::Default(Target::Speaker, name) => self.output.clone_from(name),
            Action::Default(Target::Microphone, name) => self.input.clone_from(name),
            Action::Default(Target::App(_), _) => {}
        }
    }
}

struct Shared {
    state: Arc<State>,
    generation: u64,
    /// Changes asked for and, of those, already given to the server.
    asked: u64,
    applied: u64,
}

impl Shared {
    fn publish(&mut self, change: impl FnOnce(&mut State)) {
        let mut state = (*self.state).clone();
        change(&mut state);
        if state != *self.state {
            self.state = Arc::new(state);
            self.generation += 1;
            wake();
        }
    }

    fn ask(&mut self, action: &Action) {
        self.asked += 1;
        self.publish(|state| state.predict(action));
    }

    /// Takes what the server said, unless a change asked for before or during
    /// the reading is still missing from it: a dragged slider would jump back.
    fn answer(&mut self, state: State, asked_before: u64) {
        if self.asked == asked_before && self.applied == asked_before {
            self.publish(|current| *current = state);
        }
    }
}

static SHARED: LazyLock<Mutex<Shared>> = LazyLock::new(|| {
    Mutex::new(Shared {
        state: Arc::default(),
        generation: 0,
        asked: 0,
        applied: 0,
    })
});

enum Job {
    Apply(Action),
    Refresh,
}

static QUEUE: LazyLock<mpsc::Sender<Job>> = LazyLock::new(|| {
    let (sender, receiver) = mpsc::channel();
    let events = sender.clone();
    thread::spawn(move || watch(&events));
    thread::spawn(move || work(&receiver));
    sender
});

pub fn start() {
    let _ = QUEUE.send(Job::Refresh);
}

pub fn read() -> (Arc<State>, u64) {
    SHARED.lock().map_or_else(
        |_| Default::default(),
        |shared| (shared.state.clone(), shared.generation),
    )
}

pub fn set(action: Action) {
    let action = match action {
        Action::Step(target, step) => match read().0.level(target) {
            Some(level) => {
                let volume = level.volume.saturating_add_signed(step).min(LOUDEST);
                Action::Volume(target, volume)
            }
            None => return,
        },
        other => other,
    };
    if let Ok(mut shared) = SHARED.lock() {
        shared.ask(&action);
    }
    let _ = QUEUE.send(Job::Apply(action));
}

fn pactl(args: &[&str]) -> Option<String> {
    let output = Command::new("pactl")
        .env("LC_ALL", "C.UTF-8")
        .args(args)
        .output()
        .map_err(|error| eprintln!("pactl is unavailable: {error}"))
        .ok()?;
    if !output.status.success() {
        eprintln!(
            "pactl {args:?}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn arguments(action: &Action) -> Vec<String> {
    let target = |target: Target| match target {
        Target::Speaker => ("sink", "@DEFAULT_SINK@".to_string()),
        Target::Microphone => ("source", "@DEFAULT_SOURCE@".to_string()),
        Target::App(index) => ("sink-input", index.to_string()),
    };
    match action {
        Action::ToggleMute(of) => {
            let (kind, name) = target(*of);
            vec![format!("set-{kind}-mute"), name, "toggle".into()]
        }
        Action::Volume(of, volume) => {
            let (kind, name) = target(*of);
            vec![
                format!("set-{kind}-volume"),
                name,
                format!("{}%", (*volume).min(LOUDEST)),
            ]
        }
        Action::Default(of, name) => {
            vec![format!("set-default-{}", target(*of).0), name.clone()]
        }
        // One command per device, see `run`.
        Action::Step(..) | Action::MuteMicrophones(_) => Vec::new(),
    }
}

fn run(action: &Action) {
    if let Action::MuteMicrophones(muted) = action {
        let muted = if *muted { "1" } else { "0" };
        for device in &read().0.inputs {
            pactl(&["set-source-mute", &device.name, muted]);
        }
        return;
    }
    let args = arguments(action);
    if !args.is_empty() {
        pactl(&args.iter().map(String::as_str).collect::<Vec<_>>());
    }
}

fn work(receiver: &mpsc::Receiver<Job>) {
    while let Ok(job) = receiver.recv() {
        let mut jobs = vec![job];
        thread::sleep(Duration::from_millis(15));
        jobs.extend(receiver.try_iter());
        let actions: Vec<&Action> = jobs
            .iter()
            .filter_map(|job| match job {
                Job::Apply(action) => Some(action),
                Job::Refresh => None,
            })
            .collect();
        for (at, action) in actions.iter().enumerate() {
            let replaced = matches!(action, Action::Volume(target, _)
                if actions[at + 1..].iter().any(|later| matches!(later, Action::Volume(t, _) if t == target)));
            if !replaced {
                run(action);
            }
        }
        if let Ok(mut shared) = SHARED.lock() {
            shared.applied += actions.len() as u64;
        }
        refresh();
    }
}

fn watch(events: &mpsc::Sender<Job>) {
    loop {
        let child = Command::new("pactl")
            .env("LC_ALL", "C")
            .arg("subscribe")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut child) = child {
            if let Some(output) = child.stdout.take() {
                for line in BufReader::new(output).lines().map_while(Result::ok) {
                    let ours = ["on sink", "on source", "on server", "on card"]
                        .iter()
                        .any(|kind| line.contains(kind));
                    if ours && events.send(Job::Refresh).is_err() {
                        return;
                    }
                }
            }
            let _ = child.wait();
        }
        thread::sleep(Duration::from_secs(3));
        if events.send(Job::Refresh).is_err() {
            return;
        }
    }
}

fn clean(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control())
        .take(NAME_LIMIT)
        .collect()
}

fn level(entry: &Value) -> Level {
    let volume = entry["volume"]
        .as_object()
        .and_then(|channels| channels.values().next())
        .and_then(|channel| channel["value_percent"].as_str())
        .and_then(|percent| percent.trim().trim_end_matches('%').parse().ok())
        .unwrap_or(0);
    Level {
        volume,
        muted: entry["mute"].as_bool().unwrap_or(false),
    }
}

fn entries(json: &str) -> Vec<Value> {
    serde_json::from_str(json).unwrap_or_default()
}

fn devices(json: &str) -> Vec<Device> {
    entries(json)
        .iter()
        .filter_map(|entry| {
            let name = entry["name"].as_str()?;
            if name.ends_with(".monitor") {
                return None;
            }
            Some(Device {
                name: name.to_string(),
                description: clean(entry["description"].as_str().unwrap_or(name)),
                level: level(entry),
            })
        })
        .collect()
}

fn streams(json: &str) -> Vec<Stream> {
    entries(json)
        .iter()
        .filter_map(|entry| {
            let properties = &entry["properties"];
            let name = ["application.name", "media.name"]
                .iter()
                .find_map(|key| properties[*key].as_str())?;
            Some(Stream {
                index: entry["index"].as_u64()?.try_into().ok()?,
                name: clean(&apps::name(name)),
                level: level(entry),
            })
        })
        .take(STREAM_LIMIT)
        .collect()
}

/// Whether one of the streams recording is from a microphone, not from what
/// the speakers play, and is not paused.
fn captures(outputs: &str, sources: &str) -> bool {
    let microphones: Vec<u64> = entries(sources)
        .iter()
        .filter(|source| {
            source["name"]
                .as_str()
                .is_some_and(|name| !name.ends_with(".monitor"))
        })
        .filter_map(|source| source["index"].as_u64())
        .collect();
    entries(outputs).iter().any(|stream| {
        stream["corked"].as_bool() != Some(true)
            // Volume meters listen without recording anything.
            && stream["properties"]["application.name"] != voice::METER
            && stream["properties"]["application.id"] != "org.PulseAudio.pavucontrol"
            && stream["source"]
                .as_u64()
                .is_some_and(|source| microphones.contains(&source))
    })
}

fn refresh() {
    let Ok(asked) = SHARED.lock().map(|shared| shared.asked) else {
        return;
    };
    let list = |kind| pactl(&["-f", "json", "list", kind]).unwrap_or_default();
    let sources = list("sources");
    let state = State {
        recording: captures(&list("source-outputs"), &sources),
        outputs: devices(&list("sinks")),
        inputs: devices(&sources),
        streams: streams(&list("sink-inputs")),
        output: pactl(&["get-default-sink"]).unwrap_or_default(),
        input: pactl(&["get-default-source"]).unwrap_or_default(),
    };
    voice::follow(state.recording && settings::TRAY_MICROPHONE.get() == 1);
    if let Ok(mut shared) = SHARED.lock() {
        shared.answer(state, asked);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SINKS: &str = r#"[{"name":"alsa.out","description":"Speakers\n","mute":false,
        "volume":{"front-left":{"value":26214,"value_percent":"40%"}}},
        {"name":"alsa.out.monitor","description":"Monitor","mute":false,"volume":{}}]"#;

    #[test]
    fn monitors_are_hidden_and_names_cleaned() {
        let list = devices(SINKS);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].description, "Speakers");
        assert_eq!(
            list[0].level,
            Level {
                volume: 40,
                muted: false
            }
        );
        assert!(devices("not json").is_empty());
    }

    #[test]
    fn only_microphones_count_as_recording() {
        let sources = r#"[{"index":1,"name":"alsa.out.monitor"},{"index":2,"name":"alsa.in"}]"#;
        assert!(captures(r#"[{"source":2,"corked":false}]"#, sources));
        assert!(!captures(r#"[{"source":1,"corked":false}]"#, sources));
        assert!(!captures(r#"[{"source":2,"corked":true}]"#, sources));
        assert!(!captures("[]", sources));
    }

    #[test]
    fn an_older_reading_does_not_move_a_slider_back() {
        let at = |volume| State {
            outputs: vec![Device {
                name: "out".to_string(),
                description: String::new(),
                level: Level {
                    volume,
                    muted: false,
                },
            }],
            output: "out".to_string(),
            ..State::default()
        };
        let volume = |shared: &Shared| shared.state.level(Target::Speaker).unwrap().volume;
        let mut shared = Shared {
            state: Arc::new(at(10)),
            generation: 0,
            asked: 0,
            applied: 0,
        };
        shared.ask(&Action::Volume(Target::Speaker, 40));
        // Read before the change was given to the server.
        shared.answer(at(10), 1);
        assert_eq!(volume(&shared), 40);
        shared.applied = 1;
        // Asked again while the server was being read.
        shared.ask(&Action::Volume(Target::Speaker, 60));
        shared.answer(at(40), 1);
        assert_eq!(volume(&shared), 60);
        shared.applied = 2;
        shared.answer(at(55), 2);
        assert_eq!(volume(&shared), 55);
    }

    #[test]
    fn a_change_shows_before_the_server_answers() {
        let mut state = State {
            outputs: devices(SINKS),
            output: "alsa.out".into(),
            ..State::default()
        };
        state.predict(&Action::ToggleMute(Target::Speaker));
        state.predict(&Action::Volume(Target::Speaker, 250));
        assert_eq!(
            state.level(Target::Speaker),
            Some(Level {
                volume: 100,
                muted: true
            })
        );
        assert_eq!(state.level(Target::Microphone), None);
    }
}
