use std::{
    collections::{HashMap, HashSet},
    pin::Pin,
    sync::{Arc, Mutex, mpsc},
    task::{Context, Poll, Waker},
    thread,
};

use smithay::desktop::Window;
use zbus::{
    Connection, ObjectPath, ObjectServer, OwnedObjectPath, OwnedVariant, Variant, connection,
    interface, message::Header, object_server::SignalEmitter,
};

use crate::{
    core::wake::wake,
    services::{cast_stream, global_shortcuts, notify::Poster},
};

pub const PATH: &str = "/org/freedesktop/portal/desktop";
const NAME: &str = "org.freedesktop.impl.portal.desktop.lume";
const FRONTEND: &str = "org.freedesktop.portal.Desktop";

const DONE: u32 = 0;
const CANCELLED: u32 = 1;
const FAILED: u32 = 2;

const MONITOR: u32 = 1;
const WINDOW: u32 = 2;
const HIDDEN_CURSOR: u32 = 1;
const EMBEDDED_CURSOR: u32 = 2;

#[derive(Clone)]
pub struct Source {
    pub window: Option<Window>,
    pub at: (i32, i32),
    pub logical: (i32, i32),
    pub pixels: (u32, u32),
    pub region: Option<[i32; 4]>,
}

#[derive(Default)]
struct Slot {
    done: bool,
    value: Option<Source>,
    waker: Option<Waker>,
}

pub struct Reply {
    slot: Arc<Mutex<Slot>>,
    session: String,
}

impl Reply {
    pub fn session(&self) -> &str {
        &self.session
    }

    pub fn allow(self, monitor: Source) {
        if let Ok(mut slot) = self.slot.lock() {
            slot.value = Some(monitor);
        }
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.slot.lock() {
            slot.done = true;
            if let Some(waker) = slot.waker.take() {
                waker.wake();
            }
        }
    }
}

struct Answer(Arc<Mutex<Slot>>);

impl Future for Answer {
    type Output = Option<Source>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let Ok(mut slot) = self.0.lock() else {
            return Poll::Ready(None);
        };
        if slot.done {
            Poll::Ready(slot.value.take())
        } else {
            slot.waker = Some(context.waker().clone());
            Poll::Pending
        }
    }
}

fn question(session: String) -> (Reply, Answer) {
    let slot = Arc::new(Mutex::new(Slot::default()));
    let reply = Reply {
        slot: slot.clone(),
        session,
    };
    (reply, Answer(slot))
}

pub enum Event {
    Ask {
        app: String,
        types: u32,
        reply: Reply,
    },
    Started {
        session: String,
        source: Source,
        cursor: bool,
        stream: cast_stream::Stream,
    },
    /// The application gave up the question, not the session.
    Withdrawn {
        session: String,
    },
    Ended {
        session: String,
    },
}

type Sessions = Arc<Mutex<HashMap<String, (bool, u32)>>>;

struct Portal {
    events: mpsc::Sender<Event>,
    sessions: Sessions,
    started: Arc<Mutex<HashSet<String>>>,
}

fn send(events: &mpsc::Sender<Event>, event: Event) {
    let _ = events.send(event);
    wake();
}

pub async fn from_frontend(connection: &Connection, header: &Header<'_>) -> bool {
    let Ok(bus) = zbus::fdo::DBusProxy::new(connection).await else {
        return false;
    };
    let Ok(name) = FRONTEND.try_into() else {
        return false;
    };
    match (bus.get_name_owner(name).await, header.sender()) {
        (Ok(owner), Some(sender)) => owner.as_str() == sender.as_str(),
        _ => false,
    }
}

/// A question on the screen, which its application can take back.
struct Request {
    session: String,
    events: mpsc::Sender<Event>,
}

#[interface(name = "org.freedesktop.impl.portal.Request")]
impl Request {
    async fn close(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) {
        if from_frontend(connection, &header).await {
            let session = self.session.clone();
            send(&self.events, Event::Withdrawn { session });
        }
    }
}

type Results = HashMap<String, OwnedVariant>;

struct Session {
    path: String,
    events: mpsc::Sender<Event>,
    sessions: Sessions,
}

#[interface(name = "org.freedesktop.impl.portal.Session")]
impl Session {
    async fn close(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
        #[zbus(object_server)] server: &ObjectServer,
    ) {
        if !from_frontend(connection, &header).await {
            return;
        }
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.remove(&self.path);
        }
        send(
            &self.events,
            Event::Ended {
                session: self.path.clone(),
            },
        );
        if let Ok(path) = ObjectPath::try_from(self.path.as_str()) {
            let _ = server.remove::<Session, _>(path).await;
        }
    }

    #[zbus(signal)]
    async fn closed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }
}

#[interface(name = "org.freedesktop.impl.portal.ScreenCast")]
impl Portal {
    #[allow(clippy::too_many_arguments)]
    async fn create_session(
        &self,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        _app_id: String,
        _options: HashMap<String, OwnedVariant>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> (u32, Results) {
        if !from_frontend(connection, &header).await {
            return (FAILED, Results::new());
        }
        let path = session_handle.to_string();
        let session = Session {
            path: path.clone(),
            events: self.events.clone(),
            sessions: self.sessions.clone(),
        };
        if !matches!(server.at(session_handle, session).await, Ok(None)) {
            return (FAILED, Results::new());
        }
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.insert(path, (false, MONITOR));
        }
        (DONE, Results::new())
    }

    async fn select_sources(
        &self,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        _app_id: String,
        options: HashMap<String, OwnedVariant>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> (u32, Results) {
        if !from_frontend(connection, &header).await {
            return (FAILED, Results::new());
        }
        let number = |key| options.get(key).and_then(|v| u32::try_from(v).ok());
        let types = number("types").unwrap_or(MONITOR) & (MONITOR | WINDOW);
        if types == 0 {
            return (FAILED, Results::new());
        }
        // Browsers say nothing when the mode they want (metadata) is not
        // offered, and then show no pointer: it goes in the picture.
        let cursor = number("cursor_mode").is_none_or(|mode| mode == EMBEDDED_CURSOR);
        match self.sessions.lock() {
            Ok(mut sessions) => match sessions.get_mut(session_handle.as_str()) {
                Some(wanted) => {
                    *wanted = (cursor, types);
                    (DONE, Results::new())
                }
                None => (FAILED, Results::new()),
            },
            Err(_) => (FAILED, Results::new()),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn start(
        &self,
        handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: String,
        _parent_window: String,
        _options: HashMap<String, OwnedVariant>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> (u32, Results) {
        if !from_frontend(connection, &header).await {
            return (FAILED, Results::new());
        }
        let session = session_handle.to_string();
        let (reply, answer) = question(session.clone());
        // Events are sent with the sessions locked, so that none about a
        // session follows its end.
        let cursor = {
            let Ok(sessions) = self.sessions.lock() else {
                return (FAILED, Results::new());
            };
            let Some(&(cursor, types)) = sessions.get(&session) else {
                return (FAILED, Results::new());
            };
            if !self
                .started
                .lock()
                .is_ok_and(|mut started| started.insert(session.clone()))
            {
                return (FAILED, Results::new());
            }
            send(
                &self.events,
                Event::Ask {
                    app: app_id,
                    types,
                    reply,
                },
            );
            cursor
        };
        let request = Request {
            session: session.clone(),
            events: self.events.clone(),
        };
        if let Err(error) = server.at(&handle, request).await {
            eprintln!("screen sharing: the question cannot be taken back: {error}");
        }
        let answer = answer.await;
        let _ = server.remove::<Request, _>(&handle).await;
        let Some(source) = answer else {
            return (CANCELLED, Results::new());
        };
        let Some((stream, node)) = cast_stream::start(source.pixels) else {
            return (FAILED, Results::new());
        };
        let kind = if source.window.is_some() {
            WINDOW
        } else {
            MONITOR
        };
        let mut properties: HashMap<&str, Variant> = HashMap::from([
            ("size", Variant::from(source.logical)),
            ("source_type", Variant::from(kind)),
        ]);
        if source.window.is_none() {
            properties.insert("position", Variant::from(source.at));
        }
        let Ok(streams) = OwnedVariant::try_from(Variant::from(vec![(node, properties)])) else {
            return (FAILED, Results::new());
        };
        let Ok(sessions) = self.sessions.lock() else {
            return (FAILED, Results::new());
        };
        // The application may have left while the user was choosing.
        if !sessions.contains_key(&session) {
            return (CANCELLED, Results::new());
        }
        send(
            &self.events,
            Event::Started {
                session,
                source,
                cursor,
                stream,
            },
        );
        (DONE, Results::from([("streams".to_string(), streams)]))
    }

    #[zbus(property)]
    fn available_source_types(&self) -> u32 {
        MONITOR | WINDOW
    }

    #[zbus(property)]
    fn available_cursor_modes(&self) -> u32 {
        HIDDEN_CURSOR | EMBEDDED_CURSOR
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        4
    }
}

pub struct Screencast {
    events: mpsc::Receiver<Event>,
    connection: Arc<Mutex<Option<Connection>>>,
}

impl Screencast {
    pub fn start(notices: Poster) -> Self {
        let (sender, events) = mpsc::channel();
        let connection = Arc::new(Mutex::new(None));
        let keep = connection.clone();
        thread::spawn(move || {
            let portal = Portal {
                events: sender,
                sessions: Sessions::default(),
                started: Arc::default(),
            };
            let built = zbus::block_on(
                connection::Builder::session()
                    .serve_at(PATH, portal)
                    .serve_at(PATH, global_shortcuts::Portal::new(notices))
                    .name(NAME)
                    .build(),
            );
            match built {
                Ok(built) => {
                    if let Ok(mut slot) = keep.lock() {
                        *slot = Some(built);
                    }
                }
                Err(error) => eprintln!("screen sharing is unavailable: {error}"),
            }
        });
        Self { events, connection }
    }

    /// The portal's connection, shared with the other interfaces served on it.
    pub fn connection(&self) -> Arc<Mutex<Option<Connection>>> {
        self.connection.clone()
    }

    pub fn next(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    pub fn close(&self, session: String) {
        let Some(connection) = self.connection.lock().ok().and_then(|c| c.clone()) else {
            return;
        };
        thread::spawn(move || {
            let Ok(path) = ObjectPath::try_from(session.as_str()) else {
                return;
            };
            zbus::block_on(async {
                let server = connection.object_server();
                if let Ok(object) = server.interface::<_, Session>(path.clone()).await {
                    if let Err(error) = Session::closed(object.signal_emitter()).await {
                        eprintln!("screen sharing: {error}");
                    }
                    let _ = server.remove::<Session, _>(path).await;
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_reply_refuses() {
        let (reply, answer) = question(String::new());
        drop(reply);
        assert!(zbus::block_on(answer).is_none());
        let (reply, answer) = question(String::new());
        reply.allow(Source {
            window: None,
            at: (0, 0),
            logical: (10, 10),
            pixels: (10, 10),
            region: None,
        });
        assert_eq!(zbus::block_on(answer).map(|m| m.pixels), Some((10, 10)));
    }
}
