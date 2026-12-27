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

fn run(terminal: Option<String>) -> Result<(), Box<dyn std::error::Error>> {
    settings::load();
    i18n::refresh();
    let mut event_loop: EventLoop<Lume> = EventLoop::try_new()?;
    let mut state = Lume::new(&mut event_loop, Display::new()?)?;
    state.terminal = terminal;

    let nested = ["WAYLAND_DISPLAY", "DISPLAY"]
        .iter()
        .any(|name| std::env::var_os(name).is_some());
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
