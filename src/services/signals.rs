//! D-Bus signals instead of polling.

use std::{num::NonZeroUsize, thread};

use futures_lite::StreamExt;
use zbus::{Connection, MatchRule, Message, MessageStream};

const QUEUE: Option<NonZeroUsize> = NonZeroUsize::new(64);

/// Calls `deliver` from a thread of its own for every signal matching `rule`.
/// Returns once the rule is in place, so nothing sent afterwards is missed.
pub fn listen(
    connection: &Connection,
    rule: MatchRule<'static>,
    deliver: impl Fn(&Message) -> bool + Send + 'static,
) -> zbus::Result<()> {
    let mut messages = zbus::block_on(MessageStream::for_match_rule(rule, connection, QUEUE))?;
    thread::spawn(move || {
        zbus::block_on(async {
            while let Some(message) = messages.next().await {
                if message.is_ok_and(|message| !deliver(&message)) {
                    break;
                }
            }
        });
    });
    Ok(())
}
