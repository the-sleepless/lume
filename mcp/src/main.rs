//! Lets an assistant talk to Lume: MCP on the standard input and output, and
//! Lume's own socket on the other side. It decides nothing: Lume checks every
//! permission. A process of its own, so that a bad message cannot take the
//! session down.

mod jobs;
mod lume;
mod tools;
mod watch;

use std::{
    collections::HashMap,
    io::{BufRead, Read, Write, stdin, stdout},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use jobs::Jobs;
use lume::{CANCELLED, Call, Lume, lock};

/// Versions of the protocol whose messages used here are the same.
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const MOST_STEPS: usize = 30;
const MOST_LANES: usize = 8;
/// Commands over this have to be jobs.
const LONGEST_CALL: u64 = 120;
/// No limit in practice, and still a time that a clock can add.
const UNLIMITED: u64 = 365 * 24 * 3600;
/// Programs drop a call that says nothing for long, so it says it goes on.
const BEAT: Duration = if cfg!(test) {
    Duration::from_millis(20)
} else {
    Duration::from_secs(25)
};
/// What an action does shows in so long, or nothing changed.
const SEEN: u64 = 3;
const NO_WINDOW: &str = "there is no such window";
/// Between two readings of what is watched.
const SETTLE: Duration = Duration::from_millis(300);
const SLOWEST: Duration = Duration::from_secs(5);
const LONGEST: u64 = 4 * 1024 * 1024;
const INSTRUCTIONS: &str = "Call `guide` first: every other tool answers only that until you do.";

const PARSE: i64 = -32700;
const INVALID: i64 = -32600;
const UNKNOWN: i64 = -32601;
const PARAMETERS: i64 = -32602;

#[derive(Default)]
struct Server {
    lume: Lume,
    /// Nothing else works before it, whatever the assistant's program does with
    /// the instructions.
    guided: AtomicBool,
    jobs: Jobs,
    /// What was last seen of what is watched, so that nothing that changes
    /// between two waits is lost.
    seen: Mutex<HashMap<String, String>>,
    /// Calls that are going on, by the id of their messages.
    running: Mutex<HashMap<String, Arc<Call>>>,
}

impl Server {
    /// Calls get a thread each, or one that waits would hold all the others.
    /// Only the guide is answered in its turn, because it opens the rest.
    fn hear(self: &Arc<Self>, message: Value, say: impl Fn(&Value) + Send + Sync + 'static) {
        if message["method"] == "notifications/cancelled" {
            let name = message["params"]["requestId"].to_string();
            let call = lock(&self.running).get(&name).cloned();
            if let Some(call) = call {
                self.lume.cancel(&call);
            }
            return;
        }
        let call = Arc::<Call>::default();
        let name = message["id"].to_string();
        let slow = message["method"] == "tools/call"
            && !message["id"].is_null()
            && message["params"]["name"] != "guide";
        if !slow {
            if let Some(answer) = self.answer(&message, &call) {
                say(&answer);
            }
            return;
        }
        lock(&self.running).insert(name.clone(), call.clone());
        let server = self.clone();
        thread::spawn(move || {
            let say = Arc::new(say);
            let token = message["params"]["_meta"]["progressToken"].clone();
            let beat = (!token.is_null()).then(|| beating(token, say.clone()));
            let answer = server.answer(&message, &call);
            // No progress may follow the answer.
            if let Some((stop, beat)) = beat {
                drop(stop);
                let _ = beat.join();
            }
            lock(&server.running).remove(&name);
            // The protocol wants no answer to what was cancelled.
            if let Some(answer) = answer.filter(|_| !call.cancelled()) {
                say(&answer);
            }
        });
    }

    /// The answer to a message, or nothing for a notification.
    fn answer(self: &Arc<Self>, message: &Value, call: &Call) -> Option<Value> {
        let id = message.get("id").cloned();
        let Some(method) = message["method"].as_str() else {
            // An answer to something never asked is not worth one.
            let reply = message.get("result").or(message.get("error")).is_some();
            return (!reply).then(|| failure(id, INVALID, "not a request"));
        };
        let id = id?;
        let parameters = &message["params"];
        let result = match method {
            "initialize" => {
                let asked = parameters["protocolVersion"].as_str().unwrap_or_default();
                let version = VERSIONS
                    .into_iter()
                    .find(|version| *version == asked)
                    .unwrap_or(VERSIONS[0]);
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "lume", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": INSTRUCTIONS,
                })
            }
            "ping" => json!({}),
            "tools/list" => json!({ "tools": tools::list() }),
            "tools/call" => {
                let Some(name) = parameters["name"].as_str() else {
                    return Some(failure(Some(id), PARAMETERS, "no tool was named"));
                };
                self.call(call, name, &parameters["arguments"])
            }
            _ => return Some(failure(Some(id), UNKNOWN, "unknown method")),
        };
        Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
    }

    fn call(self: &Arc<Self>, call: &Call, name: &str, arguments: &Value) -> Value {
        if name == "guide" {
            self.guided.store(true, Ordering::SeqCst);
            return match tools::guide(arguments["topic"].as_str()) {
                Ok(text) => said(&text, false),
                Err(error) => said(&error, true),
            };
        }
        if !self.guided.load(Ordering::SeqCst) {
            return said(
                "Call `guide` first. It is short, and says how to work here.",
                true,
            );
        }
        if !tools::exists(name) {
            return said(&format!("There is no tool named {name}."), true);
        }
        let mut arguments = arguments.clone();
        let background = arguments
            .as_object_mut()
            .and_then(|arguments| arguments.remove("background"));
        if background == Some(Value::Bool(true)) {
            if !tools::BACKGROUND.contains(&name) {
                return said(&format!("{name} cannot be a job."), true);
            }
            // One inside a job is just a part of it.
            if !call.background {
                return self.start(name, arguments);
            }
        }
        match name {
            tools::WAIT => return self.wait(call, &arguments),
            tools::BATCH => return self.batch(call, &arguments),
            tools::JOBS => return self.jobs(call, &arguments),
            _ => {}
        }
        if name == "screenshot" && !arguments["seconds"].is_null() {
            match time(&arguments["seconds"]) {
                Ok(seconds) => arguments["seconds"] = seconds.into(),
                Err(error) => return said(&error, true),
            }
        }
        let long = arguments["seconds"].as_u64().unwrap_or(0) > LONGEST_CALL;
        if matches!(name, "run" | "admin") && long && !call.background {
            let text = format!("Over {LONGEST_CALL} seconds it needs background: true.");
            return said(&text, true);
        }
        let see = arguments
            .as_object_mut()
            .and_then(|arguments| arguments.remove("see"));
        let see = seeing(name, see);
        if matches!(name, "click" | "fill" | "choose") && arguments["element"].is_null() {
            match self.find(call, name, &arguments) {
                Ok(element) => {
                    arguments = json!({
                        "element": element,
                        "text": arguments["text"],
                        "option": arguments["option"],
                        "focus": arguments["focus"],
                    });
                }
                Err(error) => return self.failed(call, &error),
            }
        }
        // How it was before, so that the picture tells what the action changed.
        // What opens has no before.
        if let Some(see) = &see
            && name != "open"
        {
            let mut before = picture(see, &arguments["window"]);
            before["element"] = arguments["element"].clone();
            before["front"] = (before["window"].is_null() && before["element"].is_null()).into();
            before["baseline"] = true.into();
            // Without the permission there is no picture either, and that says so.
            let _ = self.lume.ask(call, "screenshot", &before);
        }
        let (mut answer, done) = match self.lume.ask(call, name, &arguments) {
            Ok(answer) => (tools::content(&answer), answer),
            Err(error) => return self.failed(call, &error),
        };
        // Nothing opened, so there is nothing of it to see.
        if let Some(see) = see.filter(|_| done["note"].is_null())
            && let Some(content) = answer["content"].as_array_mut()
        {
            // What was done behind is seen there.
            let mut picture = picture(&see, &done["window"]);
            picture["front"] = done["window"].is_null().into();
            picture["after"] = true.into();
            picture["seconds"] = SEEN.into();
            match self.lume.ask(call, "screenshot", &picture) {
                Ok(picture) => {
                    if let Some(parts) = tools::content(&picture)["content"].as_array_mut() {
                        content.append(parts);
                    }
                }
                // Not a failure of the call, or it would be done again.
                Err(error) => content.push(json!({
                    "type": "text",
                    "text": format!("{name} was done, do not repeat it. No picture: {error}"),
                })),
            }
        }
        answer
    }

    /// An error, with the windows there are when it named one that left.
    fn failed(&self, call: &Call, error: &str) -> Value {
        if !error.contains(NO_WINDOW) {
            return said(error, true);
        }
        match self.lume.ask(call, "windows", &json!({})) {
            Ok(windows) => said(&format!("{error}. There are: {windows}"), true),
            Err(_) => said(error, true),
        }
    }

    /// The reference of the element with a name. Asks for the elements as the
    /// assistant would, so the permission for them is needed too.
    fn find(&self, call: &Call, tool: &str, arguments: &Value) -> Result<String, String> {
        let name = arguments["name"].as_str().unwrap_or_default().trim();
        if name.is_empty() || arguments["window"].is_null() {
            return Err("element is needed, or window and name.".into());
        }
        let search = json!({
            "window": arguments["window"],
            "filter": name,
            "role": arguments["role"],
        });
        let found = self.lume.ask(call, "elements", &search)?;
        tools::pick(found.as_str().unwrap_or_default(), name, tool == "fill")
    }
}

impl Server {
    /// Looks again and again, which the assistant would otherwise do.
    fn wait(&self, call: &Call, arguments: &Value) -> Value {
        let text = arguments["text"]
            .as_str()
            .unwrap_or_default()
            .to_lowercase();
        let watched =
            !arguments["element"].is_null() || !arguments["name"].is_null() || text.is_empty();
        if watched {
            return self.watch(call, arguments, &text);
        }
        let gone = arguments["gone"].as_bool().unwrap_or(false);
        let seconds = match time(&arguments["seconds"]) {
            Ok(seconds) => seconds.unwrap_or(UNLIMITED).max(1),
            Err(error) => return said(&error, true),
        };
        let end = Instant::now() + Duration::from_secs(seconds);
        let window = &arguments["window"];
        loop {
            let found = if window.is_null() {
                self.lume.ask(call, "windows", &json!({})).map(|windows| {
                    let titles = windows.as_array().into_iter().flatten();
                    let found: Vec<Value> = titles
                        .filter(|window| {
                            let title = window["title"].as_str().unwrap_or_default();
                            title.to_lowercase().contains(&text)
                        })
                        .cloned()
                        .collect();
                    if found.is_empty() {
                        String::new()
                    } else {
                        json!(found).to_string()
                    }
                })
            } else {
                let search = json!({ "window": window, "filter": text });
                self.lume.ask(call, "elements", &search).map(|answer| {
                    let told = answer.as_str().unwrap_or_default();
                    if told == "nothing matches" {
                        String::new()
                    } else {
                        told.to_string()
                    }
                })
            };
            match found {
                // The window of the element left, and the element with it.
                Err(error) if gone && error.contains("no such window") => {
                    return said("It left.", false);
                }
                Err(error) => return said(&error, true),
                Ok(found) if gone && found.is_empty() => return said("It left.", false),
                Ok(found) if !gone && !found.is_empty() => return said(&found, false),
                Ok(_) if Instant::now() >= end => {
                    return said(&format!("Nothing changed in {seconds} s."), true);
                }
                // Elements are more work for the application.
                Ok(_) if window.is_null() => call.pause(Duration::from_millis(150)),
                Ok(_) => call.pause(Duration::from_millis(400)),
            }
        }
    }

    /// Waits until the elements of a window, or inside one of them, change, and
    /// tells how.
    fn watch(&self, call: &Call, arguments: &Value, text: &str) -> Value {
        let mut element = arguments["element"].clone();
        let window = &arguments["window"];
        if element.is_null() && !arguments["name"].is_null() {
            element = match self.find(call, "wait", arguments) {
                Ok(element) => element.into(),
                Err(error) => return self.failed(call, &error),
            };
        }
        if element.is_null() && window.is_null() {
            return said("text, window or element is needed.", true);
        }
        let gone = arguments["gone"].as_bool().unwrap_or(false);
        let seconds = match time(&arguments["seconds"]) {
            Ok(seconds) => seconds.unwrap_or(UNLIMITED).max(1),
            Err(error) => return said(&error, true),
        };
        let end = Instant::now() + Duration::from_secs(seconds);
        let search = json!({ "window": window, "element": element, "all": true });
        let key = search.to_string();
        let read = || {
            let answer = self.lume.ask(call, "elements", &search)?;
            Ok::<_, String>(answer.as_str().unwrap_or_default().to_string())
        };
        let mut before = lock(&self.seen).get(&key).cloned();
        loop {
            let began = Instant::now();
            let mut now = match read() {
                Ok(now) => now,
                Err(error) if gone && error.contains("not there any more") => {
                    return said("It left.", false);
                }
                Err(error) => return self.failed(call, &error),
            };
            // An application that is slow to read is asked less often.
            let pause = (began.elapsed() * 4).clamp(SETTLE, SLOWEST);
            let first = before.get_or_insert_with(|| now.clone());
            if !gone && watch::changes(first, &now, text).is_some() {
                // What arrives is often drawn in parts.
                for _ in 0..4 {
                    call.pause(SETTLE);
                    match read() {
                        Ok(next) if next != now => now = next,
                        _ => break,
                    }
                }
                if let Some(told) = watch::changes(first, &now, text) {
                    lock(&self.seen).insert(key, now);
                    return said(&told, false);
                }
            }
            if Instant::now() >= end || call.cancelled() {
                lock(&self.seen).insert(key, first.clone());
                return said(&format!("Nothing changed in {seconds} s."), true);
            }
            call.pause(pause);
        }
    }

    /// Goes on with a call in a thread, and answers with its number.
    fn start(self: &Arc<Self>, name: &str, arguments: Value) -> Value {
        let call = Arc::new(Call::in_background());
        let number = match self.jobs.start(about(name, &arguments), call.clone()) {
            Ok(number) => number,
            Err(error) => return said(&error, true),
        };
        let (server, name) = (self.clone(), name.to_string());
        thread::spawn(move || {
            let result = server.call(&call, &name, &arguments);
            server.jobs.end(number, result);
        });
        let text = format!("Job {number} started. `jobs` with wait gives its answer.");
        said(&text, false)
    }

    fn jobs(&self, call: &Call, arguments: &Value) -> Value {
        let number = arguments["job"].as_u64();
        match arguments["action"].as_str().unwrap_or("list") {
            "list" => said(&self.jobs.told(), false),
            "cancel" => match number.and_then(|number| self.jobs.call(number)) {
                Some(job) => {
                    self.lume.cancel(&job);
                    said("Cancelled.", false)
                }
                None => said("cancel needs the number of a job.", true),
            },
            "wait" => {
                let seconds = match time(&arguments["seconds"]) {
                    Ok(seconds) => seconds.unwrap_or(30).max(1),
                    Err(error) => return said(&error, true),
                };
                match self.jobs.wait(number, Duration::from_secs(seconds), call) {
                    Ok(Some((number, about, mut result))) => {
                        if let Some(content) = result["content"].as_array_mut() {
                            content.insert(0, text(&format!("Job {number}, {about}:")));
                        }
                        result
                    }
                    Ok(None) => said("Still going on.", false),
                    Err(error) => said(&error, true),
                }
            }
            _ => said("action is list, wait or cancel", true),
        }
    }

    fn batch(self: &Arc<Self>, call: &Call, arguments: &Value) -> Value {
        let lanes: Vec<&Vec<Value>> = match (&arguments["steps"], &arguments["lanes"]) {
            (Value::Array(steps), Value::Null) => vec![steps],
            (Value::Null, Value::Array(lanes)) => {
                lanes.iter().filter_map(Value::as_array).collect()
            }
            _ => return said("batch needs either steps or lanes.", true),
        };
        let count: usize = lanes.iter().map(|lane| lane.len()).sum();
        if count == 0 || count > MOST_STEPS || lanes.len() > MOST_LANES {
            let text =
                format!("From 1 to {MOST_STEPS} calls in all, in {MOST_LANES} lanes at most.");
            return said(&text, true);
        }
        // Before anything is done.
        let nested = |step: &&Value| {
            let tool = step["tool"].as_str().unwrap_or_default();
            tool == tools::BATCH || tool == tools::JOBS
        };
        if lanes
            .iter()
            .any(|lane| lane.iter().any(|step| nested(&step)))
        {
            return said("A batch cannot have batch or jobs in it.", true);
        }
        if let [steps] = lanes.as_slice() {
            let (content, failed) = self.steps(call, steps, "");
            return json!({ "content": content, "isError": failed });
        }
        let (mut content, mut failed) = (Vec::new(), false);
        thread::scope(|scope| {
            let going: Vec<_> = lanes
                .iter()
                .enumerate()
                .map(|(index, steps)| {
                    let lane = format!("Lane {}, ", index + 1);
                    scope.spawn(move || self.steps(call, steps, &lane))
                })
                .collect();
            for lane in going {
                match lane.join() {
                    Ok((parts, stopped)) => {
                        content.extend(parts);
                        failed |= stopped;
                    }
                    Err(_) => failed = true,
                }
            }
        });
        json!({ "content": content, "isError": failed })
    }

    /// Calls in order, up to the first that fails, and whether one did.
    fn steps(self: &Arc<Self>, call: &Call, steps: &[Value], lane: &str) -> (Vec<Value>, bool) {
        let mut content = Vec::new();
        for (index, step) in steps.iter().enumerate() {
            let tool = step["tool"].as_str().unwrap_or_default();
            let mut arguments = step["arguments"].clone();
            // Only the end of a lane is worth a picture that nobody asked for.
            if index + 1 < steps.len() && tools::SEEING.contains(&tool) {
                if arguments.is_null() {
                    arguments = json!({});
                }
                if let Some(arguments) = arguments.as_object_mut() {
                    arguments.entry("see").or_insert(false.into());
                }
            }
            let mut answer = if call.cancelled() {
                said(CANCELLED, true)
            } else {
                self.call(call, tool, &arguments)
            };
            let number = index + 1;
            content.push(text(&format!("{lane}{number}. {tool}:")));
            if let Some(parts) = answer["content"].as_array_mut() {
                content.append(parts);
            }
            if answer["isError"] == true {
                let left = steps.len() - number;
                content.push(text(&format!("{lane}stopped here: {left} not done.")));
                return (content, true);
            }
        }
        (content, false)
    }
}

/// A time as seconds, or as `30s`, `5m` or `2h`; nothing if absent.
fn time(value: &Value) -> Result<Option<u64>, String> {
    let wrong = || "seconds is a number, or such as 30s, 5m or 2h".to_string();
    let seconds = match value {
        Value::Null => return Ok(None),
        Value::String(text) => {
            let text = text.trim();
            let (number, unit) = match text.char_indices().next_back() {
                Some((at, 's')) => (&text[..at], 1),
                Some((at, 'm')) => (&text[..at], 60),
                Some((at, 'h')) => (&text[..at], 3600),
                _ => (text, 1),
            };
            let number: u64 = number.trim().parse().map_err(|_| wrong())?;
            number.saturating_mul(unit)
        }
        value => value.as_u64().ok_or_else(wrong)?,
    };
    Ok(Some(seconds.min(UNLIMITED)))
}

/// Says that the call goes on, until what is returned is dropped.
fn beating(
    token: Value,
    say: Arc<impl Fn(&Value) + Send + Sync + 'static>,
) -> (mpsc::Sender<()>, thread::JoinHandle<()>) {
    let (stop, stopped) = mpsc::channel();
    let beat = thread::spawn(move || {
        let mut progress = 0;
        while stopped.recv_timeout(BEAT) == Err(mpsc::RecvTimeoutError::Timeout) {
            progress += 1;
            say(&json!({
                "jsonrpc": "2.0",
                "method": "notifications/progress",
                "params": { "progressToken": token, "progress": progress },
            }));
        }
    });
    (stop, beat)
}

/// The picture to take with an action, if one is: as `see` says, or else for
/// those that change what is in sight.
fn seeing(tool: &str, see: Option<Value>) -> Option<Value> {
    match see {
        Some(Value::Bool(false)) => None,
        Some(see) if !see.is_null() => tools::ACTIONS.contains(&tool).then_some(see),
        _ => tools::SEEING.contains(&tool).then_some(Value::Bool(true)),
    }
}

fn picture(see: &Value, window: &Value) -> Value {
    json!({ "window": window, "width": see["width"], "area": see["area"] })
}

/// A call in a few words, for the list of jobs.
fn about(name: &str, arguments: &Value) -> String {
    let what = ["command", "text", "window"]
        .iter()
        .find(|key| !arguments[**key].is_null())
        .map(|key| arguments[*key].to_string())
        .unwrap_or_default();
    let what: String = what.chars().take(60).collect();
    format!("{name} {what}").trim_end().to_string()
}

fn text(text: &str) -> Value {
    json!({ "type": "text", "text": text })
}

fn said(text: &str, error: bool) -> Value {
    json!({ "content": [self::text(text)], "isError": error })
}

fn failure(id: Option<Value>, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn main() -> std::io::Result<()> {
    let server = Arc::new(Server::default());
    let mut input = stdin().lock();
    loop {
        let mut line = Vec::new();
        if (&mut input).take(LONGEST).read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if line.trim_ascii().is_empty() {
            continue;
        }
        match serde_json::from_slice::<Value>(&line) {
            Ok(message) => server.hear(message, say),
            Err(_) => say(&failure(None, PARSE, "not JSON")),
        }
    }
}

/// One line at a time, whichever thread it comes from.
fn say(answer: &Value) {
    let mut output = stdout().lock();
    // Without anyone to hear, the input ends too, and the program with it.
    let _ = writeln!(output, "{answer}").and_then(|()| output.flush());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(server: &Arc<Server>, name: &str, arguments: Value) -> Value {
        let message = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": name, "arguments": arguments },
        });
        server.answer(&message, &Call::default()).unwrap()["result"].clone()
    }

    #[test]
    fn pictures_come_with_actions_unless_refused() {
        assert!(seeing("click", None).is_some());
        assert!(seeing("window", None).is_none());
        assert!(seeing("window", Some(json!(true))).is_some());
        assert!(seeing("click", Some(json!(false))).is_none());
        assert!(seeing("windows", Some(json!(true))).is_none());
    }

    #[test]
    fn it_greets_in_the_version_that_was_asked() {
        let server = Arc::new(Server::default());
        let hello = |version: &str| {
            json!({
                "jsonrpc": "2.0", "id": 0, "method": "initialize",
                "params": { "protocolVersion": version },
            })
        };
        let answer = server
            .answer(&hello("2025-03-26"), &Call::default())
            .unwrap();
        assert_eq!(answer["result"]["protocolVersion"], "2025-03-26");
        let answer = server
            .answer(&hello("1999-01-01"), &Call::default())
            .unwrap();
        assert_eq!(answer["result"]["protocolVersion"], VERSIONS[0]);
        let started = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert!(server.answer(&started, &Call::default()).is_none());
        let strange = json!({ "jsonrpc": "2.0", "id": 2, "method": "strange" });
        assert_eq!(
            server.answer(&strange, &Call::default()).unwrap()["error"]["code"],
            UNKNOWN
        );
        assert!(server.answer(&json!([]), &Call::default()).is_some());
        assert!(
            server
                .answer(&json!({ "id": 1, "result": {} }), &Call::default())
                .is_none()
        );
    }

    #[test]
    fn nothing_works_before_the_guide() {
        let server = Arc::new(Server::default());
        let answer = call(&server, "windows", json!({}));
        assert_eq!(answer["isError"], true);
        assert!(
            answer["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("guide")
        );
        assert_eq!(call(&server, "guide", json!({}))["isError"], false);
        let steps = json!({ "steps": [{ "tool": "guide" }, { "tool": "x" }, { "tool": "y" }] });
        let answer = call(&server, "batch", steps);
        assert_eq!(answer["isError"], true);
        let last = answer["content"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        assert!(last["text"].as_str().unwrap().contains("1 not done"));
        let answer = call(&server, "nothing", json!({}));
        assert!(
            answer["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("nothing")
        );
    }

    #[test]
    fn times_are_read_and_have_no_limit_of_their_own() {
        for (given, seconds) in [
            (json!(90), 90),
            (json!("90"), 90),
            (json!("30s"), 30),
            (json!("5m"), 300),
            (json!("2h"), 7200),
            (json!("999999999h"), UNLIMITED),
        ] {
            assert_eq!(time(&given), Ok(Some(seconds)), "{given}");
        }
        assert_eq!(time(&Value::Null), Ok(None));
        for wrong in [json!("soon"), json!(""), json!("m"), json!(-1), json!(1.5)] {
            assert!(time(&wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_long_call_says_that_it_goes_on() {
        let server = Arc::new(Server::default());
        call(&server, "guide", json!({}));
        let job = server.jobs.start("long".into(), Arc::default()).unwrap();
        let (send, said) = std::sync::mpsc::channel();
        let message = json!({
            "jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": {
                "name": "jobs",
                "arguments": { "action": "wait", "seconds": "2h" },
                "_meta": { "progressToken": "t" },
            },
        });
        server.hear(message, move |answer| send.send(answer.clone()).unwrap());
        let first = said.recv().unwrap();
        assert_eq!(first["method"], "notifications/progress");
        assert_eq!(first["params"]["progressToken"], "t");
        assert_eq!(said.recv().unwrap()["params"]["progress"], 2);
        server.jobs.end(job, self::said("over", false));
        let answer = said.iter().find(|said| said["id"] == 7).unwrap();
        assert_eq!(answer["result"]["content"][1]["text"], "over");
        // The sender left with the thread: nothing came after the answer.
        assert!(said.recv().is_err());
    }

    #[test]
    fn a_call_that_waits_does_not_hold_the_others() {
        let server = Arc::new(Server::default());
        let (send, said) = std::sync::mpsc::channel();
        let hear = |message: Value| {
            let send = send.clone();
            server.hear(message, move |answer| send.send(answer.clone()).unwrap());
        };
        let ask = |id: u32, name: &str, arguments: Value| {
            json!({
                "jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": { "name": name, "arguments": arguments },
            })
        };
        hear(ask(1, "guide", json!({})));
        assert_eq!(said.recv().unwrap()["id"], 1);
        let job = server.jobs.start("long".into(), Arc::default()).unwrap();
        hear(ask(2, "jobs", json!({ "action": "wait", "seconds": 50 })));
        hear(ask(3, "jobs", json!({ "action": "wait", "job": job })));
        hear(ask(4, "jobs", json!({})));
        let answer = said.recv().unwrap();
        assert_eq!(answer["id"], 4);
        // Cancelled, it ends without a word, and only the other one answers.
        while lock(&server.running).len() < 2 {
            thread::yield_now();
        }
        hear(json!({ "method": "notifications/cancelled", "params": { "requestId": 2 } }));
        while lock(&server.running).contains_key("2") {
            thread::yield_now();
        }
        server.jobs.end(job, self::said("over", false));
        let answer = said.recv().unwrap();
        assert_eq!(answer["id"], 3);
        assert_eq!(answer["result"]["content"][1]["text"], "over");
        assert!(said.try_recv().is_err());
    }

    #[test]
    fn lanes_fail_alone_and_have_no_batch_inside() {
        let server = Arc::new(Server::default());
        call(&server, "guide", json!({}));
        let lanes = json!({ "lanes": [
            [{ "tool": "x" }, { "tool": "guide" }],
            [{ "tool": "guide" }, { "tool": "guide" }],
        ] });
        let answer = call(&server, "batch", lanes);
        assert_eq!(answer["isError"], true);
        let told = answer["content"].to_string();
        assert!(told.contains("Lane 1, stopped here: 1 not done") && told.contains("Lane 2, 2."));
        for wrong in [
            json!({}),
            json!({ "lanes": [] }),
            json!({ "steps": [{ "tool": "guide" }], "lanes": [] }),
            json!({ "steps": [{ "tool": "guide" }, { "tool": "batch" }] }),
        ] {
            assert_eq!(call(&server, "batch", wrong)["isError"], true);
        }
    }
}
