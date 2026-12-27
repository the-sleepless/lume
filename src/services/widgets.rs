use crate::services::settings;

pub const KINDS: [(&str, &str); 4] = [
    ("clock", "Clock"),
    ("system", "System monitor"),
    ("note", "Note"),
    ("spotify", "Spotify"),
];

pub const LIMIT: usize = 12;
pub const NOTE_LIMIT: usize = 600;

const LIST: &str = "widgets";
const NEWLINE: char = '\u{1f}';

#[derive(Clone, PartialEq, Debug)]
pub struct Spec {
    pub id: u32,
    pub kind: String,
    pub x: i32,
    pub y: i32,
    pub text: String,
}

impl Spec {
    /// Whether a clock shows the time and the date. Its `text` names the only one.
    pub fn clock_parts(&self) -> (bool, bool) {
        (self.text != "date", self.text != "time")
    }

    fn encode(&self) -> String {
        format!(
            "kind={};x={};y={};text={}",
            self.kind,
            self.x,
            self.y,
            self.text.replace('\n', &NEWLINE.to_string())
        )
    }

    fn decode(id: u32, value: &str) -> Option<Self> {
        let (head, text) = value.split_once(";text=")?;
        let mut spec = Self {
            id,
            kind: String::new(),
            x: 0,
            y: 0,
            text: text
                .replace(NEWLINE, "\n")
                .chars()
                .take(NOTE_LIMIT)
                .collect(),
        };
        for (key, value) in head.split(';').filter_map(|part| part.split_once('=')) {
            match key {
                "kind" => spec.kind = value.to_string(),
                "x" => spec.x = value.parse().unwrap_or(0),
                "y" => spec.y = value.parse().unwrap_or(0),
                _ => {}
            }
        }
        KINDS.iter().any(|kind| kind.0 == spec.kind).then_some(spec)
    }
}

pub fn load() -> Vec<Spec> {
    settings::text(LIST)
        .split(',')
        .filter_map(|id| id.parse::<u32>().ok())
        .take(LIMIT)
        .filter_map(|id| Spec::decode(id, &settings::text(&format!("widget-{id}"))))
        .collect()
}

pub fn save(widgets: &[Spec]) {
    for id in settings::text(LIST)
        .split(',')
        .filter_map(|id| id.parse::<u32>().ok())
    {
        settings::set_text(&format!("widget-{id}"), "");
    }
    let ids: Vec<String> = widgets.iter().map(|widget| widget.id.to_string()).collect();
    settings::set_text(LIST, &ids.join(","));
    for widget in widgets {
        settings::set_text(&format!("widget-{}", widget.id), &widget.encode());
    }
    if let Err(error) = settings::save() {
        eprintln!("failed to save settings: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_keep_lines_and_separators() {
        let spec = Spec {
            id: 1,
            kind: "note".to_string(),
            x: 10,
            y: -4,
            text: "a;b=c\nsecond".to_string(),
        };
        assert_eq!(Spec::decode(1, &spec.encode()), Some(spec));
    }

    #[test]
    fn unknown_widgets_are_dropped() {
        assert_eq!(Spec::decode(1, "kind=web;x=0;y=0;text="), None);
    }
}
