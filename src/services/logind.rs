use std::thread;

use futures_lite::StreamExt;
use zbus::{Connection, OwnedFd, OwnedObjectPath, Proxy};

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
        if let Err(error) = zbus::block_on(serve(deliver)) {
            eprintln!("suspend and lock requests are not heard: {error}");
        }
    });
}

async fn serve(deliver: impl Fn(Event) + Clone + Send + 'static) -> zbus::Result<()> {
    let connection = Connection::system().await?;
    let manager = Proxy::new(&connection, SERVICE, PATH, MANAGER).await?;
    let path: OwnedObjectPath = match std::env::var("XDG_SESSION_ID") {
        Ok(id) => manager.call("GetSession", &(id,)).await?,
        Err(_) => {
            manager
                .call("GetSessionByPID", &(std::process::id(),))
                .await?
        }
    };
    let session = Proxy::new(&connection, SERVICE, path, SESSION).await?;
    let mut locks = session.receive_signal("Lock").await?;
    let locking = deliver.clone();
    thread::spawn(move || {
        zbus::block_on(async {
            while locks.next().await.is_some() {
                locking(Event::Lock);
            }
        });
    });

    let mut sleeps = manager.receive_signal("PrepareForSleep").await?;
    let mut inhibitor = inhibit(&manager).await;
    while let Some(signal) = sleeps.next().await {
        if signal.body().deserialize::<bool>()? {
            deliver(Event::Suspending(inhibitor.take()));
        } else {
            inhibitor = inhibit(&manager).await;
            deliver(Event::Resumed);
        }
    }
    Ok(())
}

async fn inhibit(manager: &Proxy<'_>) -> Option<OwnedFd> {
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
        .await
        .map_err(|error| eprintln!("suspend will not wait for the lock screen: {error}"))
        .ok()
}
