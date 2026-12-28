//! Makes frames for Lume while a game runs. Everything stays in the memory of the card, and any
//! failure ends the process: Lume then shows the game's own frames.

use std::io::{ErrorKind, stdin};
use std::os::fd::AsFd;

use rustix::net::RecvFlags;

use crate::gpu::Gpu;
use crate::gpu::share::{Layout, Shared};
use crate::interpolate::Position;
use crate::protocol::{Message, receive, send};
use crate::record::Recorder;

/// Works for the process at the other end of the standard input until it leaves. `card` is the
/// device number, as `major:minor`, of the card where the frames are.
pub fn run(card: Option<&str>) -> Result<(), String> {
    match work(card) {
        Err(Stop::Failed(error)) => Err(error),
        Ok(()) | Err(Stop::Left) => Ok(()),
    }
}

enum Stop {
    /// Lume does not need it any more.
    Left,
    Failed(String),
}

impl From<String> for Stop {
    fn from(error: String) -> Self {
        Self::Failed(error)
    }
}

impl From<&str> for Stop {
    fn from(error: &str) -> Self {
        Self::Failed(error.into())
    }
}

fn work(card: Option<&str>) -> Result<(), Stop> {
    let card = card.map(|card| number(card).ok_or("the card is given as major:minor"));
    let mut gpu = Gpu::on(card.transpose()?)?;
    let modifiers = gpu.modifiers();
    if modifiers.is_empty() {
        return Err("this card cannot share frames".into());
    }
    let input = stdin();
    let socket = input.as_fd();
    let lost = |error: std::io::Error| match error.kind() {
        // It left while a frame was being made.
        ErrorKind::BrokenPipe | ErrorKind::ConnectionReset => Stop::Left,
        _ => Stop::Failed(format!("connection to Lume: {error}")),
    };
    send(socket, &Message::Hello { modifiers }, &[]).map_err(lost)?;

    let mut recorder = Recorder::from_environment();
    let mut shared: Option<Shared> = None;
    while let Some((message, files)) = receive(socket, RecvFlags::empty()).map_err(lost)? {
        match message {
            Message::Setup {
                size,
                scale,
                light,
                modifier,
                inputs,
                planes,
            } => {
                if files.len() != planes.len() || inputs > files.len() {
                    return Err("frames without memory".into());
                }
                if let Some(shared) = shared.take() {
                    gpu.unshare(shared);
                }
                gpu.set_scale(scale);
                gpu.set_light(light)?;
                let mut frames: Vec<_> = files
                    .into_iter()
                    .zip(planes)
                    .map(|(file, plane)| {
                        let layout = Layout {
                            modifier,
                            offset: plane.offset,
                            stride: plane.stride,
                        };
                        (file, layout)
                    })
                    .collect();
                let outputs = frames.split_off(inputs);
                shared = Some(gpu.share(size, frames, outputs)?);
                send(socket, &Message::Accepted, &[]).map_err(lost)?;
            }
            Message::Generate {
                id,
                previous,
                next,
                output,
                at,
                again,
            } => {
                let shared = shared.as_ref().ok_or("no frames were shared")?;
                let at = Position::new(at as f32 / 256.0).ok_or("position outside the interval")?;
                let ready = files.into_iter().next();
                let time = gpu.generate(shared, [previous, next, output], at, again, ready)?;
                let time = time.as_micros() as u64;
                send(socket, &Message::Done { id, time }, &[]).map_err(lost)?;
                if let Some(recorder) = recorder.as_mut().filter(|_| !again) {
                    recorder.add(gpu.read(shared, next)?);
                }
            }
            Message::Tune { scale, light } => {
                gpu.set_scale(scale);
                gpu.set_light(light)?;
                send(socket, &Message::Tuned, &[]).map_err(lost)?;
            }
            _ => return Err("unexpected message".into()),
        }
    }
    if let Some(shared) = shared {
        gpu.unshare(shared);
    }
    Ok(())
}

pub fn number(card: &str) -> Option<(i64, i64)> {
    let (major, minor) = card.split_once(':')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}
