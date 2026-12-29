//! What the assistant is told about each tool, and how answers reach it.

use serde_json::{Value, json};

const GUIDE: &str = include_str!("../GUIDE.md");
const TOPICS: &str = include_str!("../topics.md");
/// Done here, with the other tools.
pub const WAIT: &str = "wait";
pub const BATCH: &str = "batch";
/// Those that can also answer with a picture.
pub const ACTIONS: [&str; 8] = [
    "click", "fill", "choose", "pointer", "keys", "text", "open", "window",
];
/// Roles that do something when clicked, by a part of their name.
const CLICKED: [&str; 14] = [
    "button",
    "link",
    "menu item",
    "check",
    "radio",
    "tab",
    "combo",
    "list item",
    "entry",
    "text",
    "switch",
    "toggle",
    "slider",
    "tree item",
];
/// Longer texts are cut, so that one answer does not fill the context.
const LONGEST: usize = 16_000;

fn text(about: &str) -> Value {
    json!({ "type": "string", "description": about })
}

fn pair(about: &str) -> Value {
    json!({
        "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2,
        "description": about,
    })
}

fn number(about: &str) -> Value {
    json!({ "type": "integer", "description": about })
}

fn force() -> Value {
    json!({
        "type": "boolean",
        "description": "Go on even if the user touches the mouse or keyboard. Needs Force input",
    })
}

fn see() -> Value {
    json!({
        "description": "Also answer with a picture of the window in front, once it reacted",
        "anyOf": [
            { "type": "boolean" },
            {
                "type": "object",
                "properties": {
                    "width": number("Of the picture, 1000 by default"),
                    "area": {
                        "type": "array", "items": { "type": "integer" },
                        "minItems": 4, "maxItems": 4,
                        "description": "x, y, width and height inside the window",
                    },
                },
            },
        ],
    })
}

/// Name, what it does, its parameters and those that are required.
fn all() -> Vec<(&'static str, &'static str, Value, Vec<&'static str>)> {
    vec![
        (
            "guide",
            "Read this first, once. How to work on this computer.",
            json!({ "topic": text("logs, state, screen, elements, input, windows or commands") }),
            vec![],
        ),
        (
            "windows",
            "Every window: id, title, application, place and state. The front one comes first.",
            json!({}),
            vec![],
        ),
        (
            "state",
            "Monitors, usage of the computer, or settings.",
            json!({
                "about": { "type": "string", "enum": ["monitors", "usage", "settings"] },
                "filter": text("Part of the key of a setting"),
            }),
            vec!["about"],
        ),
        (
            "logs",
            "The latest lines of a log.",
            json!({
                "source": {
                    "type": "string",
                    "enum": ["lume", "system", "crashes", "lume-crashes", "assistants"],
                },
                "filter": text("Only lines with this text"),
                "lines": number("40 by default, 400 at most"),
            }),
            vec!["source"],
        ),
        (
            "screenshot",
            "A picture of a window, even a covered one, or of a monitor.",
            json!({
                "window": number("Id of a window"),
                "monitor": text("Name of a monitor"),
                "area": {
                    "type": "array", "items": { "type": "integer" },
                    "minItems": 4, "maxItems": 4,
                    "description": "x, y, width and height inside it",
                },
                "width": number("Of the picture, 1000 by default"),
            }),
            vec![],
        ),
        (
            "elements",
            "Buttons, fields and texts of a window, each with a reference such as e12.",
            json!({
                "window": number("Id of the window"),
                "filter": text("Only those with this text"),
                "role": text("Only this kind, such as button, text or menu item"),
            }),
            vec!["window"],
        ),
        (
            "click",
            "Click on an element, by its reference, or by its window and name without reading first.",
            json!({
                "element": text("Such as e12"),
                "window": number("Or the id of its window, with name"),
                "name": text("Its text, whole or a part"),
                "role": text("Its kind, if several have the name"),
                "see": see(),
                "force": force(),
            }),
            vec![],
        ),
        (
            "fill",
            "Replace what a field has by a text. Never for passwords.",
            json!({
                "text": text("The new text"),
                "element": text("Such as e12"),
                "window": number("Or the id of its window, with name"),
                "name": text("Name of the field, whole or a part"),
                "role": text("Its kind, if several have the name"),
                "see": see(),
                "force": force(),
            }),
            vec!["text"],
        ),
        (
            "choose",
            "Pick an option of a list or combo box, without opening it.",
            json!({
                "option": text("Its text, whole or a part"),
                "element": text("The list, such as e12"),
                "window": number("Or the id of its window, with name"),
                "name": text("Name of the list, whole or a part"),
                "role": text("Its kind, if several have the name"),
                "see": see(),
                "force": force(),
            }),
            vec!["option"],
        ),
        (
            "pointer",
            "Move, click, double click, drag or scroll, at a position of the desktop.",
            json!({
                "action": {
                    "type": "string",
                    "enum": ["move", "click", "double", "drag", "scroll"],
                },
                "at": pair("Where, or nothing for where the pointer is"),
                "to": pair("Where a drag ends"),
                "button": { "type": "string", "enum": ["left", "right", "middle"] },
                "by": number("Steps of the wheel, down is positive"),
                "across": { "type": "boolean", "description": "Scroll sideways" },
                "see": see(),
                "force": force(),
            }),
            vec!["action"],
        ),
        (
            "keys",
            "Press keys, such as ctrl+s. Several, one after the other, with spaces between.",
            json!({
                "keys": text("Such as ctrl+a Delete"),
                "window": number("Id of the window, brought to the front. The one there if absent"),
                "see": see(),
                "force": force(),
            }),
            vec!["keys"],
        ),
        (
            "text",
            "Type a text where the cursor of a window is, in any language.",
            json!({
                "text": text("At most 4000 characters"),
                "window": number("Id of the window. Absent only for a field of the desktop itself"),
                "see": see(),
                "force": force(),
            }),
            vec!["text"],
        ),
        (
            "open",
            "Open an installed application by its name.",
            json!({ "app": text("Name or id"), "see": see() }),
            vec!["app"],
        ),
        (
            "window",
            "Focus, move, resize or close a window.",
            json!({
                "id": number("Id of the window"),
                "action": {
                    "type": "string",
                    "enum": [
                        "focus", "minimize", "maximize", "restore", "fullscreen", "close",
                        "move", "desktop",
                    ],
                },
                "place": {
                    "type": "array", "items": { "type": "integer" },
                    "minItems": 4, "maxItems": 4,
                    "description": "x, y, width and height, for move",
                },
                "desktop": number("From 1, for desktop"),
                "see": see(),
            }),
            vec!["id", "action"],
        ),
        (
            "set",
            "Change a setting of Lume. `state` about settings tells the keys and values.",
            json!({ "key": text("Its key"), "value": { "description": "Name or number" } }),
            vec!["key", "value"],
        ),
        (
            "run",
            "Run a command as the user, in their home. They see it whole and accept it.",
            json!({
                "command": text("For sh, at most 700 bytes"),
                "seconds": number("Until it is ended: 20 by default, 120 at most"),
            }),
            vec!["command"],
        ),
        (
            "admin",
            "Run one command as root. The user accepts it and types their password.",
            json!({ "command": text("For sh"), "seconds": number("As in run") }),
            vec!["command"],
        ),
        (
            "inject",
            "Load a library inside a program. Dangerous: only when the user asked for it.",
            json!({
                "library": text("Whole path of a .so file"),
                "app": text("Id of an application, to open with it"),
                "window": number("Or a window of an open program"),
            }),
            vec!["library"],
        ),
        (
            WAIT,
            "Wait until a window or an element with a text appears, or leaves.",
            json!({
                "text": text("In the title of a window or in an element"),
                "window": number("Look at the elements of this window, not at titles"),
                "gone": { "type": "boolean", "description": "Until it leaves" },
                "seconds": number("10 by default, 60 at most"),
            }),
            vec!["text"],
        ),
        (
            BATCH,
            "Several calls in order. Stops at the first that fails.",
            json!({
                "steps": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "tool": { "type": "string" },
                            "arguments": { "type": "object" },
                        },
                        "required": ["tool"],
                    },
                },
            }),
            vec!["steps"],
        ),
    ]
}

pub fn list() -> Vec<Value> {
    all()
        .into_iter()
        .map(|(name, about, parameters, required)| {
            json!({
                "name": name,
                "description": about,
                "inputSchema": {
                    "type": "object",
                    "properties": parameters,
                    "required": required,
                },
            })
        })
        .collect()
}

pub fn exists(name: &str) -> bool {
    all().iter().any(|tool| tool.0 == name)
}

/// The element with this name, from the lines that `elements` answers. When it
/// is not clear which one, the lines are the error.
pub fn pick(lines: &str, name: &str, field: bool) -> Result<String, String> {
    let name = name.to_lowercase();
    let found: Vec<(&str, &str, &str)> = lines
        .lines()
        .filter(|line| !line.starts_with('['))
        .filter_map(|line| {
            let (reference, rest) = line.split_once(' ')?;
            let (role, rest) = rest.split_once(" \"")?;
            Some((reference, role, rest))
        })
        // Only a field tells what is in it.
        .filter(|(_, _, rest)| !field || rest.contains("\" text \""))
        .collect();
    if found.is_empty() {
        let kind = if field { "field" } else { "element" };
        return Err(format!(
            "No {kind} has this name. Read elements, or use a picture."
        ));
    }
    let whole = |(_, _, rest): &&(&str, &str, &str)| {
        rest.to_lowercase()
            .strip_prefix(&name)
            .is_some_and(|rest| rest.starts_with('"'))
    };
    let exact: Vec<_> = found.iter().filter(whole).collect();
    let cut = lines.lines().any(|line| line.starts_with('['));
    let near = if exact.is_empty() && !cut {
        found.iter().collect()
    } else {
        exact
    };
    // The text inside a button often has its name too.
    let useful =
        |(_, role, _): &&(&str, &str, &str)| CLICKED.iter().any(|kind| role.contains(kind));
    let clicked: Vec<_> = near.iter().copied().filter(useful).collect();
    match (near.as_slice(), clicked.as_slice()) {
        ([one], _) | (_, [one]) => Ok(one.0.to_string()),
        _ => Err(format!(
            "Nothing was done, several fit. Use a reference:\n{lines}"
        )),
    }
}

pub fn guide(topic: Option<&str>) -> Result<String, String> {
    let Some(topic) = topic.filter(|topic| !topic.is_empty()) else {
        return Ok(GUIDE.to_string());
    };
    TOPICS
        .split("# ")
        .filter_map(|part| part.split_once('\n'))
        .find(|(name, _)| *name == topic)
        .map(|(_, text)| text.trim().to_string())
        .ok_or_else(|| format!("There is no topic named {topic}."))
}

/// Lume answers with a text, a picture or both; anything else goes as JSON.
pub fn content(answer: &Value) -> Value {
    let mut parts = Vec::new();
    if let Some(picture) = answer["png"].as_str() {
        parts.push(json!({ "type": "image", "data": picture, "mimeType": "image/png" }));
    }
    let said = match (answer.as_str(), answer["text"].as_str()) {
        (Some(text), _) | (None, Some(text)) => text.to_string(),
        _ if parts.is_empty() => answer.to_string(),
        _ => String::new(),
    };
    if !said.is_empty() {
        parts.push(json!({ "type": "text", "text": cut(said) }));
    }
    json!({ "content": parts, "isError": false })
}

fn cut(mut text: String) -> String {
    let whole = text.len();
    if whole <= LONGEST {
        return text;
    }
    let end = (0..=LONGEST)
        .rev()
        .find(|&end| text.is_char_boundary(end))
        .unwrap_or(0);
    text.truncate(end);
    text.push_str(&format!(
        "\n[Cut at {end} of {whole} bytes: use a filter or ask for less.]"
    ));
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guide_is_short_and_its_topics_exist() {
        assert!(GUIDE.len() <= 2048, "{}", GUIDE.len());
        let (_, topics) = GUIDE.split_once("with a topic: ").unwrap();
        for topic in topics.trim().trim_end_matches('.').split(", ") {
            assert!(guide(Some(topic)).unwrap().len() < 1500, "{topic}");
        }
        assert!(guide(Some("nothing")).is_err());
        assert_eq!(guide(None).unwrap(), GUIDE);
    }

    #[test]
    fn a_name_finds_one_element_or_none() {
        let lines = "e1 button \"Send\"\ne2 label \"Send\"\ne3 button \"Send later\"\n\
                     e4 text \"Message\" text \"Send\"";
        assert_eq!(pick(lines, "send", false).unwrap(), "e1");
        assert_eq!(pick(lines, "Send later", false).unwrap(), "e3");
        assert_eq!(pick(lines, "later", false).unwrap_err().lines().count(), 5);
        assert_eq!(
            pick("e3 button \"Send later\"", "later", false).unwrap(),
            "e3"
        );
        assert_eq!(pick(lines, "message", true).unwrap(), "e4");
        assert!(pick("e1 button \"Same\"\ne2 button \"Same\"", "same", false).is_err());
        assert!(pick("nothing matches", "same", false).is_err());
        assert!(pick("e1 password \"Key\"", "key", true).is_err());
        // Something else may have it in what was left out.
        assert!(pick("e1 button \"Sender\"\n[2 more]", "send", false).is_err());
    }

    #[test]
    fn descriptions_are_brief() {
        for tool in list() {
            assert!(tool["description"].as_str().unwrap().len() <= 160, "{tool}");
        }
    }

    #[test]
    fn long_answers_are_cut_and_say_so() {
        let answer = content(&json!("é".repeat(LONGEST)));
        let text = answer["content"][0]["text"].as_str().unwrap();
        assert!(text.len() < LONGEST + 100 && text.contains("use a filter"));
        let answer = content(&json!({ "png": "AAAA", "text": "scale 2" }));
        assert_eq!(answer["content"][0]["type"], "image");
        assert_eq!(answer["content"][1]["text"], "scale 2");
        assert_eq!(content(&json!([1]))["content"][0]["text"], "[1]");
    }
}
