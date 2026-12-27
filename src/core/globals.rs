use smithay::{
    input::SeatState,
    reexports::{calloop::LoopHandle, wayland_server::DisplayHandle},
    wayland::{
        compositor::CompositorState,
        cursor_shape::CursorShapeManagerState,
        fractional_scale::FractionalScaleManagerState,
        output::OutputManagerState,
        selection::data_device::DataDeviceState,
        shell::xdg::{XdgShellState, decoration::XdgDecorationState},
        shm::ShmState,
        xwayland_keyboard_grab::XWaylandKeyboardGrabState,
        xwayland_shell::XWaylandShellState,
    },
};

use crate::{
    core::{input_protocols::InputProtocols, protocols::Protocols},
    state::Lume,
};

pub struct Globals {
    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub shm_state: ShmState,
    pub seat_state: SeatState<Lume>,
    pub data_device_state: DataDeviceState,
    pub protocols: Protocols,
    pub input: InputProtocols,
    pub xwayland_shell_state: XWaylandShellState,
    pub _xwayland_grab_state: XWaylandKeyboardGrabState,
    pub _fractional_scale_state: FractionalScaleManagerState,
    pub _decoration_state: XdgDecorationState,
    pub _cursor_shape_state: CursorShapeManagerState,
    pub _output_manager_state: OutputManagerState,
}

impl Globals {
    pub fn new(
        dh: &DisplayHandle,
        seat_state: SeatState<Lume>,
        handle: LoopHandle<'static, Lume>,
    ) -> Self {
        Self {
            compositor_state: CompositorState::new::<Lume>(dh),
            xdg_shell_state: XdgShellState::new::<Lume>(dh),
            shm_state: ShmState::new::<Lume>(dh, vec![]),
            seat_state,
            data_device_state: DataDeviceState::new::<Lume>(dh),
            protocols: Protocols::new(dh),
            input: InputProtocols::new(dh, handle),
            xwayland_shell_state: XWaylandShellState::new::<Lume>(dh),
            _xwayland_grab_state: XWaylandKeyboardGrabState::new::<Lume>(dh),
            _fractional_scale_state: FractionalScaleManagerState::new::<Lume>(dh),
            _decoration_state: XdgDecorationState::new::<Lume>(dh),
            _cursor_shape_state: CursorShapeManagerState::new::<Lume>(dh),
            _output_manager_state: OutputManagerState::new_with_xdg_output::<Lume>(dh),
        }
    }
}
