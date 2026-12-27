//! What X11 windows ask for before they open. Smithay follows the requests
//! sent to the window manager, not the `_NET_WM_STATE` a program writes on a
//! window that is still closed, which is where the standard says to put it.

use std::{sync::mpsc, thread, time::Duration};

use smithay::reexports::x11rb::{
    self,
    connection::Connection,
    protocol::xproto::{Atom, AtomEnum, ConnectionExt, GetPropertyReply},
    rust_connection::RustConnection,
};

/// The answer takes well under a millisecond. The compositor must not depend
/// on XWayland answering at all, so it gives up soon.
const PATIENCE: Duration = Duration::from_millis(50);
const LONGEST: u32 = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wanted {
    pub fullscreen: bool,
    pub maximized: bool,
    /// Drawn over everything, not one of the user's windows.
    pub overlay: bool,
}

type Question = (u32, mpsc::SyncSender<Wanted>);

/// Reads window properties on a connection and thread of its own.
pub struct Reader(mpsc::Sender<Question>);

struct Atoms {
    state: Atom,
    fullscreen: Atom,
    horizontal: Atom,
    vertical: Atom,
    /// Set on overlays for gamescope, and the only mark some of them carry.
    overlay: Atom,
}

impl Atoms {
    fn new(connection: &RustConnection) -> Result<Self, Box<dyn std::error::Error>> {
        let atom = |name: &str| -> Result<Atom, Box<dyn std::error::Error>> {
            let cookie = connection.intern_atom(false, name.as_bytes())?;
            Ok(cookie.reply()?.atom)
        };
        Ok(Self {
            state: atom("_NET_WM_STATE")?,
            fullscreen: atom("_NET_WM_STATE_FULLSCREEN")?,
            horizontal: atom("_NET_WM_STATE_MAXIMIZED_HORZ")?,
            vertical: atom("_NET_WM_STATE_MAXIMIZED_VERT")?,
            overlay: atom("GAMESCOPE_EXTERNAL_OVERLAY")?,
        })
    }

    fn wanted(&self, listed: &[Atom], overlay: &[u32]) -> Wanted {
        Wanted {
            fullscreen: listed.contains(&self.fullscreen),
            maximized: listed.contains(&self.horizontal) && listed.contains(&self.vertical),
            overlay: overlay.first().is_some_and(|&value| value != 0),
        }
    }
}

fn run(
    display: u32,
    questions: &mpsc::Receiver<Question>,
) -> Result<(), Box<dyn std::error::Error>> {
    let (connection, _) = x11rb::connect(Some(&format!(":{display}")))?;
    let atoms = Atoms::new(&connection)?;
    while let Ok((window, answer)) = questions.recv() {
        let state =
            connection.get_property(false, window, atoms.state, AtomEnum::ATOM, 0, LONGEST)?;
        let overlay =
            connection.get_property(false, window, atoms.overlay, AtomEnum::CARDINAL, 0, 1)?;
        connection.flush()?;
        // The window may be gone already.
        let values = |reply: GetPropertyReply| Some(reply.value32()?.collect::<Vec<u32>>());
        let listed = state.reply().ok().and_then(values).unwrap_or_default();
        let overlay = overlay.reply().ok().and_then(values).unwrap_or_default();
        let _ = answer.try_send(atoms.wanted(&listed, &overlay));
    }
    Ok(())
}

impl Reader {
    pub fn start(display: u32) -> std::io::Result<Self> {
        let (sender, questions) = mpsc::channel();
        thread::Builder::new()
            .name("x11-state".into())
            .spawn(move || {
                if let Err(error) = run(display, &questions) {
                    eprintln!("the state X11 windows open in is not read: {error}");
                }
            })?;
        Ok(Self(sender))
    }

    pub fn wanted(&self, window: u32) -> Wanted {
        let (answer, answered) = mpsc::sync_channel(1);
        if self.0.send((window, answer)).is_err() {
            return Wanted::default();
        }
        answered.recv_timeout(PATIENCE).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maximized_means_in_both_directions() {
        let atoms = Atoms {
            state: 1,
            fullscreen: 2,
            horizontal: 3,
            vertical: 4,
            overlay: 5,
        };
        let wanted = |fullscreen, maximized| Wanted {
            fullscreen,
            maximized,
            overlay: false,
        };
        assert_eq!(atoms.wanted(&[], &[0]), wanted(false, false));
        assert_eq!(atoms.wanted(&[3], &[]), wanted(false, false));
        assert_eq!(atoms.wanted(&[4, 9, 3], &[]), wanted(false, true));
        assert_eq!(atoms.wanted(&[2], &[]), wanted(true, false));
        assert!(atoms.wanted(&[2], &[1]).overlay);
    }
}
