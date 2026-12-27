use std::{
    collections::HashMap,
    env, fs,
    sync::{
        LazyLock,
        atomic::{AtomicUsize, Ordering},
    },
};

use crate::services::settings;

type Table = HashMap<String, String>;

/// Language code and table; a table is only parsed when its language is used.
static LANGUAGES: [(&str, LazyLock<Table>); 4] = [
    ("pt", LazyLock::new(|| parse(include_str!("../po/pt.po")))),
    ("es", LazyLock::new(|| parse(include_str!("../po/es.po")))),
    ("fr", LazyLock::new(|| parse(include_str!("../po/fr.po")))),
    ("de", LazyLock::new(|| parse(include_str!("../po/de.po")))),
];

/// Index into `LANGUAGES` plus one; zero is English, the source text.
static CURRENT: AtomicUsize = AtomicUsize::new(0);

fn index(locale: &str) -> usize {
    let code = locale
        .split(['_', '.', '@', '-'])
        .next()
        .unwrap_or_default();
    LANGUAGES
        .iter()
        .position(|(language, _)| *language == code)
        .map_or(0, |at| at + 1)
}

/// Follows the language chosen in the settings, else the system's. A session
/// may start with no locale in its environment, so the system file is read last.
pub fn refresh() {
    let chosen = settings::text(settings::LANGUAGE);
    let locale = Some(chosen)
        .filter(|value| !value.is_empty())
        .or_else(|| {
            ["LC_ALL", "LC_MESSAGES", "LANG"]
                .iter()
                .find_map(|name| env::var(name).ok().filter(|value| !value.is_empty()))
        })
        .or_else(|| {
            let text = fs::read_to_string("/etc/locale.conf").ok()?;
            text.lines().find_map(|line| {
                line.strip_prefix("LANG=")
                    .map(|value| value.trim_matches('"').to_string())
            })
        })
        .unwrap_or_default();
    CURRENT.store(index(&locale), Ordering::Relaxed);
}

/// The current language code, "en" for the source text.
pub fn code() -> &'static str {
    let current = CURRENT.load(Ordering::Relaxed);
    current.checked_sub(1).map_or("en", |at| LANGUAGES[at].0)
}

/// The interface text in the current language. Text without a translation,
/// including text already translated, comes back as it is.
pub fn tr(text: &str) -> &str {
    let current = CURRENT.load(Ordering::Relaxed);
    let Some(at) = current.checked_sub(1) else {
        return text;
    };
    LANGUAGES[at].1.get(text).map_or(text, String::as_str)
}

/// A number with the decimal mark of the current language.
pub fn decimal(number: &str) -> String {
    match code() {
        "en" => number.to_string(),
        _ => number.replace('.', ","),
    }
}

/// Translates a template, then puts the values in its `{}` in order.
pub fn fill(template: &str, values: &[&str]) -> String {
    let mut parts = tr(template).split("{}");
    let mut text = parts.next().unwrap_or_default().to_string();
    let mut values = values.iter();
    for part in parts {
        text.push_str(values.next().unwrap_or(&""));
        text.push_str(part);
    }
    text
}

/// The subset of the gettext format the files use: `msgid` and `msgstr`, each a
/// quoted string that may continue on the following lines.
fn parse(file: &str) -> Table {
    fn quoted(line: &str) -> String {
        let inner = line
            .trim()
            .strip_prefix('"')
            .and_then(|rest| rest.strip_suffix('"'));
        let mut text = String::new();
        let mut chars = inner.unwrap_or_default().chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                text.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => text.push('\n'),
                Some(other) => text.push(other),
                None => {}
            }
        }
        text
    }
    let mut table = Table::new();
    let (mut id, mut translation, mut translating) = (String::new(), String::new(), false);
    for line in file.lines().chain(["msgid \"\""]) {
        if let Some(rest) = line.strip_prefix("msgid ") {
            if !id.is_empty() && !translation.is_empty() {
                table.insert(std::mem::take(&mut id), std::mem::take(&mut translation));
            }
            (id, translation, translating) = (quoted(rest), String::new(), false);
        } else if let Some(rest) = line.strip_prefix("msgstr ") {
            (translation, translating) = (quoted(rest), true);
        } else if line.starts_with('"') {
            if translating {
                &mut translation
            } else {
                &mut id
            }
            .push_str(&quoted(line));
        }
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_escapes_and_continued_strings() {
        let table = parse(
            "msgid \"\"\nmsgstr \"Language: xx\"\n\n# note\nmsgid \"say \\\"{}\\\"\"\nmsgstr \"diga \"\n\"\\\"{}\\\"\"\n\nmsgid \"empty\"\nmsgstr \"\"\n",
        );
        assert_eq!(table.len(), 1);
        assert_eq!(table["say \"{}\""], "diga \"{}\"");
    }

    /// What a translation sent by someone else has to respect.
    #[test]
    fn every_language_covers_the_same_text_and_keeps_the_places() {
        let reference = &*LANGUAGES[0].1;
        for (code, table) in &LANGUAGES {
            for (english, translation) in table.iter() {
                assert!(
                    reference.contains_key(english),
                    "{code}: unknown text {english:?}"
                );
                assert_eq!(
                    english.matches("{}").count(),
                    translation.matches("{}").count(),
                    "{code}: {english:?}"
                );
            }
            assert_eq!(table.len(), reference.len(), "{code}: missing translations");
        }
    }

    #[test]
    fn picks_the_language_of_the_locale() {
        assert_eq!(index("pt_BR.UTF-8"), 1);
        assert_eq!(index("de"), 4);
        assert_eq!(index("en_US.UTF-8"), 0);
        assert_eq!(index(""), 0);
    }
}
