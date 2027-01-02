use crate::services::sync::lock;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

use crate::{core::wake::wake, services::signals};
use resvg::tiny_skia::Pixmap;
use zbus::{
    Connection, MatchRule, OwnedVariant, Proxy, Variant, connection, interface,
    message::{Header, Type},
};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const ITEM: &str = "org.kde.StatusNotifierItem";
const MENU: &str = "com.canonical.dbusmenu";
const LIMIT: usize = 24;
const ICON_LIMIT: i32 = 256;
const MENU_LIMIT: usize = 24;
const ICON_BYTES: usize = 128 * 1024;
const SEARCH_LIMIT: usize = 2000;

#[derive(Clone, PartialEq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

#[derive(Clone, PartialEq)]
pub struct Entry {
    pub id: i32,
    pub label: String,
    pub icon_name: String,
    pub pixels: Option<Arc<Pixels>>,
}

#[derive(Clone, Default)]
pub struct Item {
    pub key: String,
    service: String,
    path: String,
    pub title: String,
    pub icon_name: String,
    pub pixels: Option<Arc<Pixels>>,
    pub passive: bool,
    menu: String,
}

#[derive(Default)]
struct Shared {
    items: Vec<Item>,
    revision: u64,
    menu: Option<(String, Vec<Entry>)>,
}

pub enum Command {
    Activate(String),
    Menu(String),
    Click(String, i32),
    /// An item registered, changed or left.
    Refresh,
}

pub struct Tray {
    shared: Arc<Mutex<Shared>>,
    commands: mpsc::Sender<Command>,
}

struct Watcher(Arc<Mutex<Shared>>, mpsc::Sender<Command>);

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    fn register_status_notifier_item(&self, service: String, #[zbus(header)] header: Header<'_>) {
        let sender = header
            .sender()
            .map(|name| name.to_string())
            .unwrap_or_default();
        let (service, path) = if service.starts_with('/') {
            (sender, service)
        } else {
            (service, "/StatusNotifierItem".to_string())
        };
        if service.is_empty() {
            return;
        }
        let key = format!("{service}{path}");
        let mut shared = lock(&self.0);
        if shared.items.len() < LIMIT && !shared.items.iter().any(|item| item.key == key) {
            shared.items.push(Item {
                key,
                service,
                path,
                passive: true,
                ..Item::default()
            });
            let _ = self.1.send(Command::Refresh);
        }
    }

    fn register_status_notifier_host(&self, _service: String) {}

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        lock(&self.0)
            .items
            .iter()
            .map(|item| item.key.clone())
            .collect()
    }

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }
}

fn text(properties: &HashMap<String, OwnedVariant>, name: &str) -> String {
    properties
        .get(name)
        .and_then(|value| value.downcast_ref::<&str>().ok())
        .unwrap_or_default()
        .to_string()
}

fn pixels(properties: &HashMap<String, OwnedVariant>) -> Option<Arc<Pixels>> {
    let value = properties.get("IconPixmap")?.try_clone().ok()?;
    let list: Vec<(i32, i32, Vec<u8>)> = value.try_into().ok()?;
    let (width, height, mut data) = list
        .into_iter()
        .filter(|(w, h, data)| {
            (1..=ICON_LIMIT).contains(w)
                && (1..=ICON_LIMIT).contains(h)
                && data.len() == (*w * *h * 4) as usize
        })
        .max_by_key(|(width, ..)| *width)?;
    for pixel in data.as_chunks_mut::<4>().0 {
        let [a, r, g, b] = [pixel[0], pixel[1], pixel[2], pixel[3]];
        let premultiply = |c: u8| (c as u16 * a as u16 / 255) as u8;
        pixel.copy_from_slice(&[premultiply(r), premultiply(g), premultiply(b), a]);
    }
    Some(Arc::new(Pixels {
        width: width as u32,
        height: height as u32,
        data,
    }))
}

fn png(data: &[u8]) -> Option<Arc<Pixels>> {
    if data.len() > ICON_BYTES || !data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let side = |at: usize| {
        let bytes = data.get(at..at + 4)?.try_into().ok()?;
        Some(u32::from_be_bytes(bytes))
    };
    let fits = |side: u32| (1..=ICON_LIMIT as u32).contains(&side);
    if !fits(side(16)?) || !fits(side(20)?) {
        return None;
    }
    let pixmap = Pixmap::decode_png(data).ok()?;
    Some(Arc::new(Pixels {
        width: pixmap.width(),
        height: pixmap.height(),
        data: pixmap.data().to_vec(),
    }))
}

fn themed_file(root: &str, name: &str) -> Option<PathBuf> {
    if !root.starts_with('/') || name.is_empty() || name.contains('/') {
        return None;
    }
    let wanted = [format!("{name}.svg"), format!("{name}.png")];
    let mut left = SEARCH_LIMIT;
    find(Path::new(root), &wanted, 0, &mut left)
}

fn find(dir: &Path, wanted: &[String; 2], depth: u8, left: &mut usize) -> Option<PathBuf> {
    for entry in fs::read_dir(dir).ok()?.flatten() {
        *left = left.checked_sub(1)?;
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if depth < 3
                && let Some(found) = find(&entry.path(), wanted, depth + 1, left)
            {
                return Some(found);
            }
        } else if wanted.iter().any(|name| entry.file_name() == name.as_str()) {
            return Some(entry.path());
        }
    }
    None
}

async fn proxy<'a>(
    connection: &Connection,
    service: &str,
    path: &str,
    interface: &'static str,
) -> zbus::Result<Proxy<'a>> {
    Proxy::new(connection, service.to_string(), path.to_string(), interface).await
}

async fn read(connection: &Connection, item: &Item) -> zbus::Result<Item> {
    let properties = proxy(
        connection,
        &item.service,
        &item.path,
        "org.freedesktop.DBus.Properties",
    )
    .await?;
    let all: HashMap<String, OwnedVariant> = properties.call("GetAll", &(ITEM,)).await?;
    let menu = all
        .get("Menu")
        .and_then(|value| value.downcast_ref::<zbus::ObjectPath>().ok())
        .map(|path| path.to_string())
        .unwrap_or_default();
    let title = text(&all, "Title");
    let mut icon_name = text(&all, "IconName");
    if let Some(path) = themed_file(&text(&all, "IconThemePath"), &icon_name) {
        icon_name = path.to_string_lossy().into_owned();
    }
    Ok(Item {
        title: if title.is_empty() {
            text(&all, "Id")
        } else {
            title
        },
        icon_name,
        pixels: pixels(&all),
        passive: text(&all, "Status") == "Passive",
        menu,
        ..item.clone()
    })
}

fn refresh(connection: &Connection, shared: &Mutex<Shared>) {
    let items = lock(shared).items.clone();
    for item in items {
        let updated = zbus::block_on(read(connection, &item));
        let mut shared = lock(shared);
        let Some(index) = shared.items.iter().position(|other| other.key == item.key) else {
            continue;
        };
        match updated {
            Ok(updated) => {
                let old = &shared.items[index];
                let changed = old.title != updated.title
                    || old.icon_name != updated.icon_name
                    || old.pixels.as_deref() != updated.pixels.as_deref()
                    || old.passive != updated.passive;
                shared.items[index] = updated;
                shared.revision += u64::from(changed);
            }
            Err(_) => {
                shared.items.remove(index);
                shared.revision += 1;
            }
        }
    }
}

type Node = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);

fn menu_picture(properties: &HashMap<String, OwnedVariant>) -> Option<Arc<Pixels>> {
    let value = properties.get("icon-data")?.try_clone().ok()?;
    let data: Vec<u8> = value.try_into().ok()?;
    png(&data)
}

/// A menu label without its access key: `_` marks it, `__` is one underscore.
fn plain(label: &str) -> String {
    label
        .split("__")
        .map(|part| part.replace('_', ""))
        .collect::<Vec<_>>()
        .join("_")
}

fn entries(node: Node, prefix: &str, theme: &str, list: &mut Vec<Entry>) {
    for child in node.2 {
        let Ok(child) = Node::try_from(child) else {
            continue;
        };
        let flag = |name: &str| {
            child
                .1
                .get(name)
                .and_then(|value| value.downcast_ref::<bool>().ok())
        };
        if flag("visible") == Some(false)
            || flag("enabled") == Some(false)
            || text(&child.1, "type") == "separator"
        {
            continue;
        }
        let label = plain(&text(&child.1, "label"));
        let label = if prefix.is_empty() {
            label
        } else {
            format!("{prefix} › {label}")
        };
        if child.2.is_empty() {
            if !label.is_empty() && list.len() < MENU_LIMIT {
                let mut icon_name = text(&child.1, "icon-name");
                if let Some(path) = themed_file(theme, &icon_name) {
                    icon_name = path.to_string_lossy().into_owned();
                }
                let on = child
                    .1
                    .get("toggle-state")
                    .and_then(|value| value.downcast_ref::<i32>().ok())
                    == Some(1);
                let label = if on { format!("✓ {label}") } else { label };
                list.push(Entry {
                    id: child.0,
                    label,
                    icon_name,
                    pixels: menu_picture(&child.1),
                });
            }
        } else {
            entries(child, &label, theme, list);
        }
    }
}

async fn layout(connection: &Connection, item: &Item) -> zbus::Result<Vec<Entry>> {
    let menu = proxy(connection, &item.service, &item.menu, MENU).await?;
    let _ = menu.call::<_, _, bool>("AboutToShow", &(0i32,)).await;
    let (_, root): (u32, Node) = menu
        .call("GetLayout", &(0i32, 3i32, Vec::<&str>::new()))
        .await?;
    let theme = proxy(connection, &item.service, &item.path, ITEM)
        .await?
        .get_property::<String>("IconThemePath")
        .await
        .unwrap_or_default();
    let mut list = Vec::new();
    entries(root, "", &theme, &mut list);
    Ok(list)
}

async fn run(
    connection: &Connection,
    shared: &Mutex<Shared>,
    command: Command,
) -> zbus::Result<()> {
    let find = |key: &str| {
        lock(shared)
            .items
            .iter()
            .find(|item| item.key == key)
            .cloned()
    };
    match command {
        Command::Activate(key) => {
            if let Some(item) = find(&key) {
                let target = proxy(connection, &item.service, &item.path, ITEM).await?;
                if target
                    .call::<_, _, ()>("Activate", &(0i32, 0i32))
                    .await
                    .is_err()
                {
                    Box::pin(run(connection, shared, Command::Menu(key))).await?;
                }
            }
        }
        Command::Menu(key) => {
            if let Some(item) = find(&key) {
                if item.menu.is_empty() {
                    let target = proxy(connection, &item.service, &item.path, ITEM).await?;
                    target
                        .call::<_, _, ()>("ContextMenu", &(0i32, 0i32))
                        .await?;
                } else {
                    let list = layout(connection, &item).await?;
                    lock(shared).menu = Some((key, list));
                }
            }
        }
        Command::Refresh => {}
        Command::Click(key, id) => {
            if let Some(item) = find(&key) {
                let menu = proxy(connection, &item.service, &item.menu, MENU).await?;
                menu.call::<_, _, ()>("Event", &(id, "clicked", Variant::from(0i32), 0u32))
                    .await?;
            }
        }
    }
    Ok(())
}

/// Asks for a refresh when an item says it changed or drops off the bus.
fn follow(
    connection: &Connection,
    shared: &Arc<Mutex<Shared>>,
    commands: &mpsc::Sender<Command>,
) -> zbus::Result<()> {
    let changed = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface(ITEM)
        .build()?;
    let sender = commands.clone();
    signals::listen(connection, changed, move |_| {
        sender.send(Command::Refresh).is_ok()
    })?;
    let properties = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.DBus.Properties")
        .arg(0, ITEM)
        .build()?;
    let sender = commands.clone();
    signals::listen(connection, properties, move |_| {
        sender.send(Command::Refresh).is_ok()
    })?;
    let owners = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .build()?;
    let (items, sender) = (shared.clone(), commands.clone());
    signals::listen(connection, owners, move |message| {
        let gone = message
            .body()
            .deserialize::<(String, String, String)>()
            .ok()
            .filter(|(_, _, new)| new.is_empty())
            .is_some_and(|(name, ..)| lock(&items).items.iter().any(|item| item.service == name));
        !gone || sender.send(Command::Refresh).is_ok()
    })
}

fn serve(
    shared: Arc<Mutex<Shared>>,
    sender: mpsc::Sender<Command>,
    commands: mpsc::Receiver<Command>,
) -> zbus::Result<()> {
    let connection = zbus::block_on(
        connection::Builder::session()
            .serve_at(
                "/StatusNotifierWatcher",
                Watcher(shared.clone(), sender.clone()),
            )
            .name(WATCHER)
            .method_timeout(Duration::from_secs(2))
            .build(),
    )?;
    follow(&connection, &shared, &sender)?;
    while let Ok(first) = commands.recv() {
        // A burst of signals costs one refresh.
        let mut stale = false;
        for command in std::iter::once(first).chain(commands.try_iter()) {
            if matches!(command, Command::Refresh) {
                stale = true;
                continue;
            }
            if let Err(error) = zbus::block_on(run(&connection, &shared, command)) {
                eprintln!("tray: {error}");
            }
            wake();
        }
        if stale {
            let before = lock(&shared).revision;
            refresh(&connection, &shared);
            if lock(&shared).revision != before {
                wake();
            }
        }
    }
    Ok(())
}

impl Tray {
    pub fn start() -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (commands, receiver) = mpsc::channel();
        let server = shared.clone();
        let sender = commands.clone();
        thread::spawn(move || {
            if let Err(error) = serve(server, sender, receiver) {
                eprintln!("system tray unavailable: {error}");
            }
        });
        Self { shared, commands }
    }

    pub fn items(&self) -> Vec<Item> {
        lock(&self.shared)
            .items
            .iter()
            .filter(|item| !item.passive)
            .cloned()
            .collect()
    }

    pub fn revision(&self) -> u64 {
        lock(&self.shared).revision
    }

    pub fn take_menu(&self) -> Option<(String, Vec<Entry>)> {
        lock(&self.shared).menu.take()
    }

    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_keys_leave_the_label() {
        assert_eq!(plain("_Quit"), "Quit");
        assert_eq!(plain("my__file _x"), "my_file x");
    }

    #[test]
    fn menu_pictures_are_decoded_only_within_limits() {
        let small = Pixmap::new(16, 16).unwrap().encode_png().unwrap();
        assert_eq!(png(&small).map(|p| (p.width, p.height)), Some((16, 16)));
        let large = Pixmap::new(300, 1).unwrap().encode_png().unwrap();
        assert!(png(&large).is_none());
        assert!(png(b"not a picture").is_none());
    }

    #[test]
    fn theme_path_names_cannot_escape() {
        assert!(themed_file("/usr/share", "../passwd").is_none());
        assert!(themed_file("relative", "icon").is_none());
    }
}
