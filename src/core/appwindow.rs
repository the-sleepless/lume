use std::{
    fs::{self, File, OpenOptions},
    io,
    os::{
        fd::AsFd,
        unix::{
            fs::{FileExt, OpenOptionsExt},
            net::UnixStream,
        },
    },
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread,
};

use smithay::reexports::{
    calloop::channel::Sender,
    wayland_server::{DisplayHandle, backend::ClientId},
};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_buffer, wl_compositor, wl_registry, wl_shm, wl_shm_pool, wl_surface},
};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::{
    decoration::zv1::client::{zxdg_decoration_manager_v1, zxdg_toplevel_decoration_v1},
    shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base},
};

use crate::state::ClientState;

pub const APP_ID: &str = "lume-settings";
const SIZE: (i32, i32) = (980, 660);
const MINIMUM: (i32, i32) = (720, 480);

pub enum Event {
    Ready(Handle),
    Resize(i32, i32),
    Closed,
}

#[derive(Clone)]
pub struct Handle {
    connection: Connection,
    queue: QueueHandle<Client>,
    surface: wl_surface::WlSurface,
    shm: wl_shm::WlShm,
    viewport: wp_viewport::WpViewport,
}

fn scratch() -> io::Result<File> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let directory = std::env::var_os("XDG_RUNTIME_DIR")
        .ok_or_else(|| io::Error::other("XDG_RUNTIME_DIR is not set"))?;
    let path = std::path::Path::new(&directory).join(format!(
        "lume-frame-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    fs::remove_file(path)?;
    Ok(file)
}

impl Handle {
    /// Shows a frame of `width` by `height` pixels as a window of `size`
    /// logical units.
    pub fn present(
        &self,
        mut pixels: Vec<u8>,
        (width, height): (i32, i32),
        size: (i32, i32),
    ) -> io::Result<()> {
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let file = scratch()?;
        file.write_all_at(&pixels, 0)?;
        let length = pixels.len() as i32;
        let pool = self.shm.create_pool(file.as_fd(), length, &self.queue, ());
        let buffer = pool.create_buffer(
            0,
            width,
            height,
            width * 4,
            wl_shm::Format::Argb8888,
            &self.queue,
            (),
        );
        pool.destroy();
        self.viewport.set_destination(size.0, size.1);
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface.damage_buffer(0, 0, width, height);
        self.surface.commit();
        self.connection.flush().map_err(io::Error::other)
    }
}

struct Client {
    events: Sender<Event>,
    pending: (i32, i32),
    closed: bool,
}

pub fn open(display: &mut DisplayHandle, events: Sender<Event>) -> io::Result<ClientId> {
    let (server, client) = UnixStream::pair()?;
    let id = display
        .insert_client(server, Arc::new(ClientState::default()))?
        .id();
    thread::Builder::new()
        .name("settings-window".into())
        .spawn(move || {
            if let Err(error) = run(client, events.clone()) {
                eprintln!("settings window: {error}");
            }
            let _ = events.send(Event::Closed);
        })?;
    Ok(id)
}

fn run(stream: UnixStream, events: Sender<Event>) -> Result<(), Box<dyn std::error::Error>> {
    let connection = Connection::from_socket(stream)?;
    let (globals, mut queue) = registry_queue_init::<Client>(&connection)?;
    let qh = queue.handle();
    let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 4..=4, ())?;
    let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ())?;
    let shell: xdg_wm_base::XdgWmBase = globals.bind(&qh, 1..=1, ())?;
    let decorations: zxdg_decoration_manager_v1::ZxdgDecorationManagerV1 =
        globals.bind(&qh, 1..=1, ())?;

    let viewporter: wp_viewporter::WpViewporter = globals.bind(&qh, 1..=1, ())?;
    let surface = compositor.create_surface(&qh, ());
    let viewport = viewporter.get_viewport(&surface, &qh, ());
    let window = shell.get_xdg_surface(&surface, &qh, ());
    let toplevel = window.get_toplevel(&qh, ());
    toplevel.set_title(crate::i18n::tr("Settings").into());
    toplevel.set_app_id(APP_ID.into());
    toplevel.set_min_size(MINIMUM.0, MINIMUM.1);
    decorations
        .get_toplevel_decoration(&toplevel, &qh, ())
        .set_mode(zxdg_toplevel_decoration_v1::Mode::ServerSide);
    surface.commit();

    let handle = Handle {
        connection: connection.clone(),
        queue: qh.clone(),
        surface,
        shm,
        viewport,
    };
    let _ = events.send(Event::Ready(handle));
    let mut client = Client {
        events,
        pending: SIZE,
        closed: false,
    };
    while !client.closed {
        queue.blocking_dispatch(&mut client)?;
    }
    toplevel.destroy();
    window.destroy();
    connection.flush()?;
    Ok(())
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for Client {
    fn event(
        _: &mut Self,
        shell: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            shell.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for Client {
    fn event(
        client: &mut Self,
        window: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            window.ack_configure(serial);
            let _ = client
                .events
                .send(Event::Resize(client.pending.0, client.pending.1));
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for Client {
    fn event(
        client: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } if width > 0 && height > 0 => {
                client.pending = (width, height);
            }
            xdg_toplevel::Event::Close => client.closed = true,
            _ => {}
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, ()> for Client {
    fn event(
        _: &mut Self,
        buffer: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            buffer.destroy();
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Client {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Client: wl_compositor::WlCompositor);
delegate_noop!(Client: wp_viewporter::WpViewporter);
delegate_noop!(Client: wp_viewport::WpViewport);
delegate_noop!(Client: ignore wl_shm::WlShm);
delegate_noop!(Client: wl_shm_pool::WlShmPool);
delegate_noop!(Client: ignore wl_surface::WlSurface);
delegate_noop!(Client: zxdg_decoration_manager_v1::ZxdgDecorationManagerV1);
delegate_noop!(Client: ignore zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1);
