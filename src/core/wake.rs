//! The compositor draws when something asks for it. Threads and event sources
//! that change what is on screen call `wake`.

use std::{
    io,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use smithay::reexports::calloop::ping::{Ping, PingSource, make_ping};

static PING: OnceLock<Ping> = OnceLock::new();
static CHANGED: AtomicBool = AtomicBool::new(false);

/// The source the backend waits on to draw again.
pub fn source() -> io::Result<PingSource> {
    let (ping, source) = make_ping()?;
    let _ = PING.set(ping);
    Ok(source)
}

/// Something on screen changes: draw now and keep drawing for a moment.
pub fn wake() {
    CHANGED.store(true, Ordering::Release);
    poke();
}

/// Something may have changed: draw once. More frames follow only if that one
/// differs from the last.
pub fn poke() {
    if let Some(ping) = PING.get() {
        ping.ping();
    }
}

/// Whether `wake` was called since the last time this was asked.
pub fn changed() -> bool {
    CHANGED.swap(false, Ordering::Acquire)
}
