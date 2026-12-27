//! D-Bus signals instead of polling.

use std::thread;

use zbus::{
    MatchRule, Message,
    blocking::{Connection, MessageIterator},
};

/// Calls `deliver` from a thread of its own for every signal matching `rule`.
/// Returns once the rule is in place, so nothing sent afterwards is missed.
pub fn listen(
    connection: &Connection,
    rule: MatchRule<'static>,
    deliver: impl Fn(&Message) -> bool + Send + 'static,
) -> zbus::Result<()> {
    let messages = MessageIterator::for_match_rule(rule, connection, Some(64))?;
    thread::spawn(move || {
        for message in messages.flatten() {
            if !deliver(&message) {
                break;
            }
        }
    });
    Ok(())
}
