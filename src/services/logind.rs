use std::thread;

use zbus::{
    blocking::{Connection, Proxy},
    zvariant::{OwnedFd, OwnedObjectPath},
};

const SERVICE: &str = "org.freedesktop.login1";
const PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION: &str = "org.freedesktop.login1.Session";

pub enum Event {
    Lock,
    Suspending(Option<OwnedFd>),
    Resumed,
}

pub fn watch(deliver: impl Fn(Event) + Clone + Send + 'static) {
    thread::spawn(move || {
        if let Err(error) = serve(deliver) {
            eprintln!("suspend and lock requests are not heard: {error}");
        }
    });
}

fn serve(deliver: impl Fn(Event) + Clone + Send + 'static) -> zbus::Result<()> {
    let connection = Connection::system()?;
    let manager = Proxy::new(&connection, SERVICE, PATH, MANAGER)?;
    let path: OwnedObjectPath = match std::env::var("XDG_SESSION_ID") {
        Ok(id) => manager.call("GetSession", &(id,))?,
        Err(_) => manager.call("GetSessionByPID", &(std::process::id(),))?,
    };
    let session = Proxy::new(&connection, SERVICE, path, SESSION)?;
    let locks = session.receive_signal("Lock")?;
    let locking = deliver.clone();
    thread::spawn(move || {
        for _ in locks {
            locking(Event::Lock);
        }
    });

    let sleeps = manager.receive_signal("PrepareForSleep")?;
    let mut inhibitor = inhibit(&manager);
    for signal in sleeps {
        if signal.body().deserialize::<bool>()? {
            deliver(Event::Suspending(inhibitor.take()));
        } else {
            inhibitor = inhibit(&manager);
            deliver(Event::Resumed);
        }
    }
    Ok(())
}

fn inhibit(manager: &Proxy) -> Option<OwnedFd> {
    manager
        .call(
            "Inhibit",
            &(
                "sleep",
                "Lume",
                "Lock the screen before suspending",
                "delay",
            ),
        )
        .map_err(|error| eprintln!("suspend will not wait for the lock screen: {error}"))
        .ok()
}
