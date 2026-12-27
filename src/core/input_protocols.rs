//! Pointer lock for games, idle inhibiting for video, input methods and the
//! restrictions on sandboxed clients.

use std::sync::Arc;

use smithay::{
    backend::input::{Event, InputBackend, PointerMotionEvent},
    delegate_idle_inhibit, delegate_idle_notify, delegate_input_method_manager,
    delegate_pointer_constraints, delegate_relative_pointer, delegate_security_context,
    delegate_text_input_manager,
    desktop::{PopupKind, PopupManager},
    input::pointer::{PointerHandle, RelativeMotionEvent},
    reexports::{
        calloop::LoopHandle,
        wayland_server::{Client, DisplayHandle, Resource, protocol::wl_surface::WlSurface},
    },
    utils::{IsAlive, Logical, Point, Rectangle},
    wayland::{
        compositor::{RegionAttributes, get_parent},
        idle_inhibit::{IdleInhibitHandler, IdleInhibitManagerState},
        idle_notify::{IdleNotifierHandler, IdleNotifierState},
        input_method::{InputMethodHandler, InputMethodManagerState, PopupSurface},
        pointer_constraints::{
            PointerConstraint, PointerConstraintsHandler, PointerConstraintsState,
            with_pointer_constraint,
        },
        relative_pointer::RelativePointerManagerState,
        security_context::{
            SecurityContext, SecurityContextHandler, SecurityContextListenerSource,
            SecurityContextState,
        },
        text_input::TextInputManagerState,
    },
};

use crate::{
    core::xwayland::surface_of,
    shell::decor::Hit,
    state::{ClientState, Lume},
};

/// Clients that came in through a sandbox's security context. They do not get
/// the globals that read other applications' input or clipboard.
pub fn sandboxed(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_some_and(|data| data.security.is_some())
}

pub struct InputProtocols {
    _constraints: PointerConstraintsState,
    _relative: RelativePointerManagerState,
    _idle_inhibit: IdleInhibitManagerState,
    pub idle: IdleNotifierState<Lume>,
    pub inhibitors: Vec<WlSurface>,
    _text: TextInputManagerState,
    _method: InputMethodManagerState,
    _security: SecurityContextState,
}

impl InputProtocols {
    pub fn new(display: &DisplayHandle, handle: LoopHandle<'static, Lume>) -> Self {
        Self {
            _constraints: PointerConstraintsState::new::<Lume>(display),
            _relative: RelativePointerManagerState::new::<Lume>(display),
            _idle_inhibit: IdleInhibitManagerState::new::<Lume>(display),
            idle: IdleNotifierState::new(display, handle),
            inhibitors: Vec::new(),
            _text: TextInputManagerState::new::<Lume>(display),
            _method: InputMethodManagerState::new::<Lume, _>(display, |client| !sandboxed(client)),
            _security: SecurityContextState::new::<Lume, _>(display, |client| !sandboxed(client)),
        }
    }
}

enum Held {
    Free,
    Locked,
    Confined(Option<RegionAttributes>),
}

impl Lume {
    /// The client surface receiving the pointer at `position` and its origin,
    /// unless the shell is in the way.
    fn client_under(
        &self,
        position: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        let modal = self.shell.overview.open
            || self.shell.menu.open
            || self.shell.confirm.is_some()
            || self.shell.context.is_some();
        if modal || self.overlay_at(position) {
            return None;
        }
        match self.hit(position) {
            Some(Hit::Client(_, surface, origin)) => Some((surface, origin)),
            _ => None,
        }
    }

    fn held(&self, pointer: &PointerHandle<Self>) -> Held {
        let position = pointer.current_location();
        let mut held = Held::Free;
        if let Some((surface, origin)) = self.client_under(position) {
            with_pointer_constraint(&surface, pointer, |constraint| {
                let Some(constraint) = constraint.filter(|c| c.is_active()) else {
                    return;
                };
                let local = (position - origin).to_i32_round();
                if constraint
                    .region()
                    .is_some_and(|region| !region.contains(local))
                {
                    return;
                }
                held = match &*constraint {
                    PointerConstraint::Locked(_) => Held::Locked,
                    PointerConstraint::Confined(confined) => {
                        Held::Confined(confined.region().cloned())
                    }
                };
            });
        }
        held
    }

    pub fn pointer_locked(&self) -> bool {
        self.seat
            .get_pointer()
            .is_some_and(|pointer| matches!(self.held(&pointer), Held::Locked))
    }

    /// Movement from a relative device: reported as such to games, and kept
    /// from moving the cursor out of where a client holds it.
    pub fn pointer_moved<I: InputBackend>(&mut self, event: I::PointerMotionEvent) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let previous = pointer.current_location();
        let under = self.client_under(previous);
        let held = self.held(&pointer);
        pointer.relative_motion(
            self,
            under.clone(),
            &RelativeMotionEvent {
                delta: event.delta(),
                delta_unaccel: event.delta_unaccel(),
                utime: event.time(),
            },
        );
        let location = self.clamp_pointer(previous, previous + event.delta());
        let allowed = match (&held, &under) {
            (Held::Locked, _) => false,
            (Held::Confined(region), Some((surface, origin))) => {
                self.client_under(location)
                    .is_some_and(|(other, _)| &other == surface)
                    && region
                        .as_ref()
                        .is_none_or(|region| region.contains((location - *origin).to_i32_round()))
            }
            _ => true,
        };
        if !allowed {
            pointer.frame(self);
            return;
        }
        self.on_motion(location, event.time_msec());
        self.activate_constraint();
    }

    pub fn activate_constraint(&mut self) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let position = pointer.current_location();
        let Some((surface, origin)) = self.client_under(position) else {
            return;
        };
        with_pointer_constraint(&surface, &pointer, |constraint| {
            if let Some(constraint) = constraint.filter(|c| !c.is_active()) {
                let local = (position - origin).to_i32_round();
                if constraint
                    .region()
                    .is_none_or(|region| region.contains(local))
                {
                    constraint.activate();
                }
            }
        });
    }

    /// True while a window on screen asks for the display to stay on.
    pub fn idle_inhibited(&mut self) -> bool {
        self.globals.input.inhibitors.retain(IsAlive::alive);
        self.shell.lock.is_none()
            && self.globals.input.inhibitors.iter().any(|surface| {
                let mut root = surface.clone();
                while let Some(parent) = get_parent(&root) {
                    root = parent;
                }
                self.space
                    .elements()
                    .any(|window| surface_of(window).as_ref() == Some(&root))
            })
    }
}

impl PointerConstraintsHandler for Lume {
    fn new_constraint(&mut self, surface: &WlSurface, pointer: &PointerHandle<Self>) {
        if pointer
            .current_focus()
            .is_some_and(|focus| &focus == surface)
        {
            self.activate_constraint();
        }
    }

    fn cursor_position_hint(
        &mut self,
        surface: &WlSurface,
        pointer: &PointerHandle<Self>,
        location: Point<f64, Logical>,
    ) {
        let active = with_pointer_constraint(surface, pointer, |constraint| {
            constraint.is_some_and(|c| c.is_active())
        });
        if active
            && let Some((under, origin)) = self.client_under(pointer.current_location())
            && &under == surface
        {
            pointer.set_location(origin + location);
        }
    }
}

impl IdleInhibitHandler for Lume {
    fn inhibit(&mut self, surface: WlSurface) {
        self.globals.input.inhibitors.push(surface);
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        self.globals
            .input
            .inhibitors
            .retain(|held| held.id() != surface.id());
    }
}

impl IdleNotifierHandler for Lume {
    fn idle_notifier_state(&mut self) -> &mut IdleNotifierState<Self> {
        &mut self.globals.input.idle
    }
}

impl InputMethodHandler for Lume {
    fn new_popup(&mut self, surface: PopupSurface) {
        if let Err(error) = self.popups.track_popup(PopupKind::from(surface)) {
            eprintln!("input method popup refused: {error}");
        }
    }

    fn dismiss_popup(&mut self, surface: PopupSurface) {
        if let Some(parent) = surface.get_parent().map(|parent| parent.surface.clone()) {
            let _ = PopupManager::dismiss_popup(&parent, &PopupKind::from(surface));
        }
    }

    fn popup_repositioned(&mut self, _surface: PopupSurface) {}

    fn parent_geometry(&self, parent: &WlSurface) -> Rectangle<i32, Logical> {
        self.window_for(parent)
            .map(|window| window.geometry())
            .unwrap_or_default()
    }
}

impl SecurityContextHandler for Lume {
    fn context_created(&mut self, source: SecurityContextListenerSource, context: SecurityContext) {
        let added = self.handle.insert_source(source, move |stream, _, state| {
            let data = ClientState {
                security: Some(context.clone()),
                ..Default::default()
            };
            if let Err(error) = state.display_handle.insert_client(stream, Arc::new(data)) {
                eprintln!("sandboxed client refused: {error}");
            }
        });
        if let Err(error) = added {
            eprintln!("security context: {error}");
        }
    }
}

delegate_pointer_constraints!(Lume);
delegate_relative_pointer!(Lume);
delegate_idle_inhibit!(Lume);
delegate_idle_notify!(Lume);
delegate_text_input_manager!(Lume);
delegate_input_method_manager!(Lume);
delegate_security_context!(Lume);
