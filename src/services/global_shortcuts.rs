//! The GlobalShortcuts portal: actions that applications want to run while
//! another one is focused, such as push-to-talk. Applications only name their
//! actions; the user chooses the keys, so none can watch what is typed.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
};

use zbus::{
    Connection, ObjectPath, ObjectServer, OwnedObjectPath, OwnedVariant, Variant, interface,
    message::Header, object_server::SignalEmitter,
};

use crate::{
    core::wake::wake,
    i18n,
    services::{
        apps,
        notify::Poster,
        screencast::{PATH, from_frontend},
        settings, shortcuts,
    },
};

const INTERFACE: &str = "org.freedesktop.impl.portal.GlobalShortcuts";
const DONE: u32 = 0;
const FAILED: u32 = 2;
/// Bounds what one application can list in the settings.
const ACTIONS: usize = 32;
const TEXT: usize = 80;

#[derive(Clone, PartialEq, Debug)]
pub struct Action {
    pub session: String,
    pub app: String,
    pub id: String,
    pub description: String,
    /// The keys the application would like, only shown for the user to accept.
    pub suggested: Option<(u32, u32)>,
}

impl Action {
    /// The settings key holding the keys chosen for this action.
    pub fn key(&self) -> String {
        let part = |text: &str| text.replace(['=', '\n'], "_");
        format!(
            "{}{}/{}",
            shortcuts::GLOBAL_PREFIX,
            part(&self.app),
            part(&self.id)
        )
    }

    pub fn binding(&self) -> Option<(u32, u32)> {
        shortcuts::decode(&settings::text(&self.key()))
    }
}

static ACTIVE: Mutex<Vec<Action>> = Mutex::new(Vec::new());
/// Changes of the list, so the settings know when to redraw.
static REVISION: AtomicU64 = AtomicU64::new(0);
static CONFIGURE: AtomicBool = AtomicBool::new(false);

fn active() -> MutexGuard<'static, Vec<Action>> {
    ACTIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What running applications registered.
pub fn actions() -> Vec<Action> {
    active().clone()
}

fn changed(change: impl FnOnce(&mut Vec<Action>)) {
    change(&mut active());
    REVISION.fetch_add(1, Ordering::Relaxed);
    wake();
}

type Listed = Vec<(String, HashMap<&'static str, Variant<'static>>)>;

/// The actions of a session that have keys, as the portal reports them.
fn assigned(session: &str) -> Listed {
    actions()
        .into_iter()
        .filter(|action| action.session == session)
        .filter_map(|action| {
            let (mods, sym) = action.binding()?;
            let properties = HashMap::from([
                ("description", Variant::from(action.description)),
                (
                    "trigger_description",
                    Variant::from(shortcuts::names(mods, sym).join("+")),
                ),
            ]);
            Some((action.id, properties))
        })
        .collect()
}

enum Signal {
    Key {
        session: String,
        id: String,
        pressed: bool,
        time: u32,
    },
    Changed(String),
}

fn emit(connection: &Connection, signal: Signal) -> zbus::Result<()> {
    let none = HashMap::<&str, Variant>::new();
    match signal {
        Signal::Key {
            session,
            id,
            pressed,
            time,
        } => {
            let name = if pressed { "Activated" } else { "Deactivated" };
            let body = (
                ObjectPath::try_from(session.as_str())?,
                id,
                u64::from(time),
                none,
            );
            zbus::block_on(connection.emit_signal(None::<&str>, PATH, INTERFACE, name, &body))
        }
        Signal::Changed(session) => {
            let body = (ObjectPath::try_from(session.as_str())?, assigned(&session));
            zbus::block_on(connection.emit_signal(
                None::<&str>,
                PATH,
                INTERFACE,
                "ShortcutsChanged",
                &body,
            ))
        }
    }
}

/// The keys of each action that has them, by session.
type Keys = HashMap<String, Vec<(String, (u32, u32))>>;

/// The compositor's side.
pub struct GlobalShortcuts {
    signals: mpsc::Sender<Signal>,
    /// Keys down that activated actions, by key code.
    held: Vec<(u32, String, String)>,
    /// The keys last reported to the applications.
    reported: Keys,
    seen: u64,
}

impl GlobalShortcuts {
    /// `connection` is filled once the portal is on the bus.
    pub fn new(connection: Arc<Mutex<Option<Connection>>>) -> Self {
        let (signals, receive) = mpsc::channel();
        // One thread, so that a release is never sent before its press.
        thread::spawn(move || {
            for signal in receive {
                let Some(connection) = connection.lock().ok().and_then(|c| c.clone()) else {
                    continue;
                };
                if let Err(error) = emit(&connection, signal) {
                    eprintln!("global shortcuts: {error}");
                }
            }
        });
        Self {
            signals,
            held: Vec::new(),
            reported: HashMap::new(),
            seen: 0,
        }
    }

    pub fn bound(&self, mods: u32, sym: u32) -> bool {
        active()
            .iter()
            .any(|action| action.binding() == Some((mods, sym)))
    }

    fn send(&self, session: String, id: String, pressed: bool, time: u32) {
        let _ = self.signals.send(Signal::Key {
            session,
            id,
            pressed,
            time,
        });
    }

    pub fn press(&mut self, code: u32, (mods, sym): (u32, u32), time: u32) {
        for action in actions() {
            if action.binding() == Some((mods, sym)) {
                self.send(action.session.clone(), action.id.clone(), true, time);
                self.held.push((code, action.session, action.id));
            }
        }
    }

    pub fn release(&mut self, code: u32, time: u32) {
        let (released, held): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held)
            .into_iter()
            .partition(|(key, ..)| *key == code);
        self.held = held;
        for (_, session, id) in released {
            self.send(session, id, false, time);
        }
    }

    /// For when the releases will not arrive, as on leaving for a console: a
    /// push-to-talk must not stay open.
    pub fn release_all(&mut self) {
        for (_, session, id) in std::mem::take(&mut self.held) {
            self.send(session, id, false, 0);
        }
    }

    /// Tells applications about keys the user chose. Returns whether the list
    /// of actions changed since the last call.
    pub fn sync(&mut self) -> bool {
        let mut now = Keys::new();
        for action in actions() {
            let keys = now.entry(action.session.clone()).or_default();
            if let Some(binding) = action.binding() {
                keys.push((action.id, binding));
            }
        }
        for (session, keys) in &now {
            let before = self.reported.get(session);
            if before.is_some_and(|before| before != keys) {
                let _ = self.signals.send(Signal::Changed(session.clone()));
            }
        }
        self.reported = now;
        let revision = REVISION.load(Ordering::Relaxed);
        std::mem::replace(&mut self.seen, revision) != revision
    }

    /// Whether an application asked for the settings of its shortcuts.
    pub fn take_configure(&self) -> bool {
        CONFIGURE.swap(false, Ordering::Relaxed)
    }
}

struct Session {
    path: String,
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
        changed(|actions| actions.retain(|action| action.session != self.path));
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

type Results = HashMap<String, OwnedVariant>;

fn results(session: &str) -> (u32, Results) {
    match OwnedVariant::try_from(Variant::from(assigned(session))) {
        Ok(list) => (DONE, Results::from([("shortcuts".to_string(), list)])),
        Err(_) => (FAILED, Results::new()),
    }
}

/// Text from an application, fit to be shown in one line.
fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(TEXT)
        .collect()
}

/// Applications the user was already told about: once for ever, since they ask
/// again every time they open.
const TOLD: &str = "global-shortcuts-told";

fn with_told(list: &str, app: &str) -> Option<String> {
    // The commas separate the names.
    let app = app.replace([',', '='], "_");
    if list.split(',').any(|other| other == app) {
        return None;
    }
    Some(if list.is_empty() {
        app
    } else {
        format!("{list},{app}")
    })
}

fn first_time(app: &str) -> bool {
    let Some(list) = with_told(&settings::text(TOLD), app) else {
        return false;
    };
    settings::set_text(TOLD, &list);
    if let Err(error) = settings::save() {
        eprintln!("global shortcuts: could not save: {error}");
    }
    true
}

pub struct Portal {
    notices: Poster,
    sessions: Mutex<HashMap<String, String>>,
}

impl Portal {
    pub fn new(notices: Poster) -> Self {
        Self {
            notices,
            sessions: Mutex::default(),
        }
    }
}

#[interface(name = "org.freedesktop.impl.portal.GlobalShortcuts")]
impl Portal {
    #[allow(clippy::too_many_arguments)]
    async fn create_session(
        &self,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: String,
        _options: HashMap<String, OwnedVariant>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> (u32, Results) {
        if !from_frontend(connection, &header).await {
            return (FAILED, Results::new());
        }
        let path = session_handle.to_string();
        let session = Session { path: path.clone() };
        if !matches!(server.at(session_handle, session).await, Ok(None)) {
            return (FAILED, Results::new());
        }
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.insert(path, clean(&app_id));
        }
        (DONE, Results::new())
    }

    #[allow(clippy::too_many_arguments)]
    async fn bind_shortcuts(
        &self,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        shortcuts: Vec<(String, HashMap<String, OwnedVariant>)>,
        _parent_window: String,
        _options: HashMap<String, OwnedVariant>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> (u32, Results) {
        if !from_frontend(connection, &header).await {
            return (FAILED, Results::new());
        }
        let session = session_handle.to_string();
        let Some(app) = self
            .sessions
            .lock()
            .ok()
            .and_then(|sessions| sessions.get(&session).cloned())
        else {
            return (FAILED, Results::new());
        };
        let bound: Vec<Action> = shortcuts
            .into_iter()
            .take(ACTIONS)
            .map(|(id, properties)| {
                let description = properties
                    .get("description")
                    .and_then(|value| value.downcast_ref::<&str>().ok())
                    .map_or_else(|| clean(&id), clean);
                let suggested = properties
                    .get("preferred_trigger")
                    .and_then(|value| value.downcast_ref::<&str>().ok())
                    .and_then(shortcuts::from_portal);
                Action {
                    suggested,
                    session: session.clone(),
                    app: app.clone(),
                    id,
                    description,
                }
            })
            .collect();
        let unassigned = !bound.is_empty() && bound.iter().all(|a| a.binding().is_none());
        changed(|actions| {
            actions.retain(|action| action.session != session);
            actions.extend(bound);
        });
        if unassigned && first_time(&app) {
            self.notices.post(
                "warning",
                &i18n::fill("\"{}\" wants global shortcuts", &[&apps::name(&app)]),
                i18n::tr("Choose their keys in Settings > Shortcuts."),
            );
        }
        results(&session)
    }

    async fn list_shortcuts(
        &self,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> (u32, Results) {
        if !from_frontend(connection, &header).await {
            return (FAILED, Results::new());
        }
        results(session_handle.as_str())
    }

    #[zbus(name = "ConfigureShortcuts")]
    async fn configure_shortcuts(
        &self,
        _session_handle: OwnedObjectPath,
        _parent_window: String,
        _options: HashMap<String, OwnedVariant>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) {
        if from_frontend(connection, &header).await {
            CONFIGURE.store(true, Ordering::Relaxed);
            wake();
        }
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_application_is_announced_once() {
        let list = with_told("", "com.anthropic.Claude").unwrap();
        let list = with_told(&list, "a,b").unwrap();
        assert_eq!(list, "com.anthropic.Claude,a_b");
        assert!(with_told(&list, "com.anthropic.Claude").is_none());
        assert!(with_told(&list, "a,b").is_none());
    }

    #[test]
    fn a_settings_key_cannot_be_broken_by_the_application() {
        let action = Action {
            session: "s".into(),
            app: "a=b".into(),
            id: "talk\nx".into(),
            description: String::new(),
            suggested: None,
        };
        assert_eq!(action.key(), "global-shortcut-a_b/talk_x");
    }
}
