//! What the assistant is told about each tool, and how answers reach it.

use serde_json::{Value, json};

const GUIDE: &str = include_str!("../GUIDE.md");
const TOPICS: &str = include_str!("../topics.md");
/// Done here, with the other tools.
pub const WAIT: &str = "wait";
pub const BATCH: &str = "batch";
pub const JOBS: &str = "jobs";
/// Those that can go on while the assistant does something else.
pub const BACKGROUND: [&str; 5] = ["run", "admin", WAIT, "screenshot", BATCH];
/// Those that change nothing, so programs may call several at once.
const READS: [&str; 7] = [
    "guide",
    "windows",
    "state",
    "logs",
    "screenshot",
    "elements",
    WAIT,
];
/// Those that can also answer with a picture.
pub const ACTIONS: [&str; 8] = [
    "click", "fill", "choose", "pointer", "keys", "text", "open", "window",
];
/// Those that answer with a picture when `see` is not said.
pub const SEEING: [&str; 7] = ["click", "fill", "choose", "pointer", "keys", "text", "open"];
/// Those loaded from the start, where the program would fetch tools when needed.
const ALWAYS: [&str; 10] = [
    "guide",
    "windows",
    "screenshot",
    "elements",
    "click",
    "keys",
    "text",
    "open",
    WAIT,
    BATCH,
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

fn time(about: &str) -> Value {
    json!({ "type": ["integer", "string"], "description": format!("{about}. Such as 30, 30s, 5m or 2h") })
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

fn focus() -> Value {
    json!({
        "type": "boolean",
        "description": "Bring the window to the front. Else it stays where it is, even covered",
    })
}

fn background() -> Value {
    json!({ "type": "boolean", "description": "Answer at once and go on as a job: see `jobs`" })
}

fn steps() -> Value {
    json!({
        "type": "array",
        "items": {
            "type": "object",
            "properties": {
                "tool": { "type": "string" },
                "arguments": { "type": "object" },
            },
            "required": ["tool"],
        },
    })
}

fn see() -> Value {
    json!({
        "description": "Answer with a picture of what changed. On by default; false for none",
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
            json!({ "topic": text("screen, watch, input, windows, commands or logs") }),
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
            "A picture of a window, even a covered one, or a monitor. After the first, it comes once something really changed.",
            json!({
                "window": number("Id of a window"),
                "monitor": text("Name of a monitor"),
                "area": {
                    "type": "array", "items": { "type": "integer" },
                    "minItems": 4, "maxItems": 4,
                    "description": "x, y, width and height inside it",
                },
                "width": number("Of the picture, 1000 by default"),
                "seconds": time("To wait for a change, 10 by default, no limit. It answers as soon as there is one"),
                "fresh": {
                    "type": "boolean",
                    "description": "Now, changed or not: if you do not have the last one any more",
                },
                "sensitivity": { "type": "string", "enum": ["low", "normal", "high"] },
                "background": background(),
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
                "element": text("Only what is inside this element"),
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
                "focus": focus(),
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
                "focus": focus(),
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
                "focus": focus(),
            }),
            vec!["option"],
        ),
        (
            "pointer",
            "Move, click, double click, drag, scroll, or look around in a game.",
            json!({
                "action": {
                    "type": "string",
                    "enum": ["move", "click", "double", "drag", "scroll", "look"],
                },
                "window": number("Id of the window that the positions are inside of"),
                "at": pair("Where, or nothing for where the pointer is"),
                "to": pair("Where a drag ends"),
                "button": { "type": "string", "enum": ["left", "right", "middle"] },
                "by": { "description": "scroll: steps of the wheel, down is positive. look: [right, down] in mouse counts" },
                "keys": text("For look: keys held meanwhile, such as w"),
                "seconds": { "type": "number", "description": "How long a look takes, 0.3 by default, 10 at most" },
                "across": { "type": "boolean", "description": "Scroll sideways" },
                "see": see(),
                "focus": focus(),
            }),
            vec!["action"],
        ),
        (
            "keys",
            "Press keys, such as ctrl+s. Several, one after the other, with spaces between.",
            json!({
                "keys": text("Such as ctrl+a Delete"),
                "hold": { "type": "number", "description": "Seconds to hold them all down together, 10 at most" },
                "window": number("Id of the window. The one in front if absent"),
                "see": see(),
                "focus": focus(),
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
                "focus": focus(),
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
            "filters",
            "What the pictures of an application ignore, or wait for. Yours last until you disconnect.",
            json!({
                "action": { "type": "string", "enum": ["list", "add", "remove"] },
                "window": number("For add: a window of the application"),
                "mode": {
                    "type": "string", "enum": ["ignore", "watch"],
                    "description": "watch: a picture only when it appears",
                },
                "cut": {
                    "type": "array", "items": { "type": "integer" },
                    "minItems": 4, "maxItems": 4,
                    "description": "x, y, width and height in the window: that picture, wherever it is",
                },
                "area": {
                    "type": "array", "items": { "type": "integer" },
                    "minItems": 4, "maxItems": 4,
                    "description": "x, y, width and height in the window, only to ignore",
                },
                "id": number("For remove"),
            }),
            vec![],
        ),
        (
            "set",
            "Change a setting of Lume. `state` about settings tells the keys and values.",
            json!({ "key": text("Its key"), "value": { "description": "Name or number" } }),
            vec!["key", "value"],
        ),
        (
            "run",
            "Run a command as the user, in their home. They may have to accept it.",
            json!({
                "command": text("For sh. At most 700 bytes if the user is asked"),
                "seconds": number("Until it is ended: 20 by default, 120 at most, 3600 as a job"),
                "background": background(),
            }),
            vec!["command"],
        ),
        (
            "admin",
            "Run a command as root. The user may have to accept it with their password.",
            json!({
                "command": text("For sh"),
                "seconds": number("As in run"),
                "background": background(),
            }),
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
            "Wait for a text or window to appear or leave, or watch a window or element and get what changed in it.",
            json!({
                "text": text("In a window title or an element; when watching, only report once something new has it"),
                "window": number("Look at the elements of this window, not at titles. Alone, watch all of it"),
                "element": text("Watch what is inside it, such as e12: a message list, a status"),
                "name": text("Or the element's name, with window"),
                "role": text("Its kind, if several have the name"),
                "gone": { "type": "boolean", "description": "Until it leaves" },
                "seconds": time("Give up after this. Without it, waits until it happens"),
                "background": background(),
            }),
            vec![],
        ),
        (
            BATCH,
            "Several calls: steps, in order, or lanes, lists of steps that go on at the same time.",
            json!({
                "steps": steps(),
                "lanes": { "type": "array", "items": steps() },
                "background": background(),
            }),
            vec![],
        ),
        (
            JOBS,
            "What goes on in the background: list it, wait for its answer or cancel it.",
            json!({
                "action": { "type": "string", "enum": ["list", "wait", "cancel"] },
                "job": number("Its number. For wait, the first that ends if absent"),
                "seconds": time("To wait, 30 by default, no limit"),
            }),
            vec![],
        ),
    ]
}

pub fn list() -> Vec<Value> {
    all()
        .into_iter()
        .map(|(name, about, parameters, required)| {
            let mut tool = json!({
                "name": name,
                "description": about,
                "annotations": { "readOnlyHint": READS.contains(&name) },
                "inputSchema": {
                    "type": "object",
                    "properties": parameters,
                    "required": required,
                },
            });
            if ALWAYS.contains(&name) {
                tool["_meta"] = json!({ "anthropic/alwaysLoad": true });
            }
            tool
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
