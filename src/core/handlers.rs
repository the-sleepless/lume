use std::time::{Duration, Instant};

use smithay::reexports::wayland_server::protocol::wl_data_source::WlDataSource;
use smithay::wayland::{
    compositor::{Blocker, BufferAssignment, SurfaceAttributes, add_blocker, add_pre_commit_hook},
    dmabuf::get_dmabuf,
    drm_syncobj::DrmSyncobjCachedState,
};
use smithay::{
    backend::renderer::utils::on_commit_buffer_handler,
    delegate_compositor, delegate_cursor_shape, delegate_data_device, delegate_fractional_scale,
    delegate_output, delegate_seat, delegate_shm, delegate_xdg_decoration, delegate_xdg_shell,
    desktop::{
        PopupKeyboardGrab, PopupKind, PopupPointerGrab, Window, find_popup_root_surface,
        get_popup_toplevel_coords,
    },
    input::{
        Seat, SeatHandler, SeatState,
        pointer::{CursorImageStatus, Focus, GrabStartData},
    },
    output::Output,
    reexports::{
        calloop::{EventSource, Interest},
        wayland_protocols::xdg::{
            decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode, shell::server::xdg_toplevel,
        },
        wayland_server::{
            Client, Resource,
            protocol::{
                wl_buffer::WlBuffer, wl_output::WlOutput, wl_seat::WlSeat, wl_surface::WlSurface,
            },
        },
    },
    utils::{Logical, Point, Rectangle, Serial},
    wayland::compositor::with_states,
    wayland::fractional_scale::{FractionalScaleHandler, with_fractional_scale},
    wayland::{
        buffer::BufferHandler,
        compositor::{
            CompositorClientState, CompositorHandler, CompositorState, get_parent,
            is_sync_subsurface,
        },
        output::OutputHandler,
        selection::{
            data_device::{
                ClientDndGrabHandler, DataDeviceHandler, DataDeviceState, ServerDndGrabHandler,
                set_data_device_focus,
            },
            primary_selection::set_primary_focus,
        },
        shell::xdg::{
            PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
            decoration::XdgDecorationHandler,
        },
        shm::{ShmHandler, ShmState},
        tablet_manager::TabletSeatHandler,
    },
};

impl Lume {
    /// The commit applies when `source` says that `blocker` is clear.
    pub fn hold_commit<S>(
        &mut self,
        surface: &WlSurface,
        client: Client,
        blocker: impl Blocker + Send + 'static,
        source: S,
    ) where
        S: EventSource<Event = (), Ret = Result<(), std::io::Error>> + 'static,
    {
        let waiting = self.handle.insert_source(source, move |(), _, state| {
            state.commit_released(&client);
            Ok(())
        });
        if waiting.is_ok() {
            add_blocker(surface, blocker);
        }
    }

    /// Applies the commits of a client that have nothing left to wait for.
    pub fn commit_released(&mut self, client: &Client) {
        let display = self.display_handle.clone();
        self.client_compositor_state(client)
            .blocker_cleared(self, &display);
        crate::core::wake::poke();
    }
}

use crate::core::xwayland::surface_of;
use crate::{
    core::grab::{Action, Edges, Resize, WindowGrab},
    core::render::Effect,
    shell::decor::BAR,
    state::{ClientState, Lume},
};
use smithay::xwayland::XWaylandClientData;

impl CompositorHandler for Lume {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.globals.compositor_state
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        if let Some(state) = client.get_data::<XWaylandClientData>() {
            return &state.compositor_state;
        }
        &client.get_data::<ClientState>().unwrap().compositor_state
    }

    fn destroyed(&mut self, _surface: &WlSurface) {
        self.expire_activation_tokens();
    }

    /// Holds a commit back until the client's GPU work is done. Otherwise the
    /// frame that shows it waits, and with it the whole desktop.
    fn new_surface(&mut self, surface: &WlSurface) {
        add_pre_commit_hook::<Self, _>(surface, |state, _, surface| {
            let (acquire, dmabuf) = with_states(surface, |states| {
                let acquire = states
                    .cached_state
                    .get::<DrmSyncobjCachedState>()
                    .pending()
                    .acquire_point
                    .clone();
                let mut attributes = states.cached_state.get::<SurfaceAttributes>();
                let dmabuf = match &attributes.pending().buffer {
                    Some(BufferAssignment::NewBuffer(buffer)) => get_dmabuf(buffer).cloned().ok(),
                    _ => None,
                };
                (acquire, dmabuf)
            });
            let Some(client) = surface.client() else {
                return;
            };
            if let Some(point) = acquire {
                if let Ok((blocker, source)) = point.generate_blocker() {
                    state.hold_commit(surface, client, blocker, source);
                }
            } else if let Some(dmabuf) = dmabuf
                && let Ok((blocker, source)) = dmabuf.generate_blocker(Interest::READ)
            {
                state.hold_commit(surface, client, blocker, source);
            }
        });
    }

    fn commit(&mut self, surface: &WlSurface) {
        // A window taking its picture away is about to close: keep a copy of it.
        let unmapping = with_states(surface, |states| {
            let mut attributes = states.cached_state.get::<SurfaceAttributes>();
            matches!(attributes.current().buffer, Some(BufferAssignment::Removed))
        });
        let closing = unmapping.then(|| {
            let mut windows = self.space.elements();
            windows
                .find(|window| surface_of(window).as_ref() == Some(surface))
                .cloned()
        });
        if let Some(window) = closing.flatten() {
            self.bid_farewell(&window);
        }
        on_commit_buffer_handler::<Self>(surface);

        if !is_sync_subsurface(surface) {
            let mut root = surface.clone();
            while let Some(parent) = get_parent(&root) {
                root = parent;
            }
            let found = self
                .space
                .elements()
                .find(|window| surface_of(window).as_ref() == Some(&root))
                .cloned();
            self.assistants_saw(found.as_ref());
            if let Some(window) = found {
                window.on_commit();
                self.framegen_committed(&window);
                if let Some(toplevel) = window.toplevel()
                    && !toplevel.is_initial_configure_sent()
                {
                    toplevel.send_configure();
                }
                self.fit_new(&window);
            }
            self.apply_resize(&root);
        }

        self.popups.commit(surface);
        if let Some(PopupKind::Xdg(popup)) = self.popups.find_popup(surface)
            && !popup.is_initial_configure_sent()
            && let Err(error) = popup.send_configure()
        {
            eprintln!("popup without configure: {error}");
        }
    }
}

impl Lume {
    fn unconstrain(&self, popup: &PopupSurface) {
        let Ok(root) = find_popup_root_surface(&PopupKind::Xdg(popup.clone())) else {
            return;
        };
        let Some(window) = self.window_for(&root) else {
            return;
        };
        let Some(area) = self.area_for(&window) else {
            return;
        };
        let Some(location) = self.space.element_location(&window) else {
            return;
        };
        let mut target = area;
        target.loc -= location;
        target.loc -= get_popup_toplevel_coords(&PopupKind::Xdg(popup.clone()));
        popup.with_pending_state(|state| {
            state.geometry = state.positioner.get_unconstrained_geometry(target);
        });
    }

    pub fn is_double_click(&mut self, surface: &WlSurface, location: Point<f64, Logical>) -> bool {
        let double = self
            .windows
            .last_click
            .take()
            .is_some_and(|(last, time, previous)| {
                let distance = location - previous;
                &last == surface
                    && time.elapsed() < Duration::from_millis(400)
                    && distance.x.abs() < 8.0
                    && distance.y.abs() < 8.0
            });
        if !double {
            self.windows.last_click = Some((surface.clone(), Instant::now(), location));
        }
        double
    }

    pub fn start_move(&mut self, window: Window, start_data: GrabStartData<Lume>, serial: Serial) {
        let Some(location) = self.space.element_location(&window) else {
            return;
        };
        if let Some(pointer) = self.seat.get_pointer() {
            let grab = WindowGrab {
                start_data,
                window,
                action: Action::Move(location),
            };
            pointer.set_grab(self, grab, serial, Focus::Clear);
        }
    }

    pub fn start_resize(
        &mut self,
        window: Window,
        edges: Edges,
        start_data: GrabStartData<Lume>,
        serial: Serial,
    ) {
        let Some(location) = self.space.element_location(&window) else {
            return;
        };
        let initial = Rectangle::new(location, window.geometry().size);
        if let Some(toplevel) = window.toplevel() {
            self.windows.resize = Some(Resize {
                surface: toplevel.wl_surface().clone(),
                edges,
                initial,
                finished: false,
            });
        }
        if let Some(pointer) = self.seat.get_pointer() {
            let grab = WindowGrab {
                start_data,
                window,
                action: Action::Resize(edges, initial),
            };
            pointer.set_grab(self, grab, serial, Focus::Clear);
        }
    }

    fn set_decorated(&mut self, toplevel: &ToplevelSurface) {
        toplevel.with_pending_state(|state| state.decoration_mode = Some(Mode::ServerSide));
        let surface = toplevel.wl_surface();
        if !self.windows.decorated.contains(surface) {
            self.windows.decorated.push(surface.clone());
            if let Some(window) = self.window_for(surface)
                && let Some(mut location) = self.space.element_location(&window)
            {
                location.y = location
                    .y
                    .max(BAR + self.area_for(&window).map_or(0, |area| area.loc.y));
                self.space.map_element(window, location, false);
            }
            self.refit_surface(surface);
        }
        if toplevel.is_initial_configure_sent() {
            toplevel.send_pending_configure();
        }
    }

    /// A program may ask to be maximized before saying who draws its title bar.
    fn refit_surface(&mut self, surface: &WlSurface) {
        if let Some(window) = self.window_for(surface) {
            self.refit(&window);
        }
    }

    fn set_undecorated(&mut self, toplevel: &ToplevelSurface) {
        toplevel.with_pending_state(|state| state.decoration_mode = Some(Mode::ClientSide));
        let surface = toplevel.wl_surface();
        let count = self.windows.decorated.len();
        self.windows.decorated.retain(|other| other != surface);
        if self.windows.decorated.len() != count {
            self.refit_surface(surface);
        }
        if toplevel.is_initial_configure_sent() {
            toplevel.send_pending_configure();
        }
    }

    fn apply_resize(&mut self, surface: &WlSurface) {
        let Some(resize) = &self.windows.resize else {
            return;
        };
        if &resize.surface != surface {
            return;
        }
        let (edges, initial, finished) = (resize.edges, resize.initial, resize.finished);
        if let Some(window) = self.window_for(surface)
            && let Some(mut location) = self.space.element_location(&window)
        {
            let size = window.geometry().size;
            if edges.left {
                location.x = initial.loc.x + initial.size.w - size.w;
            }
            if edges.top {
                location.y = initial.loc.y + initial.size.h - size.h;
            }
            self.space.map_element(window, location, false);
        }
        if finished {
            self.windows.resize = None;
        }
    }
}

fn check_grab(seat: &WlSeat, surface: &WlSurface, serial: Serial) -> Option<GrabStartData<Lume>> {
    let pointer = Seat::<Lume>::from_resource(seat)?.get_pointer()?;
    if !pointer.has_grab(serial) {
        return None;
    }
    let start_data = pointer.grab_start_data()?;
    let (focus, _) = start_data.focus.as_ref()?;
    focus
        .id()
        .same_client_as(&surface.id())
        .then_some(start_data)
}

impl XdgDecorationHandler for Lume {
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        self.set_decorated(&toplevel);
    }

    fn request_mode(&mut self, toplevel: ToplevelSurface, mode: Mode) {
        if mode == Mode::ClientSide {
            self.set_undecorated(&toplevel);
        } else {
            self.set_decorated(&toplevel);
        }
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        self.set_decorated(&toplevel);
    }
}

impl BufferHandler for Lume {
    fn buffer_destroyed(&mut self, _buffer: &WlBuffer) {}
}

impl ShmHandler for Lume {
    fn shm_state(&self) -> &ShmState {
        &self.globals.shm_state
    }
}

impl XdgShellHandler for Lume {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.globals.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        let location = self.next_location();
        let window = Window::new_wayland_window(surface);
        self.space.map_element(window.clone(), location, true);
        self.windows.open.push(window.clone());
        self.windows.unruled.push(window.clone());
        self.windows.unfitted.push(window.clone());
        self.animate(window.clone(), Effect::Open);
        if !self.owns_settings(&window) {
            self.window_arrived();
        }
        self.focus(Some(window));
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        self.forget(surface.wl_surface());
    }

    fn move_request(&mut self, surface: ToplevelSurface, seat: WlSeat, serial: Serial) {
        let Some(start_data) = check_grab(&seat, surface.wl_surface(), serial) else {
            return;
        };
        if self.is_double_click(surface.wl_surface(), start_data.location) {
            if let Some(window) = self.window_for(surface.wl_surface()) {
                self.toggle_maximize(&window);
            }
            return;
        }
        let Some(window) = self.window_for(surface.wl_surface()) else {
            return;
        };
        self.start_move(window, start_data, serial);
    }

    fn resize_request(
        &mut self,
        surface: ToplevelSurface,
        seat: WlSeat,
        serial: Serial,
        edges: xdg_toplevel::ResizeEdge,
    ) {
        let Some(start_data) = check_grab(&seat, surface.wl_surface(), serial) else {
            return;
        };
        let Some(window) = self.window_for(surface.wl_surface()) else {
            return;
        };
        self.start_resize(window, edges.into(), start_data, serial);
    }

    fn maximize_request(&mut self, surface: ToplevelSurface) {
        if let Some(window) = self.window_for(surface.wl_surface()) {
            self.maximize(&window);
        }
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        if let Some(window) = self.window_for(surface.wl_surface()) {
            let _ = self.unmaximize(&window);
        }
    }

    fn fullscreen_request(&mut self, surface: ToplevelSurface, output: Option<WlOutput>) {
        let wanted = output
            .and_then(|output| Output::from_resource(&output))
            .and_then(|output| self.space.output_geometry(&output));
        if let Some(window) = self.window_for(surface.wl_surface()) {
            self.enter_fullscreen_on(&window, wanted);
        }
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        if let Some(window) = self.window_for(surface.wl_surface()) {
            self.leave_fullscreen(&window);
        }
    }

    fn minimize_request(&mut self, surface: ToplevelSurface) {
        self.minimize(surface.wl_surface());
    }

    fn new_popup(&mut self, surface: PopupSurface, positioner: PositionerState) {
        surface.with_pending_state(|state| {
            state.geometry = positioner.get_geometry();
            state.positioner = positioner;
        });
        self.unconstrain(&surface);
        if let Err(error) = self.popups.track_popup(PopupKind::Xdg(surface)) {
            eprintln!("popup ignored: {error}");
        }
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        surface.with_pending_state(|state| {
            state.geometry = positioner.get_geometry();
            state.positioner = positioner;
        });
        self.unconstrain(&surface);
        surface.send_repositioned(token);
    }

    fn grab(&mut self, surface: PopupSurface, seat: WlSeat, serial: Serial) {
        let Some(seat) = Seat::<Lume>::from_resource(&seat) else {
            return;
        };
        let kind = PopupKind::Xdg(surface);
        if self.ghost_menu(&kind) {
            return;
        }
        let Ok(root) = find_popup_root_surface(&kind) else {
            return;
        };
        let Ok(grab) = self.popups.grab_popup(
            crate::core::xwayland::Focus::Wayland(root),
            kind,
            &seat,
            serial,
        ) else {
            return;
        };
        if let Some(keyboard) = seat.get_keyboard() {
            keyboard.set_focus(self, grab.current_grab(), serial);
            keyboard.set_grab(self, PopupKeyboardGrab::new(&grab), serial);
        }
        if let Some(pointer) = seat.get_pointer() {
            pointer.set_grab(self, PopupPointerGrab::new(&grab), serial, Focus::Keep);
        }
    }
}

impl SeatHandler for Lume {
    type KeyboardFocus = crate::core::xwayland::Focus;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.globals.seat_state
    }

    fn cursor_image(&mut self, _seat: &Seat<Self>, image: CursorImageStatus) {
        self.cursor = image;
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&crate::core::xwayland::Focus>) {
        let focused = focused.and_then(crate::core::xwayland::Focus::surface);
        let dh = &self.display_handle;
        let client = focused.and_then(|surface| dh.get_client(surface.id()).ok());
        set_data_device_focus(dh, seat, client.clone());
        set_primary_focus(dh, seat, client);
    }
}

impl DataDeviceHandler for Lume {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.globals.data_device_state
    }
}

impl ClientDndGrabHandler for Lume {
    fn started(&mut self, source: Option<WlDataSource>, icon: Option<WlSurface>, _: Seat<Self>) {
        self.shell.drops.source = source;
        self.shell.drops.icon = icon;
    }

    fn dropped(&mut self, _: Option<WlSurface>, _: bool, _: Seat<Self>) {
        self.shell.drops.source = None;
        self.shell.drops.icon = None;
    }
}
/// Drags Lume starts, out of the clipboard history.
impl ServerDndGrabHandler for Lume {
    fn send(&mut self, mime: String, fd: std::os::fd::OwnedFd, _: Seat<Self>) {
        self.send_dragged(&mime, fd);
    }

    fn dropped(&mut self, _: Seat<Self>) {}

    fn cancelled(&mut self, _: Seat<Self>) {
        self.clipboard.end_drag();
    }

    fn finished(&mut self, _: Seat<Self>) {
        self.clipboard.end_drag();
    }
}
impl OutputHandler for Lume {}
impl TabletSeatHandler for Lume {}

delegate_compositor!(Lume);
delegate_shm!(Lume);
delegate_xdg_shell!(Lume);
delegate_seat!(Lume);
delegate_data_device!(Lume);
delegate_output!(Lume);
delegate_cursor_shape!(Lume);

impl FractionalScaleHandler for Lume {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        let scale = self.scale();
        with_states(&surface, |states| {
            with_fractional_scale(states, |fraction| fraction.set_preferred_scale(scale));
        });
    }
}

delegate_fractional_scale!(Lume);
delegate_xdg_decoration!(Lume);
