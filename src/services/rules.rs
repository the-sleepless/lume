use crate::i18n;
use crate::services::settings;

const LIST: &str = "rules";
const LIMIT: usize = 40;

#[derive(Clone, PartialEq, Default, Debug)]
pub struct Rule {
    pub desktop: Option<usize>,
    pub maximized: bool,
    pub floating: bool,
    pub framegen: bool,
}

impl Rule {
    fn encode(&self) -> String {
        let mut parts = Vec::new();
        if let Some(desktop) = self.desktop {
            parts.push(format!("desktop={desktop}"));
        }
        if self.maximized {
            parts.push("maximized".to_string());
        }
        if self.floating {
            parts.push("floating".to_string());
        }
        if self.framegen {
            parts.push("framegen".to_string());
        }
        parts.join(";")
    }

    fn decode(text: &str) -> Self {
        let mut rule = Self::default();
        for part in text.split(';') {
            match part.split_once('=') {
                Some(("desktop", value)) => rule.desktop = value.parse().ok(),
                _ if part == "maximized" => rule.maximized = true,
                _ if part == "floating" => rule.floating = true,
                _ if part == "framegen" => rule.framegen = true,
                _ => {}
            }
        }
        rule
    }

    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if let Some(desktop) = self.desktop {
            parts.push(i18n::fill(
                "Opens on desktop {}",
                &[&(desktop + 1).to_string()],
            ));
        }
        if self.maximized {
            parts.push("Always maximized".to_string());
        }
        if self.floating {
            parts.push("Never tiled".to_string());
        }
        if self.framegen {
            parts.push("Frame generation".to_string());
        }
        parts.join(", ")
    }
}

fn valid(app: &str) -> bool {
    !app.is_empty() && !app.contains([',', '=', ';', '\n'])
}

pub fn apps() -> Vec<String> {
    settings::text(LIST)
        .split(',')
        .filter(|app| !app.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn get(app: &str) -> Rule {
    Rule::decode(&settings::text(&format!("rule-{app}")))
}

pub fn set(app: &str, rule: &Rule) {
    if !valid(app) {
        return;
    }
    let mut list = apps();
    list.retain(|other| other != app);
    let encoded = rule.encode();
    if !encoded.is_empty() && list.len() < LIMIT {
        list.push(app.to_string());
    }
    settings::set_text(LIST, &list.join(","));
    settings::set_text(&format!("rule-{app}"), &encoded);
    if let Err(error) = settings::save() {
        eprintln!("failed to save settings: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_survive_encoding() {
        let rule = Rule {
            desktop: Some(2),
            maximized: true,
            floating: true,
            framegen: true,
        };
        assert_eq!(Rule::decode(&rule.encode()), rule);
        assert_eq!(Rule::decode("junk;desktop=x"), Rule::default());
    }
}
