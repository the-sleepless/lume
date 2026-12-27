use smithay::{
    desktop::Window,
    input::pointer::{
        AxisFrame, ButtonEvent, GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent,
        GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent,
        GestureSwipeEndEvent, GestureSwipeUpdateEvent, GrabStartData, MotionEvent, PointerGrab,
        PointerInnerHandle, RelativeMotionEvent,
    },
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point, Rectangle, Size},
    wayland::{compositor::with_states, shell::xdg::SurfaceCachedState},
};

use crate::{core::xwayland::surface_of, state::Lume};

const BTN_LEFT: u32 = 0x110;

#[derive(Clone, Copy)]
pub struct Edges {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
}

impl From<xdg_toplevel::ResizeEdge> for Edges {
    fn from(edge: xdg_toplevel::ResizeEdge) -> Self {
        let bits = edge as u32;
        Self {
            top: bits & 1 != 0,
            bottom: bits & 2 != 0,
            left: bits & 4 != 0,
            right: bits & 8 != 0,
        }
    }
}

pub struct Resize {
    pub surface: WlSurface,
    pub edges: Edges,
    pub initial: Rectangle<i32, Logical>,
    pub finished: bool,
}

pub enum Action {
    Move(Point<i32, Logical>),
    Resize(Edges, Rectangle<i32, Logical>),
}

pub struct WindowGrab {
    pub start_data: GrabStartData<Lume>,
    pub window: Window,
    pub action: Action,
}

impl WindowGrab {
    fn resize_to(&self, edges: Edges, initial: Size<i32, Logical>, delta: Point<f64, Logical>) {
        let Some(toplevel) = self.window.toplevel() else {
            return;
        };
        let (min, max) = with_states(toplevel.wl_surface(), |states| {
            let mut guard = states.cached_state.get::<SurfaceCachedState>();
            let data = guard.current();
            (data.min_size, data.max_size)
        });
        let limit = |value: i32, min: i32, max: i32| {
            let max = if max == 0 { i32::MAX } else { max };
            value.min(max).max(min.max(1))
        };
        let mut size = initial;
        if edges.left {
            size.w -= delta.x as i32;
        } else if edges.right {
            size.w += delta.x as i32;
        }
        if edges.top {
            size.h -= delta.y as i32;
        } else if edges.bottom {
            size.h += delta.y as i32;
        }
        toplevel.with_pending_state(|state| {
            state.states.set(xdg_toplevel::State::Resizing);
            state.size = Some((limit(size.w, min.w, max.w), limit(size.h, min.h, max.h)).into());
        });
        toplevel.send_pending_configure();
    }
}

impl PointerGrab<Lume> for WindowGrab {
    fn motion(
        &mut self,
        data: &mut Lume,
        handle: &mut PointerInnerHandle<'_, Lume>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        handle.motion(data, None, event);
        let delta = event.location - self.start_data.location;
        match self.action {
            Action::Move(mut initial) => {
                if surface_of(&self.window).is_some_and(|s| data.is_maximized(&s)) {
                    if delta.x.abs() < 8.0 && delta.y.abs() < 8.0 {
                        return;
                    }
                    if let Some(previous) = data.unmaximize(&self.window) {
                        let x = self.start_data.location.x as i32 - previous.size.w / 2;
                        let top = data
                            .output_at(self.start_data.location.to_i32_floor())
                            .map_or(0, |screen| data.work_area_on(screen).loc.y);
                        initial = (x, top + data.bar_height(&self.window)).into();
                        self.action = Action::Move(initial);
                    }
                }
                let mut location = (initial.to_f64() + delta).to_i32_round::<i32>();
                let top = data
                    .output_at(event.location.to_i32_floor())
                    .map_or(0, |screen| data.work_area_on(screen).loc.y);
                location.y = location.y.max(top + data.bar_height(&self.window));
                data.space.map_element(self.window.clone(), location, true);
            }
            Action::Resize(edges, initial) => {
                if let Some(surface) = self.window.x11_surface() {
                    let mut area = initial;
                    if edges.left {
                        area.size.w -= delta.x as i32;
                    } else if edges.right {
                        area.size.w += delta.x as i32;
                    }
                    if edges.top {
                        area.size.h -= delta.y as i32;
                    } else if edges.bottom {
                        area.size.h += delta.y as i32;
                    }
                    let least = surface.min_size().unwrap_or_default();
                    let most = surface.max_size().unwrap_or_default();
                    let limit = |value: i32, least: i32, most: i32| {
                        let most = if most > 0 { most } else { i32::MAX };
                        value.min(most).max(least)
                    };
                    area.size.w = limit(area.size.w, least.w.max(120), most.w);
                    area.size.h = limit(area.size.h, least.h.max(80), most.h);
                    if edges.left {
                        area.loc.x = initial.loc.x + initial.size.w - area.size.w;
                    }
                    if edges.top {
                        area.loc.y = initial.loc.y + initial.size.h - area.size.h;
                    }
                    if let Err(error) = surface.configure(area) {
                        eprintln!("xwayland: {error}");
                    }
                    data.space.map_element(self.window.clone(), area.loc, true);
                } else {
                    self.resize_to(edges, initial.size, delta);
                }
            }
        }
    }

    fn button(
        &mut self,
        data: &mut Lume,
        handle: &mut PointerInnerHandle<'_, Lume>,
        event: &ButtonEvent,
    ) {
        handle.button(data, event);
        if !handle.current_pressed().contains(&BTN_LEFT) {
            let position = handle.current_location();
            handle.unset_grab(self, data, event.serial, event.time, true);
            let delta = position - self.start_data.location;
            if matches!(self.action, Action::Move(_)) && delta.x.abs() + delta.y.abs() > 8.0 {
                data.drop_window(&self.window, position);
            }
        }
    }

    fn unset(&mut self, data: &mut Lume) {
        if let Action::Resize(..) = self.action
            && let Some(toplevel) = self.window.toplevel()
        {
            toplevel.with_pending_state(|state| {
                state.states.unset(xdg_toplevel::State::Resizing);
            });
            toplevel.send_pending_configure();
            if let Some(resize) = &mut data.windows.resize {
                resize.finished = true;
            }
        }
    }

    fn start_data(&self) -> &GrabStartData<Lume> {
        &self.start_data
    }

    fn relative_motion(
        &mut self,
        data: &mut Lume,
        handle: &mut PointerInnerHandle<'_, Lume>,
        focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &RelativeMotionEvent,
    ) {
        handle.relative_motion(data, focus, event);
    }

    fn axis(
        &mut self,
        data: &mut Lume,
        handle: &mut PointerInnerHandle<'_, Lume>,
        details: AxisFrame,
    ) {
        handle.axis(data, details);
    }

    fn frame(&mut self, data: &mut Lume, handle: &mut PointerInnerHandle<'_, Lume>) {
        handle.frame(data);
    }

    fn gesture_swipe_begin(
        &mut self,
        data: &mut Lume,
        handle: &mut PointerInnerHandle<'_, Lume>,
        event: &GestureSwipeBeginEvent,
    ) {
        handle.gesture_swipe_begin(data, event);
    }

    fn gesture_swipe_update(
        &mut self,
        data: &mut Lume,
        handle: &mut PointerInnerHandle<'_, Lume>,
        event: &GestureSwipeUpdateEvent,
    ) {
        handle.gesture_swipe_update(data, event);
    }

    fn gesture_swipe_end(
        &mut self,
        data: &mut Lume,
        handle: &mut PointerInnerHandle<'_, Lume>,
        event: &GestureSwipeEndEvent,
    ) {
        handle.gesture_swipe_end(data, event);
    }

    fn gesture_pinch_begin(
        &mut self,
        data: &mut Lume,
        handle: &mut PointerInnerHandle<'_, Lume>,
        event: &GesturePinchBeginEvent,
    ) {
        handle.gesture_pinch_begin(data, event);
    }

    fn gesture_pinch_update(
        &mut self,
        data: &mut Lume,
        handle: &mut PointerInnerHandle<'_, Lume>,
        event: &GesturePinchUpdateEvent,
    ) {
        handle.gesture_pinch_update(data, event);
    }

    fn gesture_pinch_end(
        &mut self,
        data: &mut Lume,
        handle: &mut PointerInnerHandle<'_, Lume>,
        event: &GesturePinchEndEvent,
    ) {
        handle.gesture_pinch_end(data, event);
    }

    fn gesture_hold_begin(
        &mut self,
        data: &mut Lume,
        handle: &mut PointerInnerHandle<'_, Lume>,
        event: &GestureHoldBeginEvent,
    ) {
        handle.gesture_hold_begin(data, event);
    }

    fn gesture_hold_end(
        &mut self,
        data: &mut Lume,
        handle: &mut PointerInnerHandle<'_, Lume>,
        event: &GestureHoldEndEvent,
    ) {
        handle.gesture_hold_end(data, event);
    }
}
