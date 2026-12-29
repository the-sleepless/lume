use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use smithay::{
    backend::{
        allocator::{
            Fourcc,
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
        },
        drm::{
            DrmDevice, DrmDeviceFd, DrmEvent, DrmEventMetadata, DrmEventTime, DrmNode, NodeType,
            compositor::{DrmCompositor, FrameFlags, PrimaryPlaneElement},
            exporter::gbm::GbmFramebufferExporter,
        },
        egl::{EGLContext, EGLDisplay, context::ContextPriority},
        input::InputEvent,
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{
            ImportDma,
            element::{
                Kind,
                memory::MemoryRenderBufferRenderElement,
                surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
            },
            gles::GlesRenderer,
        },
        session::{Event as SessionEvent, Session, libseat::LibSeatSession},
        udev,
    },
    desktop::utils::{
        OutputPresentationFeedback, send_frames_surface_tree,
        take_presentation_feedback_surface_tree,
    },
    input::pointer::{CursorImageStatus, CursorImageSurfaceData},
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::Kind as FeedbackKind,
    reexports::wayland_protocols::xdg::shell::server::xdg_toplevel,
    reexports::{
        calloop::{
            EventLoop, LoopHandle,
            ping::make_ping,
            timer::{TimeoutAction, Timer},
        },
        drm::control::{self, Device as ControlDevice, ModeTypeFlags, connector, crtc},
        input::{AccelProfile, Device, Libinput},
        rustix::fs::OFlags,
        wayland_server::backend::GlobalId,
    },
    utils::{DeviceFd, Logical, Monotonic, Point, Time, Transform},
    wayland::{
        compositor::with_states, fractional_scale::with_fractional_scale, presentation::Refresh,
        seat::WaylandFocus,
    },
};

use crate::{
    core::cursor::Cursors,
    core::outputs::DisplayInfo,
    core::pacing::{HIDDEN, Pacing, frame_time},
    core::render::{self, Element},
    core::trace::{Step, Trace},
    core::wake,
    services::{color, settings, system},
    state::Lume,
};

type Compositor = DrmCompositor<
    GbmAllocator<DrmDeviceFd>,
    GbmFramebufferExporter<DrmDeviceFd>,
    OutputPresentationFeedback,
    DrmDeviceFd,
>;

struct Screen {
    connector: connector::Handle,
    global: GlobalId,
    crtc: crtc::Handle,
    modes: Vec<control::Mode>,
    compositor: Compositor,
    output: Output,
    waiting: bool,
    off: bool,
    queued_locked: bool,
    shows_locked: bool,
    /// When the windows on it were last told to draw.
    called: Instant,
    gamma: Option<[Vec<u16>; 3]>,
    /// Pictures are shown at once, without waiting for the refresh.
    tearing: bool,
}

struct Tty {
    drm: DrmDevice,
    screens: Vec<Screen>,
    renderer: GlesRenderer,
    program: render::Programs,
    cursors: Cursors,
    active: bool,
    tint: (Option<usize>, usize),
    pacing: Pacing,
    /// Some monitor's windows still wait for their callbacks.
    owed: bool,
    /// When the shell last moved on.
    advanced: Instant,
    gbm: GbmDevice<DrmDeviceFd>,
    trace: Option<Trace>,
    /// Device number of the card, for the frame generator to use the same.
    card: Option<u64>,
}

type Shared = Rc<RefCell<Tty>>;

/// The monitors, to be given back before the program ends.
pub struct Hardware(Shared);

impl Hardware {
    /// Turns the monitors off and puts their gamma tables back. It has to run
    /// while the seat is open: the event loop closes it before it drops the
    /// monitors, and the next desktop would inherit them as Lume left them.
    pub fn release(&self) {
        let mut tty = self.0.borrow_mut();
        if !tty.active {
            return;
        }
        tty.active = false;
        for mut screen in std::mem::take(&mut tty.screens) {
            if let Err(error) = screen.compositor.clear() {
                eprintln!("failed to release the monitor: {error}");
            }
            if let Some([red, green, blue]) = &screen.gamma
                && let Err(error) = tty.drm.set_gamma(screen.crtc, red, green, blue)
            {
                eprintln!("failed to give back the monitor's colors: {error}");
            }
        }
    }
}

/// The gamma tables as they were found.
fn gamma(drm: &DrmDevice, crtc: crtc::Handle) -> Option<[Vec<u16>; 3]> {
    let size = drm.get_crtc(crtc).ok()?.gamma_length() as usize;
    let mut tables = [vec![0; size], vec![0; size], vec![0; size]];
    let [red, green, blue] = &mut tables;
    drm.get_gamma(crtc, red, green, blue).ok()?;
    (size >= 2).then_some(tables)
}

fn refresh(mode: &control::Mode) -> u32 {
    (Mode::from(*mode).refresh as u32 + 500) / 1000
}

fn label(mode: &control::Mode) -> String {
    format!("{}x{}@{}", mode.size().0, mode.size().1, refresh(mode))
}

fn chosen(name: &str, modes: &[control::Mode]) -> Option<control::Mode> {
    let wanted = settings::text(&format!("mode-{name}"));
    modes
        .iter()
        .find(|mode| label(mode) == wanted)
        .or_else(|| {
            modes
                .iter()
                .find(|mode| mode.mode_type().contains(ModeTypeFlags::PREFERRED))
        })
        .or_else(|| modes.first())
        .copied()
}

fn rotation(name: &str) -> Transform {
    match settings::text(&format!("rotation-{name}")).as_str() {
        "1" => Transform::_90,
        "2" => Transform::_180,
        "3" => Transform::_270,
        _ => Transform::Normal,
    }
}

fn arrange(screens: &mut [Screen], state: &mut Lume) {
    let primary = settings::text("primary-monitor");
    screens.sort_by_key(|screen| screen.output.name() != primary);
    let outputs: Vec<Output> = state.space.outputs().cloned().collect();
    for output in outputs {
        state.space.unmap_output(&output);
    }
    let mut x = 0;
    for screen in screens.iter_mut() {
        let name = screen.output.name();
        if let Some(mode) = chosen(&name, &screen.modes) {
            if let Err(error) = screen.compositor.use_mode(mode) {
                eprintln!("failed to change the mode of {name}: {error}");
            } else {
                screen.output.change_current_state(
                    Some(Mode::from(mode)),
                    Some(rotation(&name)),
                    None,
                    Some((x, 0).into()),
                );
            }
        }
        state.space.map_output(&screen.output, (x, 0));
        x += state
            .space
            .output_geometry(&screen.output)
            .map_or(0, |area| area.size.w);
    }
    state.outputs.displays = screens
        .iter()
        .map(|screen| {
            let mut modes: Vec<String> = screen.modes.iter().map(label).collect();
            modes.dedup();
            let current = screen.output.current_mode().map_or_else(String::new, |m| {
                format!(
                    "{}x{}@{}",
                    m.size.w,
                    m.size.h,
                    (m.refresh as u32 + 500) / 1000
                )
            });
            DisplayInfo {
                name: screen.output.name(),
                modes,
                current,
            }
        })
        .collect();
    state.refit_maximized();
    state.send_scale();
}

pub fn init(
    event_loop: &mut EventLoop<'static, Lume>,
    state: &mut Lume,
) -> Result<Hardware, Box<dyn std::error::Error>> {
    let (mut session, session_events) = LibSeatSession::new()?;
    let seat = session.seat();
    let seat_name = seat.clone();
    let path = udev::primary_gpu(&seat)?.ok_or("no graphics card found")?;
    let fd = session.open(
        &path,
        OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK,
    )?;
    let fd = DrmDeviceFd::new(DeviceFd::from(fd));
    let (mut drm, drm_events) = DrmDevice::new(fd.clone(), true)?;
    let gbm = GbmDevice::new(fd.clone())?;
    let display = unsafe { EGLDisplay::new(gbm.clone())? };
    // Ahead of the applications, or a heavy one slows the whole desktop down.
    // Drivers that refuse it give a common context.
    let context = EGLContext::new_with_priority(&display, ContextPriority::High)
        .or_else(|_| EGLContext::new(&display))?;
    let mut renderer = unsafe { GlesRenderer::new(context)? };

    let mut screens = Vec::new();
    for (connector, crtc) in pick(&drm, &[])? {
        if let Some(screen) = open_screen(&mut drm, &gbm, &renderer, &connector, crtc, state)? {
            screens.push(screen);
        }
    }
    if screens.is_empty() {
        return Err("no monitor connected".into());
    }
    arrange(&mut screens, state);
    state.outputs.castable = true;
    for screen in &screens {
        apply_profile(&drm, screen, wanted_tint());
    }

    let card =
        DrmNode::from_file(&fd)
            .ok()
            .map(|node| match node.node_with_type(NodeType::Render) {
                Some(Ok(render)) => render.dev_id(),
                _ => node.dev_id(),
            });
    let program = render::programs(&mut renderer)?;
    state
        .globals
        .protocols
        .enable_dmabuf(&state.display_handle, &renderer, Some(&fd));
    state
        .globals
        .protocols
        .enable_display(&state.display_handle, &fd);

    let mut libinput =
        Libinput::new_with_udev::<LibinputSessionInterface<LibSeatSession>>(session.clone().into());
    libinput
        .udev_assign_seat(&seat)
        .map_err(|()| "failed to open the input devices")?;
    state.session = Some(session);

    let tty: Shared = Rc::new(RefCell::new(Tty {
        drm,
        screens,
        renderer,
        program,
        cursors: Cursors::default(),
        active: true,
        tint: (None, 100),
        pacing: Pacing::new(),
        owed: false,
        advanced: Instant::now(),
        gbm,
        trace: Trace::from_environment(),
        card,
    }));
    let handle = event_loop.handle();

    handle.insert_source(
        LibinputInputBackend::new(libinput.clone()),
        |mut event, _, state| {
            match &mut event {
                InputEvent::DeviceAdded { device } => {
                    configure(device);
                    state.devices.push(device.clone());
                }
                InputEvent::DeviceRemoved { device } => {
                    state.devices.retain(|other| other != device);
                }
                _ => {}
            }
            state.user_input(event);
        },
    )?;

    let shared = tty.clone();
    let loop_handle = handle.clone();
    handle.insert_source(session_events, move |event, _, state| match event {
        SessionEvent::PauseSession => {
            libinput.suspend();
            state.services.global_shortcuts.release_all();
            let mut tty = shared.borrow_mut();
            tty.active = false;
            tty.drm.pause();
            state.outputs.sleep_inhibitor = None;
        }
        SessionEvent::ActivateSession => {
            if libinput.resume().is_err() {
                eprintln!("failed to resume the input devices");
            }
            {
                let mut tty = shared.borrow_mut();
                if let Err(error) = tty.drm.activate(false) {
                    eprintln!("failed to resume video: {error}");
                }
                for screen in &mut tty.screens {
                    if let Err(error) = screen.compositor.reset_state() {
                        eprintln!("failed to restore the monitor: {error}");
                    }
                    // The console drew over the screen: the next frame is whole.
                    screen.compositor.reset_buffers();
                    screen.waiting = false;
                }
                tty.active = true;
            }
            draw(&shared, &loop_handle, state);
        }
    })?;

    let shared = tty.clone();
    let loop_handle = handle.clone();
    handle.insert_source(drm_events, move |event, metadata, state| match event {
        DrmEvent::VBlank(crtc) => {
            let mut tty = shared.borrow_mut();
            if let Some(screen) = tty.screens.iter_mut().find(|screen| screen.crtc == crtc) {
                match screen.compositor.frame_submitted() {
                    Ok(Some(feedback)) => presented(&screen.output, feedback, metadata.take()),
                    Ok(None) => {}
                    Err(error) => eprintln!("failed to finish the frame: {error}"),
                }
                screen.waiting = false;
                screen.shows_locked = screen.queued_locked;
            }
            tty.release_sleep(state);
            // For a game with made frames the picture is put together late, so
            // that it is as recent as it can be.
            let wait = tty.screens.iter().find(|screen| screen.crtc == crtc);
            let wait = wait.and_then(|screen| {
                let refresh = frame_time([screen.output.current_mode()?.refresh].into_iter());
                let pace = state
                    .framegen
                    .pace(screen.output.current_location(), refresh);
                (!pace.tearing && pace.ahead < refresh).then(|| refresh - pace.ahead)
            });
            drop(tty);
            match wait {
                Some(wait) => schedule(&shared, &loop_handle, wait),
                None => draw(&shared, &loop_handle, state),
            }
        }
        DrmEvent::Error(error) => eprintln!("video error: {error}"),
    })?;

    // Copied as soon as it arrives: its time counts for the pace, and what makes
    // frames has to start early.
    let (ping, source) = make_ping()?;
    state.framegen.arrival = Some(ping);
    state.framegen.card = tty.borrow().card;
    let shared = tty.clone();
    handle.insert_source(source, move |(), _, state| {
        let mut tty = shared.borrow_mut();
        if tty.active {
            let tty = &mut *tty;
            state.framegen_capture(&mut tty.renderer, &tty.gbm);
        }
    })?;

    let shared = tty.clone();
    let loop_handle = handle.clone();
    handle.insert_source(wake::source()?, move |(), _, _| {
        if wake::changed() {
            shared.borrow_mut().pacing.stir();
        }
        schedule(&shared, &loop_handle, Duration::ZERO);
    })?;

    let shared = tty.clone();
    let loop_handle = handle.clone();
    let udev = udev::UdevBackend::new(&seat_name)?;
    handle.insert_source(udev, move |event, _, state| {
        if let udev::UdevEvent::Changed { .. } = event
            && shared.borrow_mut().rescan(state)
        {
            draw(&shared, &loop_handle, state);
        }
    })?;

    let loop_handle = handle.clone();
    let hardware = Hardware(tty.clone());
    handle.insert_idle(move |state| draw(&tty, &loop_handle, state));
    Ok(hardware)
}

fn open_screen(
    drm: &mut DrmDevice,
    gbm: &GbmDevice<DrmDeviceFd>,
    renderer: &GlesRenderer,
    connector: &connector::Info,
    crtc: crtc::Handle,
    state: &mut Lume,
) -> Result<Option<Screen>, Box<dyn std::error::Error>> {
    let modes = connector.modes().to_vec();
    let name = format!(
        "{}-{}",
        connector.interface().as_str(),
        connector.interface_id()
    );
    let Some(mode) = chosen(&name, &modes) else {
        return Ok(None);
    };
    let cursor_size = drm.cursor_size();
    let surface = drm.create_surface(crtc, mode, &[connector.handle()])?;
    let size = connector.size().unwrap_or((0, 0));
    let output = Output::new(
        name,
        PhysicalProperties {
            size: (size.0 as i32, size.1 as i32).into(),
            subpixel: Subpixel::Unknown,
            make: "Lume".into(),
            model: "Monitor".into(),
        },
    );
    let wayland_mode = Mode::from(mode);
    output.change_current_state(Some(wayland_mode), None, None, Some((0, 0).into()));
    output.set_preferred(wayland_mode);
    let compositor = DrmCompositor::new(
        &output,
        surface,
        None,
        GbmAllocator::new(
            gbm.clone(),
            GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT,
        ),
        GbmFramebufferExporter::new(gbm.clone(), None),
        [Fourcc::Argb8888, Fourcc::Xrgb8888],
        renderer.dmabuf_formats(),
        cursor_size,
        Some(gbm.clone()),
    )?;
    let global = output.create_global::<Lume>(&state.display_handle);
    Ok(Some(Screen {
        connector: connector.handle(),
        global,
        crtc,
        gamma: gamma(drm, crtc),
        tearing: false,
        modes,
        compositor,
        output,
        waiting: false,
        off: false,
        queued_locked: false,
        shows_locked: false,
        called: Instant::now(),
    }))
}

/// The colour temperature to show now, when the night light is on, and the
/// brightness.
fn wanted_tint() -> (Option<usize>, usize) {
    let night = settings::night().then(|| settings::WARMTH.get());
    (night, system::picture_brightness())
}

/// Loads the monitor's calibration, warmed by `tint`. Tells whether the
/// monitor took it.
fn apply_profile(drm: &DrmDevice, screen: &Screen, (night, light): (Option<usize>, usize)) -> bool {
    let name = screen.output.name();
    let path = settings::text(&format!("profile-{name}"));
    let Ok(info) = drm.get_crtc(screen.crtc) else {
        return false;
    };
    let size = info.gamma_length() as usize;
    if size < 2 {
        return false;
    }
    let mut tables = if path.is_empty() {
        color::identity(size)
    } else {
        color::load(&path, size).unwrap_or_else(|error| {
            eprintln!("color profile of {name}: {error}");
            color::identity(size)
        })
    };
    if let Some(kelvin) = night {
        color::warm(&mut tables, kelvin);
    }
    color::dim(&mut tables, light);
    let [red, green, blue] = tables;
    drm.set_gamma(screen.crtc, &red, &green, &blue)
        .inspect_err(|error| eprintln!("failed to set the colors of {name}: {error}"))
        .is_ok()
}

impl Tty {
    fn calibrate(&mut self, state: &mut Lume) {
        self.tint = wanted_tint();
        let mut taken = true;
        for screen in &self.screens {
            taken &= apply_profile(&self.drm, screen, self.tint);
        }
        // Without gamma tables the night light is drawn over the picture.
        state.outputs.night_in_gamma = taken;
    }

    fn rescan(&mut self, state: &mut Lume) -> bool {
        let connected = |handle| {
            self.drm
                .get_connector(handle, true)
                .is_ok_and(|info| info.state() == connector::State::Connected)
        };
        let gone: Vec<connector::Handle> = self
            .screens
            .iter()
            .map(|screen| screen.connector)
            .filter(|&handle| !connected(handle))
            .collect();
        let taken: Vec<(connector::Handle, crtc::Handle)> = self
            .screens
            .iter()
            .map(|screen| (screen.connector, screen.crtc))
            .collect();
        let added = pick(&self.drm, &taken).unwrap_or_else(|error| {
            eprintln!("failed to look for monitors: {error}");
            Vec::new()
        });
        let mut changed = false;
        for (connector, crtc) in added {
            match open_screen(
                &mut self.drm,
                &self.gbm,
                &self.renderer,
                &connector,
                crtc,
                state,
            ) {
                Ok(Some(screen)) => {
                    self.screens.push(screen);
                    changed = true;
                }
                Ok(None) => {}
                Err(error) => eprintln!("failed to start a monitor: {error}"),
            }
        }
        for handle in gone {
            if self.screens.len() > 1
                && let Some(index) = self
                    .screens
                    .iter()
                    .position(|screen| screen.connector == handle)
            {
                let screen = self.screens.remove(index);
                state.space.unmap_output(&screen.output);
                state.display_handle.remove_global::<Lume>(screen.global);
                changed = true;
            }
        }
        if changed {
            arrange(&mut self.screens, state);
            self.calibrate(state);
            state.rescue_windows();
        }
        changed
    }
}

fn configure(device: &mut Device) {
    if device.config_tap_finger_count() > 0 {
        let _ = device.config_tap_set_enabled(settings::TAP.get() == 1);
    }
    if device.config_accel_is_available() {
        let _ = device.config_accel_set_speed(settings::SPEED.get() as f64 / 50.0 - 1.0);
        let profile = [AccelProfile::Adaptive, AccelProfile::Flat][settings::ACCEL.get()];
        let _ = device.config_accel_set_profile(profile);
    }
    if device.config_left_handed_is_available() {
        let _ = device.config_left_handed_set(settings::LEFT_HANDED.get() == 1);
    }
}

impl Lume {
    pub fn apply_devices(&mut self) {
        self.devices.iter_mut().for_each(configure);
    }

    pub fn send_scale(&self) {
        let scale = self.scale();
        for window in self.space.elements() {
            window.with_surfaces(|_, states| {
                with_fractional_scale(states, |fraction| fraction.set_preferred_scale(scale));
            });
        }
    }
}

fn pick(
    drm: &DrmDevice,
    taken: &[(connector::Handle, crtc::Handle)],
) -> Result<Vec<(connector::Info, crtc::Handle)>, Box<dyn std::error::Error>> {
    let resources = drm.resource_handles()?;
    let mut list: Vec<(connector::Info, crtc::Handle)> = Vec::new();
    for handle in resources.connectors() {
        let info = drm.get_connector(*handle, true)?;
        if info.state() != connector::State::Connected
            || taken.iter().any(|(connector, _)| connector == handle)
        {
            continue;
        }
        for encoder in info.encoders() {
            let encoder = drm.get_encoder(*encoder)?;
            let free = resources
                .filter_crtcs(encoder.possible_crtcs())
                .into_iter()
                .find(|crtc| {
                    list.iter().all(|(_, used)| used != crtc)
                        && taken.iter().all(|(_, used)| used != crtc)
                });
            if let Some(crtc) = free {
                list.push((info, crtc));
                break;
            }
        }
    }
    Ok(list)
}

fn draw(tty: &Shared, handle: &LoopHandle<'static, Lume>, state: &mut Lume) {
    let busy = {
        let mut tty = tty.borrow_mut();
        if !tty.active {
            return;
        }
        if std::mem::take(&mut state.outputs.displays_changed) {
            arrange(&mut tty.screens, state);
            tty.calibrate(state);
        } else if tty.tint != wanted_tint() {
            tty.calibrate(state);
        }
        tty.pacing.frame = frame_time(
            tty.screens
                .iter()
                .filter_map(|screen| screen.output.current_mode())
                .map(|mode| mode.refresh),
        );
        let mut frame = tty.pacing.frame;
        for screen in &mut tty.screens {
            let Some(mode) = screen.output.current_mode() else {
                continue;
            };
            let refresh = frame_time([mode.refresh].into_iter());
            let pace = state
                .framegen
                .pace(screen.output.current_location(), refresh);
            screen.compositor.surface().use_async_flips(pace.tearing);
            if screen.tearing && !pace.tearing {
                let (shown, refused) = screen.compositor.surface().async_flips();
                eprintln!("without VSync: {shown} frames shown at once, {refused} refused so far");
            }
            screen.tearing = pace.tearing;
            if pace.tearing {
                // Twice as often as needed: the clock of the frames is not this one.
                frame = frame.min(pace.period / 2);
            }
        }
        tty.pacing.frame = frame;
        tty.pacing.drawn = Instant::now();
        tty.render(state);
        let shown = tty.screens.iter().any(|screen| screen.waiting);
        if let Some(trace) = &mut tty.trace {
            trace.finish(shown);
        }
        tty.release_sleep(state);
        tty.screens.iter().any(|screen| screen.waiting)
    };
    // The page flip draws again by itself.
    if !busy {
        let delay = {
            let tty = tty.borrow();
            if tty.owed {
                tty.pacing.frame
            } else {
                tty.pacing.pause()
            }
        };
        let delay = match state.framegen.next_due() {
            Some(due) => delay.min(due.saturating_duration_since(Instant::now())),
            None => delay,
        };
        schedule(tty, handle, delay);
    }
}

/// Sets the one frame timer, unless it is already due sooner.
fn schedule(tty: &Shared, handle: &LoopHandle<'static, Lume>, delay: Duration) {
    let mut held = tty.borrow_mut();
    let due = (Instant::now() + delay).max(held.pacing.drawn + held.pacing.frame);
    if let Some((token, set)) = held.pacing.timer {
        if set <= due {
            return;
        }
        handle.remove(token);
        held.pacing.timer = None;
    }
    let shared = tty.clone();
    let loop_handle = handle.clone();
    let timer = handle.insert_source(Timer::from_deadline(due), move |_, _, state| {
        shared.borrow_mut().pacing.timer = None;
        draw(&shared, &loop_handle, state);
        TimeoutAction::Drop
    });
    match timer {
        Ok(token) => held.pacing.timer = Some((token, due)),
        Err(error) => eprintln!("failed to schedule the frame: {error}"),
    }
}

impl Tty {
    fn render(&mut self, state: &mut Lume) {
        render::release_textures(&mut self.renderer);
        state.shell.menu.refresh(&mut state.shell.art);
        // Each monitor's page flip draws a frame, but the shell only has to
        // move on once per refresh.
        let now = Instant::now();
        if self.screens.len() < 2 || now.duration_since(self.advanced) >= self.pacing.frame * 3 / 4
        {
            self.advanced = now;
            state.advance();
            self.timed(Step::Advance, now);
        }
        self.drive_framegen(state);
        state.globals.protocols.import_pending(&mut self.renderer);
        if state.blanked {
            self.turn_off();
            state.space.refresh();
            state.popups.cleanup();
            if let Err(error) = state.display_handle.flush_clients() {
                eprintln!("failed to send to clients: {error}");
            }
            return;
        }
        for index in 0..self.screens.len() {
            self.screens[index].off = false;
            if !self.screens[index].waiting {
                self.render_screen(index, state);
            }
        }

        let now = Instant::now();
        let mut due = Vec::new();
        self.owed = false;
        for screen in &mut self.screens {
            let refresh = frame_time(screen.output.current_mode().map(|m| m.refresh).into_iter());
            let place = screen.output.current_location();
            let period = state.framegen.pace(place, refresh).period;
            // A little early, so the jitter of the page flip skips nothing.
            if now.duration_since(screen.called) >= period * 3 / 4 {
                screen.called = now;
                due.push(screen.output.clone());
            } else {
                self.owed = true;
            }
        }
        self.owed |= !send_frames(state, &due);
        state.space.refresh();
        state.popups.cleanup();
        if let Err(error) = state.display_handle.flush_clients() {
            eprintln!("failed to send to clients: {error}");
        }
    }

    fn timed(&mut self, step: Step, since: Instant) {
        if let Some(trace) = &mut self.trace {
            trace.add(step, since);
        }
    }

    /// Frame generation has buffers to make or a frame of the game to copy.
    fn drive_framegen(&mut self, state: &mut Lume) {
        if !state.framegen.busy() && !state.framegen_wanted() {
            return;
        }
        let screens: Vec<_> = self
            .screens
            .iter()
            .filter_map(|screen| {
                let mode = screen.output.current_mode()?;
                let size = screen.output.current_transform().transform_size(mode.size);
                let place = screen.output.current_location();
                Some((place, size, f64::from(mode.refresh) / 1000.0))
            })
            .collect();
        let card = self.card;
        state.framegen_update(&screens, card);
        state.framegen_capture(&mut self.renderer, &self.gbm);
    }

    fn turn_off(&mut self) {
        for screen in self.screens.iter_mut().filter(|screen| !screen.off) {
            if let Err(error) = screen.compositor.clear() {
                eprintln!("failed to turn the monitor off: {error}");
                continue;
            }
            screen.off = true;
            screen.waiting = false;
            screen.shows_locked = false;
        }
    }

    fn release_sleep(&self, state: &mut Lume) {
        if state.outputs.sleep_inhibitor.is_some()
            && self
                .screens
                .iter()
                .all(|screen| screen.off || screen.shows_locked)
        {
            state.outputs.sleep_inhibitor = None;
        }
    }

    fn render_screen(&mut self, index: usize, state: &mut Lume) {
        let output = self.screens[index].output.clone();
        let Some(mode) = output.current_mode() else {
            return;
        };
        let size = output.current_transform().transform_size(mode.size);
        let origin = output.current_location();
        let start = Instant::now();
        let refresh = frame_time([mode.refresh].into_iter());
        state.framegen_choose(origin, refresh);
        let mut elements = self.cursor_elements(state, origin);
        let pointer = elements.len();
        state.capture_screenshot(&mut self.renderer, &self.program, size, origin);
        state.take_shots(&mut self.renderer, &self.program, size, origin, index == 0);
        let scene = state.elements(&mut self.renderer, &self.program, size, origin, index == 0);
        match scene {
            Ok(scene) => elements.extend(scene),
            Err(error) => eprintln!("failed to assemble the frame: {error}"),
        }
        state.feed_casts(&mut self.renderer, &elements, pointer, size, origin);
        if index == 0 {
            let mut pointers = Vec::new();
            for (window, at) in state.pointed_shared_windows() {
                pointers.push((window, self.cursor_elements(state, at)));
            }
            state.feed_window_casts(&mut self.renderer, pointers);
        }
        if let Some(indicator) = state.share_indicator(&mut self.renderer, origin) {
            elements.insert(pointer, indicator);
        }
        if let Some(mark) = state.assistant_mark(&mut self.renderer, origin) {
            elements.insert(pointer, mark);
        }
        self.timed(Step::Scene, start);
        let start = Instant::now();
        let screen = &mut self.screens[index];
        let result = screen.compositor.render_frame(
            &mut self.renderer,
            &elements,
            render::BACKGROUND,
            FrameFlags::DEFAULT,
        );
        if let Some(trace) = &mut self.trace {
            trace.add(Step::Draw, start);
        }
        match result {
            Ok(frame) if !frame.is_empty => {
                let start = Instant::now();
                if frame.needs_sync()
                    && let PrimaryPlaneElement::Swapchain(element) = &frame.primary_element
                    && let Err(error) = element.sync.wait()
                {
                    eprintln!("failed to wait for the frame: {error}");
                }
                drop(frame);
                if let Some(trace) = &mut self.trace {
                    trace.add(Step::Wait, start);
                }
                let feedback = presentation_feedback(state, &output);
                let start = Instant::now();
                let queued = screen.compositor.queue_frame(feedback);
                if let Some(trace) = &mut self.trace {
                    trace.add(Step::Queue, start);
                }
                match queued {
                    Ok(()) => {
                        self.pacing.stir();
                        screen.waiting = true;
                        screen.queued_locked = state.shell.lock.is_some();
                    }
                    Err(error) => eprintln!("failed to display: {error}"),
                }
            }
            Ok(_) => screen.shows_locked = screen.queued_locked && state.shell.lock.is_some(),
            Err(error) => eprintln!("failed to draw: {error}"),
        }
    }

    fn cursor_elements(&mut self, state: &Lume, origin: Point<i32, Logical>) -> Vec<Element> {
        let Some(pointer) = state.seat.get_pointer() else {
            return Vec::new();
        };
        let position = pointer.current_location() - origin.to_f64();
        match &state.pointer_image() {
            CursorImageStatus::Hidden => Vec::new(),
            CursorImageStatus::Named(icon) => {
                let Some((buffer, hotspot)) = self.cursors.get(*icon) else {
                    return Vec::new();
                };
                let location = (position - hotspot.to_f64())
                    .to_physical(state.scale())
                    .to_i32_round::<i32>();
                MemoryRenderBufferRenderElement::from_buffer(
                    &mut self.renderer,
                    location.to_f64(),
                    &buffer.buffer,
                    None,
                    Some(buffer.source()),
                    Some(buffer.size),
                    Kind::Cursor,
                )
                .map(Element::Memory)
                .into_iter()
                .collect()
            }
            CursorImageStatus::Surface(surface) => {
                let hotspot: Point<i32, Logical> = with_states(surface, |states| {
                    states
                        .data_map
                        .get::<CursorImageSurfaceData>()
                        .and_then(|data| data.lock().ok().map(|data| data.hotspot))
                        .unwrap_or_default()
                });
                let location = (position - hotspot.to_f64())
                    .to_physical(state.scale())
                    .to_i32_round::<i32>();
                render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<GlesRenderer>>(
                    &mut self.renderer,
                    surface,
                    location,
                    state.scale(),
                    1.0,
                    Kind::Cursor,
                )
                .into_iter()
                .map(Element::Surface)
                .collect()
            }
        }
    }
}

/// Takes what clients asked to be told about the frame being queued.
fn presentation_feedback(state: &Lume, output: &Output) -> OutputPresentationFeedback {
    let mut feedback = OutputPresentationFeedback::new(output);
    for window in state.space.elements() {
        if !state.space.outputs_for_element(window).contains(output) {
            continue;
        }
        if let Some(surface) = window.wl_surface() {
            take_presentation_feedback_surface_tree(
                &surface,
                &mut feedback,
                |_, _| Some(output.clone()),
                |_, _| FeedbackKind::Vsync,
            );
        }
    }
    feedback
}

fn presented(
    output: &Output,
    mut feedback: OutputPresentationFeedback,
    metadata: Option<DrmEventMetadata>,
) {
    let (Some(metadata), Some(mode)) = (metadata, output.current_mode()) else {
        return;
    };
    let DrmEventTime::Monotonic(time) = metadata.time else {
        return;
    };
    feedback.presented(
        Time::<Monotonic>::from(time),
        Refresh::fixed(Duration::from_secs_f64(1000.0 / mode.refresh.max(1) as f64)),
        metadata.sequence as u64,
        FeedbackKind::Vsync | FeedbackKind::HwClock | FeedbackKind::HwCompletion,
    );
}

/// Frame callbacks, from the monitor each window is on. Windows that cannot be
/// seen get one a second. Returns whether all that were due could be sent.
fn send_frames(state: &mut Lume, due: &[Output]) -> bool {
    let mut sent = true;
    // Asked only when the game would be told, because asking takes its turn.
    let turn = state.space.elements().any(|window| {
        state.framegen.is_on(window)
            && state
                .space
                .outputs_for_element(window)
                .first()
                .is_some_and(|output| due.contains(output))
    });
    let held = turn && !state.framegen.may_draw();
    let time = state.start_time.elapsed();
    let Some(primary) = state.space.outputs().next().cloned() else {
        return sent;
    };
    let locked = state.shell.lock.is_some();
    let mut covered: Vec<Output> = Vec::new();
    // What someone looks at or uses keeps its pace, though the user does not see it.
    let mut shared = state.shared_windows();
    shared.extend(state.assistants.ghosts.windows().cloned());
    shared.extend(state.assistants.shots.windows().cloned());
    for window in shared
        .iter()
        .filter(|window| state.space.element_location(window).is_none())
        .filter(|_| due.contains(&primary))
    {
        window.send_frame(&primary, time, Some(Duration::ZERO), |_, _| {
            Some(primary.clone())
        });
    }
    for window in state.space.elements().rev() {
        let output = state
            .space
            .outputs_for_element(window)
            .into_iter()
            .next()
            .unwrap_or_else(|| primary.clone());
        if !due.contains(&output) {
        } else if held && state.framegen.is_on(window) {
            // The game reached its limit: its turn comes later.
            sent = false;
        } else if locked || (covered.contains(&output) && !shared.contains(window)) {
            window.send_frame(&output, time, Some(HIDDEN), |_, _| None);
        } else {
            window.send_frame(&output, time, Some(Duration::ZERO), |_, _| {
                Some(output.clone())
            });
        }
        if window.toplevel().is_some_and(|toplevel| {
            toplevel
                .current_state()
                .states
                .contains(xdg_toplevel::State::Fullscreen)
        }) {
            covered.push(output);
        }
    }
    if let CursorImageStatus::Surface(surface) = &state.cursor
        && due.contains(&primary)
    {
        send_frames_surface_tree(surface, &primary, time, Some(Duration::ZERO), |_, _| {
            Some(primary.clone())
        });
    }
    sent
}
