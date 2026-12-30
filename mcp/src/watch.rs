//! Tells what changed in the elements of a window, or of one of them, so that
//! an assistant waits for it without asking again and again.

use std::collections::HashMap;

/// Lines told of what appeared, the last ones, and of what left.
const APPEARED: usize = 60;
const GONE: usize = 10;

/// A line without the reference of its element, which an application may give
/// anew to what did not change.
fn content(line: &str) -> &str {
    line.split_once(' ').map_or(line, |(_, rest)| rest)
}

fn elements(lines: &str) -> impl Iterator<Item = &str> {
    lines
        .lines()
        .filter(|line| line.starts_with('e') && line.contains('"'))
}

/// Those of `from` that `without` does not have, as many times as it lacks them.
fn missing<'a>(from: &'a str, without: &str) -> Vec<&'a str> {
    let mut there: HashMap<&str, usize> = HashMap::new();
    for line in elements(without) {
        *there.entry(content(line)).or_default() += 1;
    }
    elements(from)
        .filter(|line| match there.get_mut(content(line)) {
            Some(left) if *left > 0 => {
                *left -= 1;
                false
            }
            _ => true,
        })
        .collect()
}

/// What appeared and what left between two readings, if anything did. With
/// `text`, only once something with it appears.
pub fn changes(before: &str, now: &str, text: &str) -> Option<String> {
    let appeared = missing(now, before);
    // A reading that stopped half way did not see what it seems to have lost.
    let gone = if now.contains("[There is more") {
        Vec::new()
    } else {
        missing(before, now)
    };
    if appeared.is_empty() && gone.is_empty() {
        return None;
    }
    let has = |line: &&str| content(line).to_lowercase().contains(text);
    if !text.is_empty() && !appeared.iter().any(has) {
        return None;
    }
    let mut told = Vec::new();
    if appeared.len() > APPEARED {
        told.push(format!(
            "[{} more appeared before]",
            appeared.len() - APPEARED
        ));
    }
    let last = appeared.len().saturating_sub(APPEARED);
    told.extend(appeared[last..].iter().map(|line| format!("+ {line}")));
    told.extend(
        gone.iter()
            .take(GONE)
            .map(|line| format!("- {}", content(line))),
    );
    if gone.len() > GONE {
        told.push(format!("[{} more left]", gone.len() - GONE));
    }
    Some(told.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_new_or_left_is_told() {
        let before = "e1 static \"hi\"\ne2 static \"hi\"\ne3 static \"old\"";
        let now = "e7 static \"hi\"\ne8 static \"hi\"\ne9 static \"new one\"";
        let told = changes(before, now, "").unwrap();
        assert_eq!(told, "+ e9 static \"new one\"\n- static \"old\"");
        assert_eq!(changes(before, before, ""), None);
        assert_eq!(changes(before, now, "absent"), None);
        assert!(changes(before, now, "new").is_some());
        // A third one like the two there were is new.
        let more = format!("{before}\ne4 static \"hi\"");
        assert_eq!(changes(before, &more, "").unwrap(), "+ e4 static \"hi\"");
        let half = "e1 static \"hi\"\n[There is more: filter by text or role.]";
        assert_eq!(changes(before, half, ""), None);
        assert_eq!(changes("nothing matches", "nothing matches", ""), None);
    }
}
