//! Lets an assistant talk to Lume: MCP on the standard input and output, and
//! Lume's own socket on the other side. It decides nothing: Lume checks every
//! permission. A process of its own, so that a bad message cannot take the
//! session down.

mod lume;
mod tools;

use std::{
    io::{BufRead, Read, Write, stdin, stdout},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use lume::Lume;

/// Versions of the protocol whose messages used here are the same.
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const MOST_STEPS: usize = 30;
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
    guided: bool,
}

impl Server {
    /// The answer to a message, or nothing for a notification.
    fn answer(&mut self, message: &Value) -> Option<Value> {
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
                self.call(name, &parameters["arguments"])
            }
            _ => return Some(failure(Some(id), UNKNOWN, "unknown method")),
        };
        Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
    }

    fn call(&mut self, name: &str, arguments: &Value) -> Value {
        if name == "guide" {
            self.guided = true;
            return match tools::guide(arguments["topic"].as_str()) {
                Ok(text) => said(&text, false),
                Err(error) => said(&error, true),
            };
        }
        if !self.guided {
            return said(
                "Call `guide` first. It is short, and says how to work here.",
                true,
            );
        }
        if !tools::exists(name) {
            return said(&format!("There is no tool named {name}."), true);
        }
        match name {
            tools::WAIT => return self.wait(arguments),
            tools::BATCH => return self.batch(arguments),
            _ => {}
        }
        let mut arguments = arguments.clone();
        let see = arguments
            .as_object_mut()
            .and_then(|arguments| arguments.remove("see"))
            .filter(|_| tools::ACTIONS.contains(&name));
        if matches!(name, "click" | "fill" | "choose") && arguments["element"].is_null() {
            match self.find(name, &arguments) {
                Ok(element) => {
                    arguments = json!({
                        "element": element,
                        "text": arguments["text"],
                        "option": arguments["option"],
                        "force": arguments["force"],
                    });
                }
                Err(error) => return said(&error, true),
            }
        }
        let mut answer = match self.lume.ask(name, &arguments) {
            Ok(answer) => tools::content(&answer),
            Err(error) => return said(&error, true),
        };
        if let Some(see) = see.filter(|see| *see != false && !see.is_null())
            && let Some(content) = answer["content"].as_array_mut()
        {
            let picture = json!({ "front": true, "width": see["width"], "area": see["area"] });
            match self.lume.ask("screenshot", &picture) {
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

    /// The reference of the element with a name. Asks for the elements as the
    /// assistant would, so the permission for them is needed too.
    fn find(&mut self, tool: &str, arguments: &Value) -> Result<String, String> {
        let name = arguments["name"].as_str().unwrap_or_default().trim();
        if name.is_empty() || arguments["window"].is_null() {
            return Err("element is needed, or window and name.".into());
        }
        let search = json!({
            "window": arguments["window"],
            "filter": name,
            "role": arguments["role"],
        });
        let found = self.lume.ask("elements", &search)?;
        tools::pick(found.as_str().unwrap_or_default(), name, tool == "fill")
    }
}

impl Server {
    /// Looks again and again, which the assistant would otherwise do.
    fn wait(&mut self, arguments: &Value) -> Value {
        let text = arguments["text"]
            .as_str()
            .unwrap_or_default()
            .to_lowercase();
        if text.is_empty() {
            return said("text is needed.", true);
        }
        let gone = arguments["gone"].as_bool().unwrap_or(false);
        let seconds = arguments["seconds"].as_u64().unwrap_or(10).clamp(1, 60);
        let end = Instant::now() + Duration::from_secs(seconds);
        let window = &arguments["window"];
        loop {
            let found = if window.is_null() {
                self.lume.ask("windows", &json!({})).map(|windows| {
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
                self.lume.ask("elements", &search).map(|answer| {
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
                Ok(_) if window.is_null() => std::thread::sleep(Duration::from_millis(150)),
                Ok(_) => std::thread::sleep(Duration::from_millis(400)),
            }
        }
    }

    fn batch(&mut self, arguments: &Value) -> Value {
        let steps = arguments["steps"].as_array().cloned().unwrap_or_default();
        if steps.is_empty() || steps.len() > MOST_STEPS {
            return said(&format!("steps has from 1 to {MOST_STEPS} calls."), true);
        }
        let mut content = Vec::new();
        for (index, step) in steps.iter().enumerate() {
            let tool = step["tool"].as_str().unwrap_or_default();
            if tool == tools::BATCH {
                return said("A batch cannot have another one.", true);
            }
            let mut answer = self.call(tool, &step["arguments"]);
            let failed = answer["isError"] == true;
            let number = index + 1;
            content.push(json!({ "type": "text", "text": format!("{number}. {tool}:") }));
            if let Some(parts) = answer["content"].as_array_mut() {
                content.append(parts);
            }
            if failed {
                let left = steps.len() - number;
                let text = format!("Stopped here: {left} not done.");
                content.push(json!({ "type": "text", "text": text }));
                return json!({ "content": content, "isError": true });
            }
        }
        json!({ "content": content, "isError": false })
    }
}

fn said(text: &str, error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": error })
}

fn failure(id: Option<Value>, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn main() -> std::io::Result<()> {
    let mut server = Server::default();
    let mut input = stdin().lock();
    loop {
        let mut line = Vec::new();
        if (&mut input).take(LONGEST).read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if line.trim_ascii().is_empty() {
            continue;
        }
        let answer = match serde_json::from_slice::<Value>(&line) {
            Ok(message) => server.answer(&message),
            Err(_) => Some(failure(None, PARSE, "not JSON")),
        };
        if let Some(answer) = answer {
            let mut output = stdout().lock();
            writeln!(output, "{answer}")?;
            output.flush()?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(server: &mut Server, name: &str, arguments: Value) -> Value {
        let message = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": name, "arguments": arguments },
        });
        server.answer(&message).unwrap()["result"].clone()
    }

    #[test]
    fn it_greets_in_the_version_that_was_asked() {
        let mut server = Server::default();
        let hello = |version: &str| {
            json!({
                "jsonrpc": "2.0", "id": 0, "method": "initialize",
                "params": { "protocolVersion": version },
            })
        };
        let answer = server.answer(&hello("2025-03-26")).unwrap();
        assert_eq!(answer["result"]["protocolVersion"], "2025-03-26");
        let answer = server.answer(&hello("1999-01-01")).unwrap();
        assert_eq!(answer["result"]["protocolVersion"], VERSIONS[0]);
        let started = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert!(server.answer(&started).is_none());
        let strange = json!({ "jsonrpc": "2.0", "id": 2, "method": "strange" });
        assert_eq!(server.answer(&strange).unwrap()["error"]["code"], UNKNOWN);
        assert!(server.answer(&json!([])).is_some());
        assert!(server.answer(&json!({ "id": 1, "result": {} })).is_none());
    }

    #[test]
    fn nothing_works_before_the_guide() {
        let mut server = Server::default();
        let answer = call(&mut server, "windows", json!({}));
        assert_eq!(answer["isError"], true);
        assert!(
            answer["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("guide")
        );
        assert_eq!(call(&mut server, "guide", json!({}))["isError"], false);
        let steps = json!({ "steps": [{ "tool": "guide" }, { "tool": "x" }, { "tool": "y" }] });
        let answer = call(&mut server, "batch", steps);
        assert_eq!(answer["isError"], true);
        let last = answer["content"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        assert!(last["text"].as_str().unwrap().contains("1 not done"));
        let answer = call(&mut server, "nothing", json!({}));
        assert!(
            answer["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("nothing")
        );
    }
}
