//! The buttons, fields and texts of windows, as applications tell them to
//! screen readers (AT-SPI). Slow applications make this slow, so it runs in
//! threads, with a limit of time.

use crate::services::sync::lock;
use std::{
    collections::{HashMap, HashSet},
    future::{Future, poll_fn},
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard},
    task::Poll,
    time::{Duration, Instant},
};

use futures_lite::future::zip;
use serde_json::Value;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Proxy, connection};

const REGISTRY: &str = "org.a11y.atspi.Registry";
const ROOT: &str = "/org/a11y/atspi/accessible/root";
const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const COMPONENT: &str = "org.a11y.atspi.Component";
const SELECTION: &str = "org.a11y.atspi.Selection";
const ACTION: &str = "org.a11y.atspi.Action";
const TIME: Duration = Duration::from_secs(4);
/// One application that hangs does not take all the time.
const CALL: Duration = Duration::from_millis(800);
/// Elements looked at, and told, in one request.
const MOST: usize = 3000;
const TOLD: usize = 150;
const DEEPEST: usize = 40;
/// Options looked at in a list.
const CHOICES: usize = 600;
/// Elements asked about at the same time.
const TOGETHER: usize = 32;
/// The role of password fields. Its name is not enough: Qt calls them `text`.
const PASSWORD: u32 = 40;
/// Before writing, only so long is spent on looking for one.
const GLANCE: Duration = Duration::from_millis(1200);
const LEFT: &str = "the element is not there any more: read the elements again";
/// Coordinates inside the window.
const WINDOW: u32 = 1;

// Positions in the set of states of AT-SPI.
const CHECKED: u32 = 4;
const EDITABLE: u32 = 7;
const ENABLED: u32 = 8;
const FOCUSED: u32 = 12;
const SELECTED: u32 = 23;
const SENSITIVE: u32 = 24;
const SHOWING: u32 = 25;

const SECRET: &str = "password";

type Reference = (String, OwnedObjectPath);
/// x, y, width and height inside the window.
pub type Area = (i32, i32, i32, i32);
/// With the size of the window as the application counts it.
pub type Place = (Area, Option<(i32, i32)>);

/// An element that was told to an assistant.
#[derive(Clone)]
pub struct Element {
    pub window: u32,
    reference: Reference,
    top: Reference,
    role: String,
    name: String,
}

#[derive(Default)]
struct Shared {
    known: HashMap<u32, Element>,
    last: u32,
    /// To the session and to the applications.
    buses: Option<(Connection, Connection)>,
    /// Programs that told nothing after all the waiting for them.
    mute: HashSet<i32>,
}

#[derive(Clone, Default)]
pub struct Elements(Arc<Mutex<Shared>>);

/// What to look for.
pub struct Search {
    pub window: u32,
    pub pid: i32,
    pub title: String,
    pub filter: String,
    pub role: String,
    /// Read only what is inside this element.
    pub inside: Option<Element>,
    /// Every one of them, to tell what changes.
    pub all: bool,
}

impl Elements {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        lock(&self.0)
    }

    /// Says in advance that someone listens: an Electron application opened
    /// before that tells nothing until it is opened again.
    pub fn listen(&self) {
        let elements = self.clone();
        std::thread::spawn(move || {
            if let Err(error) = zbus::block_on(elements.connect()) {
                eprintln!("assistants cannot read applications yet: {error}");
            }
        });
    }

    pub fn known(&self, id: u64) -> Option<Element> {
        self.lock().known.get(&u32::try_from(id).ok()?).cloned()
    }

    /// Reads a window, in a thread. Returns lines of text.
    pub fn read(&self, search: &Search) -> Result<String, String> {
        zbus::block_on(self.walk(search)).map_err(|error| error.to_string())?
    }

    async fn walk(&self, search: &Search) -> zbus::Result<Result<String, String>> {
        let bus = self.connect().await?;
        let nothing = "this application tells nothing about its elements. Use a screenshot of \
                       the window and the pointer. Electron and Chromium ones tell them when \
                       started with --force-renderer-accessibility: the user may want that";
        // One that just opened, or just heard that someone listens, takes a while.
        let mut top = window_of(&bus, search).await?;
        let waits = if self.lock().mute.contains(&search.pid) {
            0
        } else {
            5
        };
        for _ in 0..waits {
            if top.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(300));
            top = window_of(&bus, search).await?;
        }
        let Some(top) = top else {
            self.lock().mute.insert(search.pid);
            return Ok(Err(nothing.into()));
        };
        let start = match &search.inside {
            // Its name may be what changes, so its kind is enough to know it.
            Some(element) => {
                let there = look(&bus, &element.reference)
                    .await
                    .is_ok_and(|found| found.role == element.role && found.has(SHOWING));
                if !there {
                    return Ok(Err(LEFT.into()));
                }
                element.reference.clone()
            }
            None => top.clone(),
        };
        let (nodes, whole) = gather(&bus, start, TIME, |_| false).await;
        let seen = nodes.len();
        let (mut hidden, mut lines) = (0, Vec::new());
        for (reference, found) in in_order(nodes) {
            if !worth(&found, search) {
                continue;
            }
            if lines.len() == TOLD && !search.all {
                hidden += 1;
                continue;
            }
            let id = self.keep(search.window, &top, reference, &found);
            lines.push(line(id, &found));
        }
        if !whole {
            lines.push("[There is more: filter by text or role.]".to_string());
        }
        if hidden > 0 {
            lines.push(format!("[{hidden} more: filter by text or role.]"));
        }
        if seen <= 1 && search.inside.is_none() {
            return Ok(Err(nothing.into()));
        }
        if lines.is_empty() {
            return Ok(Ok("nothing matches".into()));
        }
        Ok(Ok(lines.join("\n")))
    }

    /// The same element keeps its number.
    fn keep(&self, window: u32, top: &Reference, reference: Reference, found: &Found) -> u32 {
        let mut shared = self.lock();
        let known = shared
            .known
            .iter()
            .find(|(_, element)| element.reference == reference)
            .map(|(id, _)| *id);
        let id = known.unwrap_or(shared.last + 1);
        shared.last = shared.last.max(id);
        shared.known.insert(
            id,
            Element {
                window,
                reference,
                top: top.clone(),
                role: found.role.clone(),
                name: found.name.clone(),
            },
        );
        id
    }

    /// Where an element is now, in a thread. It may have moved, changed or left.
    pub fn place(&self, element: &Element) -> Result<Place, String> {
        let (found, top) = zbus::block_on(async {
            let bus = self.connect().await?;
            let (found, top) = zip(look(&bus, &element.reference), look(&bus, &element.top)).await;
            Ok::<_, zbus::Error>((found?, top))
        })
        .map_err(|_| LEFT)?;
        if found.role != element.role || found.name != element.name || !found.has(SHOWING) {
            return Err(LEFT.into());
        }
        if !found.enabled() {
            return Err("the element is disabled".into());
        }
        let frame = top.ok().and_then(|top| top.area);
        let area = found.area.ok_or("the element has no place")?;
        Ok((area, frame.map(|(_, _, width, height)| (width, height))))
    }

    /// Picks an option of a list, in a thread, without opening it: the
    /// application does it by itself, as for a screen reader.
    pub fn choose(&self, element: &Element, option: &str) -> Result<String, String> {
        self.place(element)?;
        let chosen = zbus::block_on(async {
            let bus = self.connect().await?;
            pick_option(&bus, &element.reference, option).await
        });
        chosen.map_err(|error| error.to_string())?
    }

    /// Whether it is in a menu, whose place each application counts from another
    /// corner.
    pub fn in_menu(element: &Element) -> bool {
        element.role.contains("menu item")
    }

    /// Asks the application to do what a click on the element does, in a thread.
    pub fn act(&self, element: &Element) -> Result<(), String> {
        self.place(element)?;
        let (name, path) = &element.reference;
        let acted = zbus::block_on(async {
            let bus = self.connect().await?;
            let action = Proxy::new(&bus, name.as_str(), path.as_ref(), ACTION).await?;
            action.call::<_, _, bool>("DoAction", &(0i32,)).await
        });
        match acted {
            Ok(true) => Ok(()),
            // It closed with its menu before it could answer.
            Err(zbus::Error::MethodError(..)) if self.place(element).is_err() => Ok(()),
            _ => Err("the application did not do it: look, and use the pointer".into()),
        }
    }

    /// Clicks without the pointer, where the element is a control that says it
    /// does that: in other places the first action may be another thing, such
    /// as sending what a field holds. Returns whether it did.
    pub fn press(&self, element: &Element) -> Result<bool, String> {
        self.place(element)?;
        if !pressable(&element.role) {
            return Ok(false);
        }
        let (name, path) = &element.reference;
        let pressed = zbus::block_on(async {
            let bus = self.connect().await?;
            let action = Proxy::new(&bus, name.as_str(), path.as_ref(), ACTION).await?;
            let does: String = action.call("GetName", &(0i32,)).await?;
            if !is_click(&does) {
                return Ok(false);
            }
            action.call::<_, _, bool>("DoAction", &(0i32,)).await
        });
        match pressed {
            Ok(pressed) => Ok(pressed),
            // It closed, with what it was in, before it could answer.
            Err(zbus::Error::MethodError(..)) => Ok(self.place(element).is_err()),
            Err(error) => Err(error.to_string()),
        }
    }

    pub fn secret(element: &Element) -> bool {
        element.role == SECRET
    }

    /// Whether the focus is in a password field, in a thread. An application
    /// that tells nothing has none as far as anyone can know.
    pub fn secret_focus(&self, search: &Search) -> bool {
        zbus::block_on(async {
            let bus = self.connect().await?;
            let Some(top) = window_of(&bus, search).await? else {
                return Ok(false);
            };
            let secret = |found: &Found| found.has(FOCUSED) && found.role == SECRET;
            let (nodes, _) = gather(&bus, top, GLANCE, secret).await;
            Ok::<bool, zbus::Error>(nodes.iter().any(|node| secret(&node.found)))
        })
        .unwrap_or(false)
    }
}

struct Found {
    role: String,
    name: String,
    states: u64,
    area: Option<Area>,
    children: Vec<Reference>,
    text: Option<String>,
}

impl Found {
    fn has(&self, state: u32) -> bool {
        self.states & (1 << state) != 0
    }

    /// GTK 4 says only that it is sensitive.
    fn enabled(&self) -> bool {
        self.has(ENABLED) || self.has(SENSITIVE)
    }
}

impl Elements {
    /// The connection to the applications, kept from the last time if it still
    /// works.
    async fn connect(&self) -> zbus::Result<Connection> {
        let kept = self.lock().buses.clone();
        if let Some((session, bus)) = kept
            && let Ok(true) = listening(&session).await
            && children(&bus, &root()?).await.is_ok()
        {
            return Ok(bus);
        }
        let session = Connection::session().await?;
        // Applications say nothing until someone listens.
        if !listening(&session).await.unwrap_or(false) {
            let status = status(&session).await?;
            status.set_property("IsEnabled", true).await?;
            // They hear of it and prepare.
            std::thread::sleep(Duration::from_millis(700));
        }
        let bus = Proxy::new(&session, "org.a11y.Bus", "/org/a11y/bus", "org.a11y.Bus").await?;
        let address: String = bus.call("GetAddress", &()).await?;
        let bus = connection::Builder::address(address.as_str())
            .method_timeout(CALL)
            .build()
            .await?;
        self.lock().buses = Some((session, bus.clone()));
        Ok(bus)
    }
}

async fn status(session: &Connection) -> zbus::Result<Proxy<'static>> {
    Proxy::new(session, "org.a11y.Bus", "/org/a11y/bus", "org.a11y.Status").await
}

async fn listening(session: &Connection) -> zbus::Result<bool> {
    status(session).await?.get_property("IsEnabled").await
}

fn root() -> zbus::Result<Reference> {
    Ok((REGISTRY.to_string(), OwnedObjectPath::try_from(ROOT)?))
}

/// Waits for all of them at the same time.
async fn all<T>(futures: impl IntoIterator<Item = impl Future<Output = T>>) -> Vec<T> {
    let mut futures: Vec<Pin<Box<_>>> = futures.into_iter().map(Box::pin).collect();
    let mut done: Vec<Option<T>> = futures.iter().map(|_| None).collect();
    poll_fn(|context| {
        for (future, done) in futures.iter_mut().zip(&mut done) {
            if done.is_none()
                && let Poll::Ready(value) = future.as_mut().poll(context)
            {
                *done = Some(value);
            }
        }
        if done.iter().all(Option::is_some) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
    done.into_iter().flatten().collect()
}

/// An element of the tree of a window, with the one that has it.
struct Node {
    parent: Option<usize>,
    reference: Reference,
    found: Found,
}

/// The elements in sight below `top`, one level after the other, and whether
/// they are all there. Stops early at one that is `wanted`.
async fn gather(
    bus: &Connection,
    top: Reference,
    time: Duration,
    wanted: impl Fn(&Found) -> bool,
) -> (Vec<Node>, bool) {
    let started = Instant::now();
    let mut nodes: Vec<Node> = Vec::new();
    let mut level = vec![(None, top)];
    for depth in 0..=DEEPEST {
        let mut next = Vec::new();
        for part in level.chunks(TOGETHER) {
            if nodes.len() >= MOST || started.elapsed() > time {
                return (nodes, false);
            }
            let found = all(part.iter().map(|(_, reference)| look(bus, reference))).await;
            for ((parent, reference), found) in part.iter().zip(found) {
                let Ok(mut found) = found else {
                    continue;
                };
                if depth > 0 && !found.has(SHOWING) {
                    continue;
                }
                let index = nodes.len();
                let children = std::mem::take(&mut found.children);
                next.extend(children.into_iter().map(|child| (Some(index), child)));
                let stop = wanted(&found);
                nodes.push(Node {
                    parent: *parent,
                    reference: reference.clone(),
                    found,
                });
                if stop {
                    return (nodes, false);
                }
            }
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    (nodes, true)
}

/// As they are read in the window: each one, then what is inside it.
fn in_order(nodes: Vec<Node>) -> Vec<(Reference, Found)> {
    let mut inside: Vec<Vec<usize>> = nodes.iter().map(|_| Vec::new()).collect();
    for (index, node) in nodes.iter().enumerate() {
        if let Some(parent) = node.parent {
            inside[parent].push(index);
        }
    }
    let mut nodes: Vec<Option<Node>> = nodes.into_iter().map(Some).collect();
    let mut waiting = if nodes.is_empty() { vec![] } else { vec![0] };
    let mut ordered = Vec::new();
    while let Some(index) = waiting.pop() {
        waiting.extend(inside[index].iter().rev());
        ordered.extend(nodes[index].take().map(|node| (node.reference, node.found)));
    }
    ordered
}

async fn children(bus: &Connection, (name, path): &Reference) -> zbus::Result<Vec<Reference>> {
    let proxy = Proxy::new(bus, name.as_str(), path.as_ref(), ACCESSIBLE).await?;
    proxy.call("GetChildren", &()).await
}

/// Below a list, with its place in what holds it.
struct Choice {
    name: String,
    reference: Reference,
    holder: Reference,
    index: i32,
}

async fn choices(bus: &Connection, list: &Reference) -> Vec<Choice> {
    let mut found = Vec::new();
    let mut level = vec![list.clone()];
    // A list has its options inside, sometimes in a menu of their own.
    for _ in 0..3 {
        let mut next = Vec::new();
        for holder in level {
            let inside = children(bus, &holder).await.unwrap_or_default();
            for (index, part) in inside.chunks(TOGETHER).enumerate() {
                if found.len() >= CHOICES {
                    return found;
                }
                let names = all(part.iter().map(|one| property(bus, one, "Name"))).await;
                for (at, (reference, name)) in part.iter().zip(names).enumerate() {
                    next.push(reference.clone());
                    found.push(Choice {
                        name: name.unwrap_or_default(),
                        reference: reference.clone(),
                        holder: holder.clone(),
                        index: (index * TOGETHER + at) as i32,
                    });
                }
            }
        }
        level = next;
    }
    found
}

/// The option with this name, or the only one that has it as a part.
fn option_named<'a>(choices: &'a [Choice], option: &str) -> Option<&'a Choice> {
    let wanted = option.trim().to_lowercase();
    if wanted.is_empty() {
        return None;
    }
    let exact = choices
        .iter()
        .find(|choice| choice.name.trim().to_lowercase() == wanted);
    let mut near = choices
        .iter()
        .filter(|choice| choice.name.to_lowercase().contains(&wanted));
    exact.or_else(|| near.next().filter(|_| near.next().is_none()))
}

async fn pick_option(
    bus: &Connection,
    list: &Reference,
    option: &str,
) -> zbus::Result<Result<String, String>> {
    let choices = choices(bus, list).await;
    let Some(choice) = option_named(&choices, option) else {
        let names: Vec<_> = choices
            .iter()
            .map(|choice| choice.name.as_str())
            .filter(|name| !name.is_empty())
            .take(TOLD)
            .collect();
        return Ok(Err(if names.is_empty() {
            "this tells no options: click it and look".into()
        } else {
            format!("one option has to fit. There are: {}", names.join(" | "))
        }));
    };
    // Some answer yes and do nothing, so what the list shows is what counts.
    let chosen = async || {
        for _ in 0..4 {
            std::thread::sleep(Duration::from_millis(60));
            let shown = property(bus, list, "Name").await.unwrap_or_default();
            let tells = choices.iter().any(|other| other.name == shown);
            if tells && shown == choice.name {
                return true;
            }
            // A list whose name is only its label.
            if !tells
                && look(bus, &choice.reference)
                    .await
                    .is_ok_and(|now| now.has(SELECTED))
            {
                return true;
            }
        }
        false
    };
    for holder in [list, &choice.holder] {
        let holder = Proxy::new(bus, holder.0.as_str(), holder.1.as_ref(), SELECTION).await?;
        let place = (choice.index,);
        let taken = holder.call::<_, _, bool>("SelectChild", &place).await;
        if taken.unwrap_or(false) && chosen().await {
            return Ok(Ok(format!("chose \"{}\"", choice.name)));
        }
    }
    let (name, path) = &choice.reference;
    let action = Proxy::new(bus, name.as_str(), path.as_ref(), ACTION).await?;
    let acted = action.call::<_, _, bool>("DoAction", &(0i32,)).await;
    Ok(if acted.unwrap_or(false) && chosen().await {
        Ok(format!("chose \"{}\"", choice.name))
    } else {
        Err("the application does not let it be chosen this way: click it and look".into())
    })
}

/// Whether a kind of element is something that a click only presses.
fn pressable(role: &str) -> bool {
    let kinds = [
        "button",
        "check",
        "radio",
        "switch",
        "link",
        "tab",
        "menu item",
    ];
    !role.contains("spin") && kinds.iter().any(|kind| role.contains(kind))
}

/// Whether the name that an application gives an action is that of a click.
fn is_click(action: &str) -> bool {
    ["click", "press", "toggle", "activate", "jump", "select"]
        .iter()
        .any(|name| action.eq_ignore_ascii_case(name))
}

/// The window of the application: by its process, then by its title.
async fn window_of(bus: &Connection, search: &Search) -> zbus::Result<Option<Reference>> {
    let root = root()?;
    let names = Proxy::new(
        bus,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
    )
    .await?;
    let mut only = None;
    let applications = children(bus, &root).await?;
    let pids = all(applications.iter().map(|application| {
        let name = (application.0.as_str(),);
        let names = &names;
        async move {
            let pid = names.call("GetConnectionUnixProcessID", &name).await;
            pid.unwrap_or(0u32)
        }
    }))
    .await;
    for (application, pid) in applications.into_iter().zip(pids) {
        if i32::try_from(pid) != Ok(search.pid) {
            continue;
        }
        let windows = children(bus, &application).await.unwrap_or_default();
        let single = windows.len() == 1;
        for window in windows {
            let name = property(bus, &window, "Name").await.unwrap_or_default();
            if name == search.title {
                return Ok(Some(window));
            }
            // Titles may be written a little differently.
            let near = !name.is_empty() && search.title.starts_with(&name);
            if single || near {
                only = Some(window);
            }
        }
    }
    Ok(only)
}

/// Asked each time: the copy that a proxy keeps came empty from Qt.
async fn property(bus: &Connection, (name, path): &Reference, key: &str) -> zbus::Result<String> {
    let proxy = Proxy::new(
        bus,
        name.as_str(),
        path.as_ref(),
        "org.freedesktop.DBus.Properties",
    )
    .await?;
    let value: OwnedVariant = proxy.call("Get", &(ACCESSIBLE, key)).await?;
    Ok(value
        .downcast_ref::<&str>()
        .map(str::to_string)
        .unwrap_or_default())
}

async fn look(bus: &Connection, reference: &Reference) -> zbus::Result<Found> {
    let (name, path) = reference;
    let proxy = Proxy::new(bus, name.as_str(), path.as_ref(), ACCESSIBLE).await?;
    let component = Proxy::new(bus, name.as_str(), path.as_ref(), COMPONENT).await?;
    let role = zip(proxy.call("GetRole", &()), proxy.call("GetRoleName", &()));
    let inside = zip(proxy.call("GetState", &()), proxy.call("GetChildren", &()));
    let place = component.call("GetExtents", &(WINDOW,));
    let ((role, inside), (label, area)) = zip(
        zip(role, inside),
        zip(property(bus, reference, "Name"), place),
    )
    .await;
    let role = match role {
        (Ok(PASSWORD), _) => SECRET.to_string(),
        (_, name) => name?,
    };
    let states: Vec<u32> = inside.0?;
    let states = u64::from(states.first().copied().unwrap_or(0))
        | u64::from(states.get(1).copied().unwrap_or(0)) << 32;
    let children = inside.1.unwrap_or_default();
    let mut label = label.unwrap_or_default();
    if label.is_empty() {
        // Buttons with only an icon: what their tooltip says.
        label = property(bus, reference, "Description")
            .await
            .unwrap_or_default();
    }
    let area: Option<(Area,)> = area.ok();
    let area = area
        .map(|(area,)| area)
        .filter(|(_, _, width, height)| *width > 0 && *height > 0);
    let mut found = Found {
        role,
        name: label,
        states,
        area,
        children,
        text: None,
    };
    // What is typed in a password field is never read.
    if found.has(EDITABLE) && found.role != SECRET {
        let text = Proxy::new(bus, name.as_str(), path.as_ref(), "org.a11y.atspi.Text").await?;
        found.text = text.call("GetText", &(0i32, 200i32)).await.ok();
    }
    Ok(found)
}

/// Containers without a name only fill the answer.
fn worth(found: &Found, search: &Search) -> bool {
    if found.area.is_none() {
        return false;
    }
    if !search.role.is_empty() && !found.role.contains(&search.role) {
        return false;
    }
    if !search.filter.is_empty() {
        let text = found.text.as_deref().unwrap_or_default();
        return format!("{} {text}", found.name)
            .to_lowercase()
            .contains(&search.filter);
    }
    !found.name.is_empty() || found.has(EDITABLE) || !search.role.is_empty()
}

fn line(id: u32, found: &Found) -> String {
    let short = |text: &str| -> String {
        let clean: String = text
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(120)
            .collect();
        clean
    };
    let mut line = format!("e{id} {} \"{}\"", found.role, short(&found.name));
    if let Some(text) = &found.text {
        line.push_str(&format!(" text \"{}\"", short(text)));
    }
    for (state, name) in [
        (FOCUSED, "focused"),
        (CHECKED, "checked"),
        (SELECTED, "selected"),
    ] {
        if found.has(state) {
            line.push_str(&format!(" {name}"));
        }
    }
    if !found.enabled() {
        line.push_str(" disabled");
    }
    line
}

/// `e12`, or its number.
pub fn number(value: &Value) -> Option<u64> {
    match value {
        Value::String(text) => text.trim_start_matches('e').parse().ok(),
        value => value.as_u64(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(role: &str, name: &str, states: &[u32]) -> Found {
        Found {
            role: role.into(),
            name: name.into(),
            states: states.iter().map(|state| 1 << state).sum(),
            area: Some((0, 0, 10, 10)),
            children: Vec::new(),
            text: None,
        }
    }

    fn search(filter: &str, role: &str) -> Search {
        Search {
            window: 1,
            pid: 1,
            title: String::new(),
            filter: filter.into(),
            role: role.into(),
            inside: None,
            all: false,
        }
    }

    #[test]
    fn only_controls_are_clicked_without_the_pointer() {
        for role in [
            "button",
            "push button",
            "check box",
            "page tab",
            "check menu item",
            "link",
        ] {
            assert!(super::pressable(role), "{role}");
        }
        for role in ["text", "entry", "spin button", "list item", "panel"] {
            assert!(!super::pressable(role), "{role}");
        }
        assert!(super::is_click("Press") && !super::is_click("ShowMenu"));
    }

    #[test]
    fn only_what_says_something_is_told() {
        assert!(!worth(&found("filler", "", &[]), &search("", "")));
        assert!(worth(&found("push button", "Save", &[]), &search("", "")));
        assert!(worth(
            &found("push button", "Save", &[]),
            &search("sav", "button")
        ));
        assert!(!worth(&found("label", "Save", &[]), &search("", "button")));
        assert!(worth(&found("text", "", &[EDITABLE]), &search("", "")));
    }

    #[test]
    fn an_option_is_found_by_its_name() {
        let path = || (String::new(), OwnedObjectPath::try_from("/a").unwrap());
        let choices: Vec<Choice> = ["Red", "Dark red", "Blue", ""]
            .into_iter()
            .map(|name| Choice {
                name: name.into(),
                reference: path(),
                holder: path(),
                index: 0,
            })
            .collect();
        let named = |option| option_named(&choices, option).map(|choice| choice.name.as_str());
        assert_eq!(named("red"), Some("Red"));
        assert_eq!(named("dark"), Some("Dark red"));
        assert_eq!(named("re"), None);
        assert_eq!(named(""), None);
    }

    #[test]
    fn elements_come_in_the_order_they_are_read() {
        let node = |parent, name: &str| Node {
            parent,
            reference: (name.into(), OwnedObjectPath::try_from("/a").unwrap()),
            found: found("label", name, &[]),
        };
        let nodes = vec![
            node(None, "top"),
            node(Some(0), "a"),
            node(Some(0), "b"),
            node(Some(1), "in a"),
            node(Some(2), "in b"),
        ];
        let names: Vec<_> = in_order(nodes).into_iter().map(|(_, f)| f.name).collect();
        assert_eq!(names, ["top", "a", "in a", "b", "in b"]);
        assert!(in_order(Vec::new()).is_empty());
    }

    #[test]
    fn several_are_waited_for_and_keep_their_order() {
        let numbers = zbus::block_on(all((0..5).map(|number| async move {
            if number % 2 == 0 {
                futures_lite::future::yield_now().await;
            }
            number
        })));
        assert_eq!(numbers, [0, 1, 2, 3, 4]);
    }

    #[test]
    fn a_line_is_short() {
        let told = line(3, &found("check box", "A\nb", &[ENABLED, CHECKED]));
        assert_eq!(told, "e3 check box \"A b\" checked");
        assert_eq!(number(&Value::from("e12")), Some(12));
        assert_eq!(number(&Value::from(12)), Some(12));
        assert_eq!(number(&Value::from("x")), None);
    }
}
