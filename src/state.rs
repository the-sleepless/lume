use std::{ffi::OsString, sync::Arc, time::Instant};

use crate::core::wake::poke;
use smithay::{
    backend::session::libseat::LibSeatSession,
    desktop::{PopupManager, Space, Window},
    input::{Seat, SeatState, keyboard::XkbConfig, pointer::CursorImageStatus},
    reexports::{
        calloop::{
            EventLoop, Interest, LoopHandle, LoopSignal, Mode, PostAction, generic::Generic,
        },
        input::Device,
        wayland_server::{
            Display, DisplayHandle,
            backend::{ClientData, ClientId, DisconnectReason},
        },
    },
    wayland::{compositor::CompositorClientState, socket::ListeningSocketSource},
    xwayland::X11Wm,
};

use crate::{
    core::{
        clipboard::Clipboard, development::Assistants, framegen::Framegen, globals::Globals,
        input::Taken, outputs::Outputs, windows::Windows, x11_state::Reader,
    },
    services::{Services, settings},
    shell::Shell,
};

pub struct Lume {
    pub globals: Globals,
    pub outputs: Outputs,
    pub windows: Windows,
    pub shell: Shell,
    pub services: Services,
    pub handle: LoopHandle<'static, Lume>,
    pub xwm: Option<X11Wm>,
    pub x11_display: Option<u32>,
    pub x11_state: Option<Reader>,
    pub environment_watcher: Option<std::process::Child>,
    pub clipboard: Clipboard,
    pub framegen: Framegen,
    pub assistants: Assistants,
    pub last_input: Instant,
    pub super_armed: bool,
    pub super_tapped: bool,
    pub taken: Taken,
    pub absolute_pointer: bool,
    pub blanked: bool,
    pub look: (bool, bool, u64, bool),
    pub devices: Vec<Device>,
    pub session: Option<LibSeatSession>,
    pub last_frame: Instant,
    pub cursor: CursorImageStatus,
    pub terminal: Option<String>,
    pub start_time: Instant,
    pub socket_name: OsString,
    pub display_handle: DisplayHandle,
    pub loop_signal: LoopSignal,
    pub space: Space<Window>,
    pub popups: PopupManager,
    pub seat: Seat<Lume>,
}

impl Lume {
    pub fn new(
        event_loop: &mut EventLoop<'static, Self>,
        display: Display<Self>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let dh = display.handle();
        let mut seat_state = SeatState::new();
        let mut seat: Seat<Self> = seat_state.new_wl_seat(&dh, "lume");
        let (layout, variant, options) = settings::xkb();
        let keymap = XkbConfig {
            layout: &layout,
            variant: &variant,
            options: Some(options),
            ..Default::default()
        };
        seat.add_keyboard(
            keymap,
            settings::REPEAT_DELAY.get() as i32,
            settings::REPEAT_RATE.get() as i32,
        )?;
        seat.add_pointer();

        let socket = ListeningSocketSource::new_auto()?;
        let socket_name = socket.socket_name().to_os_string();

        event_loop
            .handle()
            .insert_source(socket, |stream, _, state| {
                if let Err(error) = state
                    .display_handle
                    .insert_client(stream, Arc::new(ClientState::default()))
                {
                    eprintln!("client refused: {error}");
                }
            })?;

        event_loop.handle().insert_source(
            Generic::new(display, Interest::READ, Mode::Level),
            |_, display, state| {
                unsafe {
                    display.get_mut().dispatch_clients(state)?;
                }
                poke();
                Ok(PostAction::Continue)
            },
        )?;

        Ok(Self {
            globals: Globals::new(&dh, seat_state, event_loop.handle()),
            outputs: Outputs::default(),
            windows: Windows::default(),
            shell: Shell::new(),
            services: Services::new(),
            handle: event_loop.handle(),
            xwm: None,
            x11_display: None,
            x11_state: None,
            environment_watcher: None,
            clipboard: Clipboard::new(),
            framegen: Framegen::default(),
            assistants: Assistants::default(),
            last_input: Instant::now(),
            super_armed: false,
            super_tapped: false,
            taken: Taken::default(),
            absolute_pointer: false,
            blanked: false,
            look: (
                settings::light(),
                settings::night(),
                1.0f64.to_bits(),
                settings::beacon(),
            ),
            devices: Vec::new(),
            session: None,
            last_frame: Instant::now(),
            cursor: CursorImageStatus::default_named(),
            terminal: None,
            start_time: Instant::now(),
            socket_name,
            loop_signal: event_loop.get_signal(),
            space: Space::default(),
            popups: PopupManager::default(),
            seat,
            display_handle: dh,
        })
    }
}

#[derive(Default)]
pub struct ClientState {
    /// Set for clients that connected through a sandbox.
    pub security: Option<smithay::wayland::security_context::SecurityContext>,
    pub compositor_state: CompositorClientState,
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, _client_id: ClientId, _reason: DisconnectReason) {}
}
