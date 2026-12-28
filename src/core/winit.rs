use std::{cell::RefCell, rc::Rc, time::Duration};

use smithay::{
    backend::{
        renderer::{damage::OutputDamageTracker, gles::GlesRenderer},
        winit::{self, WinitEvent},
    },
    input::pointer::CursorImageStatus,
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::calloop::{
        EventLoop,
        timer::{TimeoutAction, Timer},
    },
    utils::{Rectangle, Transform},
};

use crate::{
    core::{
        pacing::{FRAME, Pacing},
        render, wake,
    },
    state::Lume,
};

pub fn init(
    event_loop: &mut EventLoop<Lume>,
    state: &mut Lume,
) -> Result<(), Box<dyn std::error::Error>> {
    let (mut backend, winit) = winit::init::<GlesRenderer>()?;

    let mode = Mode {
        size: backend.window_size(),
        refresh: 60_000,
    };
    let output = Output::new(
        "winit".to_string(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: "Lume".into(),
            model: "Winit".into(),
        },
    );
    output.create_global::<Lume>(&state.display_handle);
    output.change_current_state(
        Some(mode),
        Some(Transform::Flipped180),
        None,
        Some((0, 0).into()),
    );
    output.set_preferred(mode);
    state.space.map_output(&output, (0, 0));

    let program = render::programs(backend.renderer())?;
    state
        .globals
        .protocols
        .enable_dmabuf(&state.display_handle, backend.renderer(), None);
    let mut damage_tracker = OutputDamageTracker::from_output(&output);
    // Tells whether the scene changed. The other tracker cannot when the age of
    // the window's buffer is unknown, as it then repaints everything.
    let mut changes = OutputDamageTracker::from_output(&output);

    let backend = Rc::new(RefCell::new(backend));
    let pacing = Rc::new(RefCell::new(Pacing::new()));
    let pacing_handle = pacing.clone();
    let (woken, stirred) = (backend.clone(), pacing.clone());
    event_loop
        .handle()
        .insert_source(wake::source()?, move |(), _, _| {
            if wake::changed() {
                stirred.borrow_mut().stir();
            }
            woken.borrow().window().request_redraw();
        })?;

    event_loop
        .handle()
        .insert_source(winit, move |event, _, state| match event {
            WinitEvent::Resized { size, .. } => {
                output.change_current_state(
                    Some(Mode {
                        size,
                        refresh: 60_000,
                    }),
                    None,
                    None,
                    None,
                );
                state.refit_maximized();
            }
            WinitEvent::Input(event) => {
                state.user_acted(&event);
                state.process_input_event(event);
            }
            WinitEvent::Redraw => {
                let shared = backend.clone();
                let mut backend = backend.borrow_mut();
                let age = backend.buffer_age().unwrap_or(0);
                let changed;
                let damage = Rectangle::from_size(backend.window_size());
                {
                    let (renderer, mut framebuffer) = match backend.bind() {
                        Ok(bound) => bound,
                        Err(error) => {
                            eprintln!("failed to prepare the frame: {error}");
                            state.loop_signal.stop();
                            return;
                        }
                    };
                    let size = output.current_mode().map_or((1, 1).into(), |m| m.size);
                    state.shell.menu.refresh(&mut state.shell.art);
                    state.advance();
                    state.globals.protocols.import_pending(renderer);
                    crate::core::render::release_textures(renderer);
                    state.capture_screenshot(renderer, &program, size, Default::default());
                    let elements =
                        match state.elements(renderer, &program, size, Default::default(), true) {
                            Ok(elements) => elements,
                            Err(error) => {
                                eprintln!("failed to assemble the frame: {error}");
                                Vec::new()
                            }
                        };
                    changed = changes
                        .damage_output(1, &elements)
                        .map_or(true, |(damage, _)| damage.is_some());
                    if !changed {
                    } else if let Err(error) = damage_tracker.render_output(
                        renderer,
                        &mut framebuffer,
                        age,
                        &elements,
                        render::BACKGROUND,
                    ) {
                        eprintln!("failed to draw: {error}");
                    }
                }
                if changed {
                    pacing.borrow_mut().stir();
                    if let Err(error) = backend.submit(Some(&[damage])) {
                        eprintln!("failed to display: {error}");
                    }
                }

                for window in state.space.elements() {
                    window.send_frame(
                        &output,
                        state.start_time.elapsed(),
                        Some(Duration::ZERO),
                        |_, _| Some(output.clone()),
                    );
                }
                state.space.refresh();
                state.popups.cleanup();
                if let Err(error) = state.display_handle.flush_clients() {
                    eprintln!("failed to send to clients: {error}");
                }
                let window = backend.window();
                match state.pointer_image() {
                    CursorImageStatus::Hidden => window.set_cursor_visible(false),
                    CursorImageStatus::Named(icon) => {
                        window.set_cursor_visible(true);
                        window.set_cursor(icon);
                    }
                    CursorImageStatus::Surface(_) => window.set_cursor_visible(true),
                }
                let mut pacing = pacing.borrow_mut();
                let delay = pacing.pause();
                if delay == FRAME {
                    window.request_redraw();
                } else if pacing.timer.is_none() {
                    let (again, held) = (shared.clone(), pacing_handle.clone());
                    let timer =
                        state
                            .handle
                            .insert_source(Timer::from_duration(delay), move |_, _, _| {
                                held.borrow_mut().timer = None;
                                again.borrow().window().request_redraw();
                                TimeoutAction::Drop
                            });
                    match timer {
                        Ok(token) => pacing.timer = Some((token, pacing.drawn + delay)),
                        Err(error) => eprintln!("failed to schedule the frame: {error}"),
                    }
                }
            }
            WinitEvent::CloseRequested => state.loop_signal.stop(),
            _ => {}
        })?;

    Ok(())
}
