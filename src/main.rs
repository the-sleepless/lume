mod cli;
mod core;
mod crash;
mod i18n;
mod services;
mod shell;
mod state;

use smithay::reexports::{calloop::EventLoop, wayland_server::Display};
use std::process::ExitCode;

use crate::{
    cli::Mode,
    core::{tty, winit},
    services::settings,
    state::Lume,
};

fn main() -> ExitCode {
    let mode = match cli::parse(std::env::args_os().skip(1)) {
        Ok(mode) => mode,
        Err(error) => {
            eprintln!("lume: {error}\n\n{}", cli::HELP);
            return ExitCode::from(2);
        }
    };
    let terminal = match mode {
        Mode::Help => {
            println!("{}", cli::HELP);
            return ExitCode::SUCCESS;
        }
        Mode::Version => {
            println!("lume {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Mode::RestoreAppearance => {
            services::appearance::restore();
            return ExitCode::SUCCESS;
        }
        Mode::Session { terminal } => terminal,
    };
    // Before any thread exists, as each has capabilities of its own.
    if let Err(error) = drop_capabilities() {
        eprintln!("applications may not load their pictures: {error}");
    }
    crash::watch();
    match run(terminal) {
        Ok(()) => ExitCode::SUCCESS,
        // A display manager returns to the login screen on a failed session.
        Err(error) => {
            crash::record(&format!("fatal error: {error}"));
            ExitCode::FAILURE
        }
    }
}

/// The login hands the session a capability to wake the machine, which every
/// application would inherit. Sandboxes then refuse to start (GTK loads its
/// pictures in one) and the portals cannot tell who is calling them. Lume has no
/// use for it.
fn drop_capabilities() -> rustix::io::Result<()> {
    use rustix::thread::{CapabilitySet, CapabilitySets};
    rustix::thread::clear_ambient_capability_set()?;
    let none = CapabilitySets {
        effective: CapabilitySet::empty(),
        permitted: CapabilitySet::empty(),
        inheritable: CapabilitySet::empty(),
    };
    rustix::thread::set_capabilities(None, none)
}

fn run(terminal: Option<String>) -> Result<(), Box<dyn std::error::Error>> {
    settings::load();
    i18n::refresh();
    let mut event_loop: EventLoop<Lume> = EventLoop::try_new()?;
    let mut state = Lume::new(&mut event_loop, Display::new()?)?;
    state.terminal = terminal;

    let nested = services::process::nested();
    let hardware = if nested {
        winit::init(&mut event_loop, &mut state)?;
        None
    } else {
        Some(tty::init(&mut event_loop, &mut state)?)
    };

    state.apply_scale();
    if !nested {
        state.share_environment();
        state.welcome();
        state.introduce();
        state.unlock_wallet();
        state.watch_session();
        state.start_polkit_agent();
    }
    state.start_xwayland();

    let ended = event_loop.run(None, &mut state, |state| {
        let _ = state.display_handle.flush_clients();
    });
    if let Some(hardware) = hardware {
        hardware.release();
    }
    state.withdraw_environment();
    ended?;
    Ok(())
}
