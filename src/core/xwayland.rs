use std::{borrow::Cow, io::Write, os::fd::OwnedFd, process::Stdio, sync::Arc, thread};

use smithay::{
    backend::input::KeyState,
    delegate_xwayland_keyboard_grab, delegate_xwayland_shell,
    desktop::{PopupKind, Window, space::RenderZindex},
    input::{
        Seat,
        keyboard::{KeyboardTarget, KeysymHandle, ModifiersState},
    },
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{IsAlive, Logical, Point, Rectangle, SERIAL_COUNTER, Serial},
    wayland::{
        seat::WaylandFocus,
        selection::{
            SelectionTarget,
            data_device::{
                clear_data_device_selection, current_data_device_selection_userdata,
                request_data_device_client_selection, set_data_device_selection,
            },
            primary_selection::{
                clear_primary_selection, current_primary_selection_userdata,
                request_primary_client_selection, set_primary_selection,
            },
        },
        xwayland_keyboard_grab::XWaylandKeyboardGrabHandler,
        xwayland_shell::{XWaylandShellHandler, XWaylandShellState},
    },
    xwayland::{
        X11Surface, X11Wm, XWayland, XWaylandEvent, XwmHandler,
        xwm::{Reorder, ResizeEdge, WmWindowProperty, XwmId},
    },
};

use crate::core::clipboard::{self, Offered};
use crate::core::x11_state::Reader;
use crate::{core::grab::Edges, core::layout::fit, core::render::Effect, state::Lume};

#[derive(Debug, Clone, PartialEq)]
pub enum Focus {
    Wayland(WlSurface),
    X11(X11Surface),
}

impl Focus {
    pub fn surface(&self) -> Option<WlSurface> {
        match self {
            Focus::Wayland(surface) => Some(surface.clone()),
            Focus::X11(window) => window.wl_surface(),
        }
    }
}

impl From<PopupKind> for Focus {
    fn from(popup: PopupKind) -> Self {
        Focus::Wayland(popup.wl_surface().clone())
    }
}

impl From<Focus> for WlSurface {
    fn from(focus: Focus) -> Self {
        match focus {
            Focus::Wayland(surface) => surface,
            Focus::X11(window) => window.wl_surface().expect("X11 window without a surface"),
        }
    }
}

impl IsAlive for Focus {
    fn alive(&self) -> bool {
        match self {
            Focus::Wayland(surface) => surface.alive(),
            Focus::X11(window) => window.alive(),
        }
    }
}

impl WaylandFocus for Focus {
    fn wl_surface(&self) -> Option<Cow<'_, WlSurface>> {
        self.surface().map(Cow::Owned)
    }
}

impl KeyboardTarget<Lume> for Focus {
    fn enter(
        &self,
        seat: &Seat<Lume>,
        data: &mut Lume,
        keys: Vec<KeysymHandle<'_>>,
        serial: Serial,
    ) {
        match self {
            Focus::Wayland(s) => KeyboardTarget::enter(s, seat, data, keys, serial),
            Focus::X11(w) => KeyboardTarget::enter(w, seat, data, keys, serial),
        }
    }

    fn leave(&self, seat: &Seat<Lume>, data: &mut Lume, serial: Serial) {
        match self {
            Focus::Wayland(s) => KeyboardTarget::leave(s, seat, data, serial),
            Focus::X11(w) => KeyboardTarget::leave(w, seat, data, serial),
        }
    }

    fn key(
        &self,
        seat: &Seat<Lume>,
        data: &mut Lume,
        key: KeysymHandle<'_>,
        state: KeyState,
        serial: Serial,
        time: u32,
    ) {
        match self {
            Focus::Wayland(s) => KeyboardTarget::key(s, seat, data, key, state, serial, time),
            Focus::X11(w) => KeyboardTarget::key(w, seat, data, key, state, serial, time),
        }
    }

    fn modifiers(
        &self,
        seat: &Seat<Lume>,
        data: &mut Lume,
        modifiers: ModifiersState,
        serial: Serial,
    ) {
        match self {
            Focus::Wayland(s) => KeyboardTarget::modifiers(s, seat, data, modifiers, serial),
            Focus::X11(w) => KeyboardTarget::modifiers(w, seat, data, modifiers, serial),
        }
    }
}

pub fn surface_of(window: &Window) -> Option<WlSurface> {
    window.wl_surface().map(Cow::into_owned)
}

pub fn unmanaged(window: &Window) -> bool {
    window
        .x11_surface()
        .is_some_and(X11Surface::is_override_redirect)
}

/// Marks an X11 window that is an overlay, such as GPU Screen Recorder's.
struct Overlay;

/// Overlays take the focus but stay over the windows, on every desktop, and
/// out of the dock, Alt+Tab, the overview and "Show the desktop".
pub fn is_overlay(window: &Window) -> bool {
    window.user_data().get::<Overlay>().is_some()
}

fn report<E: std::fmt::Display>(result: Result<(), E>) {
    if let Err(error) = result {
        eprintln!("xwayland: {error}");
    }
}

impl Lume {
    pub fn start_xwayland(&mut self) {
        let spawned = XWayland::spawn(
            &self.display_handle,
            None,
            std::iter::empty::<(String, String)>(),
            true,
            Stdio::null(),
            Stdio::null(),
            |_| {},
        );
        let result = spawned
            .map_err(|error| error.to_string())
            .and_then(|(x, client)| {
                self.handle
                    .insert_source(x, move |event, _, state| {
                        match event {
                            XWaylandEvent::Ready {
                                x11_socket,
                                display_number,
                            } => {
                                match X11Wm::start_wm(
                                    state.handle.clone(),
                                    x11_socket,
                                    client.clone(),
                                ) {
                                    Ok(wm) => {
                                        state.xwm = Some(wm);
                                        state.x11_display = Some(display_number);
                                        state.x11_state = Reader::start(display_number)
                                            .inspect_err(|error| eprintln!("xwayland: {error}"))
                                            .ok();
                                        state.share_display();
                                    }
                                    Err(error) => eprintln!("xwayland: {error}"),
                                }
                            }
                            XWaylandEvent::Error => eprintln!("XWayland did not start"),
                        }
                        state.run_autostart();
                    })
                    .map(drop)
                    .map_err(|error| error.to_string())
            });
        if let Err(error) = result {
            eprintln!("XWayland unavailable: {error}");
            self.run_autostart();
        }
    }

    pub fn xwayland_selection(&mut self, target: SelectionTarget, types: Option<Vec<String>>) {
        if let Some(xwm) = &mut self.xwm {
            report(xwm.new_selection(target, types));
        }
    }

    pub fn xwayland_send(&mut self, target: SelectionTarget, mime: String, fd: OwnedFd) {
        let handle = self.handle.clone();
        if let Some(xwm) = &mut self.xwm {
            report(xwm.send_selection(target, mime, fd, handle));
        }
    }

    fn x11_window(&self, surface: &X11Surface) -> Option<Window> {
        self.space
            .elements()
            .chain(self.windows.minimized.iter().map(|(window, ..)| window))
            .chain(self.windows.open.iter())
            .find(|window| window.x11_surface() == Some(surface))
            .cloned()
    }

    /// Takes the keyboard back from an X11 window that grabbed it: until then
    /// every change of focus is ignored, even once that window is gone.
    pub fn end_x11_grab(&mut self) {
        if let Some(keyboard) = self.seat.get_keyboard()
            && keyboard.is_grabbed()
            && matches!(keyboard.current_focus(), Some(Focus::X11(_)))
        {
            keyboard.unset_grab(self);
        }
    }

    fn remove_x11(&mut self, surface: &X11Surface) {
        if let Some(window) = self.x11_window(surface) {
            self.forget_window(&window);
        }
    }
}

impl XWaylandShellHandler for Lume {
    fn xwayland_shell_state(&mut self) -> &mut XWaylandShellState {
        &mut self.globals.xwayland_shell_state
    }

    fn surface_associated(&mut self, _xwm: XwmId, _surface: WlSurface, window: X11Surface) {
        let focused = Focus::X11(window.clone());
        if let Some(keyboard) = self.seat.get_keyboard()
            && keyboard.current_focus().as_ref() == Some(&focused)
        {
            keyboard.set_focus(self, None, SERIAL_COUNTER.next_serial());
            keyboard.set_focus(self, Some(focused), SERIAL_COUNTER.next_serial());
        }
        // Both are tracked by the surface, which a window does not have yet when it is mapped.
        if let Some(element) = self.x11_window(&window) {
            if window.is_fullscreen() {
                self.enter_fullscreen(&element);
            } else if window.is_maximized() {
                self.maximize(&element);
            }
        }
    }
}

delegate_xwayland_shell!(Lume);

/// Games and overlays that take the whole keyboard.
impl XWaylandKeyboardGrabHandler for Lume {
    fn keyboard_focus_for_xsurface(&self, surface: &WlSurface) -> Option<Focus> {
        self.space
            .elements()
            .filter_map(Window::x11_surface)
            .find(|window| window.wl_surface().as_ref() == Some(surface))
            .cloned()
            .map(Focus::X11)
    }
}

delegate_xwayland_keyboard_grab!(Lume);

impl XwmHandler for Lume {
    fn xwm_state(&mut self, _xwm: XwmId) -> &mut X11Wm {
        self.xwm.as_mut().expect("X11 window manager missing")
    }

    fn new_window(&mut self, _xwm: XwmId, _window: X11Surface) {}

    fn new_override_redirect_window(&mut self, _xwm: XwmId, _window: X11Surface) {}

    fn map_window_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        report(surface.set_mapped(true));
        if self.x11_window(&surface).is_some() {
            return;
        }
        // After `set_mapped`, which sends what Smithay still held back and so
        // lets XWayland answer others. The focus below replaces the property.
        let wanted = self
            .x11_state
            .as_ref()
            .map(|reader| reader.wanted(surface.window_id()));
        if let Some(wanted) = wanted {
            if wanted.fullscreen {
                report(surface.set_fullscreen(true));
            }
            if wanted.maximized {
                report(surface.set_maximized(true));
            }
        }
        self.window_arrived();
        let geometry = surface.geometry();
        let window = Window::new_x11_window(surface.clone());
        let overlay = wanted.is_some_and(|wanted| wanted.overlay);
        if overlay {
            window.user_data().insert_if_missing(|| Overlay);
            window.override_z_index(RenderZindex::Top as u8);
        }
        let parent = surface.is_transient_for().and_then(|id| {
            self.space
                .elements()
                .find(|window| {
                    window
                        .x11_surface()
                        .is_some_and(|other| other.window_id() == id)
                })
                .cloned()
        });
        // A program that chose its own position keeps it.
        let chosen = geometry.loc != Point::from((0, 0));
        let mut location = if chosen {
            geometry.loc
        } else {
            self.next_location()
        };
        let mut size = geometry.size;
        if let Some(mut area) = self.work_area() {
            let bar = self.bar_height(&window);
            area.loc.y += bar;
            area.size.h -= bar;
            let other_screen = self
                .screen()
                .is_some_and(|screen| location.x >= screen.loc.x + screen.size.w);
            if other_screen {
                location.y = location.y.max(area.loc.y);
            } else {
                let minimum = surface.min_size().unwrap_or_default();
                if !chosen {
                    location = self.place_new(&window, size, area, parent.as_ref());
                }
                let fitted = fit(Rectangle::new(location, size), minimum, area);
                (location, size) = (fitted.loc, fitted.size);
            }
        }
        report(surface.configure(Rectangle::new(location, size)));
        self.space.map_element(window.clone(), location, true);
        // The dock and the rules are for the user's windows.
        if !overlay {
            self.windows.open.push(window.clone());
            self.windows.unruled.push(window.clone());
        }
        self.animate(window.clone(), Effect::Open);
        self.focus(Some(window));
    }

    fn mapped_override_redirect_window(&mut self, _xwm: XwmId, surface: X11Surface) {
        let location = surface.geometry().loc;
        let window = Window::new_x11_window(surface);
        // Menus and overlays stay over the windows raised after them.
        window.override_z_index(RenderZindex::Overlay as u8);
        self.space.map_element(window, location, false);
    }

    fn unmapped_window(&mut self, _xwm: XwmId, surface: X11Surface) {
        self.remove_x11(&surface);
        if !surface.is_override_redirect() {
            report(surface.set_mapped(false));
        }
    }

    fn destroyed_window(&mut self, _xwm: XwmId, surface: X11Surface) {
        self.remove_x11(&surface);
    }

    fn configure_request(
        &mut self,
        _xwm: XwmId,
        surface: X11Surface,
        x: Option<i32>,
        y: Option<i32>,
        width: Option<u32>,
        height: Option<u32>,
        _reorder: Option<Reorder>,
    ) {
        let mut geometry = surface.geometry();
        if self.x11_window(&surface).is_none() {
            geometry.loc.x = x.unwrap_or(geometry.loc.x);
            geometry.loc.y = y.unwrap_or(geometry.loc.y);
        }
        if !surface.is_maximized() && !surface.is_fullscreen() {
            geometry.size.w = width.map_or(geometry.size.w, |w| w as i32);
            geometry.size.h = height.map_or(geometry.size.h, |h| h as i32);
        }
        report(surface.configure(geometry));
    }

    fn configure_notify(
        &mut self,
        _xwm: XwmId,
        surface: X11Surface,
        geometry: Rectangle<i32, Logical>,
        _above: Option<u32>,
    ) {
        if surface.is_override_redirect()
            && let Some(window) = self.x11_window(&surface)
        {
            self.space.map_element(window, geometry.loc, false);
        }
    }

    fn maximize_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        if let Some(window) = self.x11_window(&surface) {
            self.maximize(&window);
        } else {
            // Asked before the window opens: remembered until it does.
            report(surface.set_maximized(true));
        }
    }

    fn unmaximize_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        if let Some(window) = self.x11_window(&surface) {
            self.unmaximize(&window);
        } else {
            report(surface.set_maximized(false));
        }
    }

    fn fullscreen_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        if let Some(window) = self.x11_window(&surface) {
            self.enter_fullscreen(&window);
        } else {
            report(surface.set_fullscreen(true));
        }
    }

    fn unfullscreen_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        if let Some(window) = self.x11_window(&surface) {
            self.leave_fullscreen(&window);
        } else {
            report(surface.set_fullscreen(false));
        }
    }

    fn minimize_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        // Without a dock icon nothing would bring an overlay back.
        if self.x11_window(&surface).is_some_and(|w| is_overlay(&w)) {
            return;
        }
        if let Some(surface) = surface.wl_surface() {
            self.minimize(&surface);
        }
    }

    fn property_notify(&mut self, _xwm: XwmId, surface: X11Surface, property: WmWindowProperty) {
        if property == WmWindowProperty::MotifHints
            && let Some(window) = self.x11_window(&surface)
        {
            self.refit(&window);
        }
    }

    fn resize_request(&mut self, _xwm: XwmId, surface: X11Surface, _button: u32, edge: ResizeEdge) {
        let start = self.seat.get_pointer().and_then(|p| p.grab_start_data());
        if let (Some(window), Some(start)) = (self.x11_window(&surface), start) {
            let edges = Edges {
                top: matches!(
                    edge,
                    ResizeEdge::Top | ResizeEdge::TopLeft | ResizeEdge::TopRight
                ),
                bottom: matches!(
                    edge,
                    ResizeEdge::Bottom | ResizeEdge::BottomLeft | ResizeEdge::BottomRight
                ),
                left: matches!(
                    edge,
                    ResizeEdge::Left | ResizeEdge::TopLeft | ResizeEdge::BottomLeft
                ),
                right: matches!(
                    edge,
                    ResizeEdge::Right | ResizeEdge::TopRight | ResizeEdge::BottomRight
                ),
            };
            self.start_resize(window, edges, start, SERIAL_COUNTER.next_serial());
        }
    }

    fn move_request(&mut self, _xwm: XwmId, surface: X11Surface, _button: u32) {
        let start = self.seat.get_pointer().and_then(|p| p.grab_start_data());
        if let (Some(window), Some(start)) = (self.x11_window(&surface), start) {
            self.start_move(window, start, SERIAL_COUNTER.next_serial());
        }
    }

    fn allow_selection_access(&mut self, _xwm: XwmId, _selection: SelectionTarget) -> bool {
        self.seat
            .get_keyboard()
            .and_then(|keyboard| keyboard.current_focus())
            .is_some_and(|focus| matches!(focus, Focus::X11(_)))
    }

    fn send_selection(
        &mut self,
        _xwm: XwmId,
        selection: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
    ) {
        let own: Option<Offered> = match selection {
            SelectionTarget::Clipboard => {
                current_data_device_selection_userdata(&self.seat).map(|data| data.clone())
            }
            SelectionTarget::Primary => {
                current_primary_selection_userdata(&self.seat).map(|data| data.clone())
            }
        };
        if let Some(data) = own.and_then(|own| clipboard::content(&own, &mime_type)) {
            thread::spawn(move || {
                let _ = std::fs::File::from(fd).write_all(&data);
            });
            return;
        }
        match selection {
            SelectionTarget::Clipboard => {
                report(request_data_device_client_selection(
                    &self.seat, mime_type, fd,
                ));
            }
            SelectionTarget::Primary => {
                report(request_primary_client_selection(&self.seat, mime_type, fd));
            }
        }
    }

    fn new_selection(&mut self, _xwm: XwmId, selection: SelectionTarget, mime_types: Vec<String>) {
        let empty: Offered = Arc::from([]);
        match selection {
            SelectionTarget::Clipboard => {
                set_data_device_selection(
                    &self.display_handle,
                    &self.seat,
                    mime_types.clone(),
                    empty,
                );
                self.record_x11(&mime_types);
            }
            SelectionTarget::Primary => {
                set_primary_selection(&self.display_handle, &self.seat, mime_types, empty);
            }
        }
    }

    fn cleared_selection(&mut self, _xwm: XwmId, selection: SelectionTarget) {
        match selection {
            SelectionTarget::Clipboard => {
                if current_data_device_selection_userdata(&self.seat).is_some() {
                    clear_data_device_selection(&self.display_handle, &self.seat);
                }
            }
            SelectionTarget::Primary => {
                if current_primary_selection_userdata(&self.seat).is_some() {
                    clear_primary_selection(&self.display_handle, &self.seat);
                }
            }
        }
    }
}
