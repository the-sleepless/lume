//! What Lume and the generator tell each other, over a socket that keeps the limits of each
//! message. Lume compiles this same file, so both sides always agree.

use std::io::{IoSlice, IoSliceMut};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags, recvmsg, sendmsg,
};

pub const VERSION: u64 = 4;
/// The real and the generated frames of a session with the longest queue.
const MOST_FILES: usize = 24;
const MOST_WORDS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane {
    pub offset: u64,
    pub stride: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// Generator: ready to work, and the layouts of memory it can share.
    Hello { modifiers: Vec<u64> },
    /// Lume: the size of the frames, the scale in hundredths, and the memory of the frames, with
    /// one file for each. The first `inputs` are for real frames.
    Setup {
        size: (u32, u32),
        scale: u32,
        /// The lighter search.
        light: bool,
        modifier: u64,
        inputs: usize,
        planes: Vec<Plane>,
    },
    /// Generator: the memory was accepted.
    Accepted,
    /// Lume: make a frame between two others, `at` 1/256 of the way. The file, if there is one,
    /// is a fence that says when the frames are complete.
    Generate {
        id: u64,
        previous: usize,
        next: usize,
        output: usize,
        at: u32,
        /// Between the same two frames as the one before, so their motion is known.
        again: bool,
    },
    /// Lume: other settings, for the same memory.
    Tune { scale: u32, light: bool },
    /// Generator: the settings of `Tune` are in use.
    Tuned,
    /// Generator: the frame is complete, after this many microseconds of work.
    Done { id: u64, time: u64 },
}

impl Message {
    fn words(&self) -> Vec<u64> {
        match self {
            Self::Hello { modifiers } => {
                [1, VERSION].into_iter().chain(modifiers.clone()).collect()
            }
            Self::Setup {
                size,
                scale,
                light,
                modifier,
                inputs,
                planes,
            } => [
                2,
                u64::from(size.0),
                u64::from(size.1),
                u64::from(*scale),
                u64::from(*light),
                *modifier,
                *inputs as u64,
            ]
            .into_iter()
            .chain(planes.iter().flat_map(|plane| [plane.offset, plane.stride]))
            .collect(),
            Self::Accepted => vec![3],
            Self::Generate {
                id,
                previous,
                next,
                output,
                at,
                again,
            } => vec![
                4,
                *id,
                *previous as u64,
                *next as u64,
                *output as u64,
                u64::from(*at),
                u64::from(*again),
            ],
            Self::Tune { scale, light } => vec![6, u64::from(*scale), u64::from(*light)],
            Self::Tuned => vec![7],
            Self::Done { id, time } => vec![5, *id, *time],
        }
    }

    fn read(words: &[u64]) -> Option<Self> {
        let small = |value: u64| u32::try_from(value).ok();
        Some(match *words {
            [1, VERSION, ref modifiers @ ..] => Self::Hello {
                modifiers: modifiers.to_vec(),
            },
            [
                2,
                width,
                height,
                scale,
                light,
                modifier,
                inputs,
                ref planes @ ..,
            ] => Self::Setup {
                size: (small(width)?, small(height)?),
                scale: small(scale)?,
                light: light != 0,
                modifier,
                inputs: small(inputs)? as usize,
                planes: planes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|plane| Plane {
                        offset: plane[0],
                        stride: plane[1],
                    })
                    .collect(),
            },
            [3] => Self::Accepted,
            [4, id, previous, next, output, at, again] => Self::Generate {
                id,
                previous: small(previous)? as usize,
                next: small(next)? as usize,
                output: small(output)? as usize,
                at: small(at)?,
                again: again != 0,
            },
            [5, id, time] => Self::Done { id, time },
            [6, scale, light] => Self::Tune {
                scale: small(scale)?,
                light: light != 0,
            },
            [7] => Self::Tuned,
            _ => return None,
        })
    }
}

pub fn send(socket: impl AsFd, message: &Message, files: &[BorrowedFd<'_>]) -> std::io::Result<()> {
    if files.len() > MOST_FILES {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let mut words = message.words();
    words.truncate(MOST_WORDS);
    let bytes: Vec<u8> = words.into_iter().flat_map(u64::to_le_bytes).collect();
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(MOST_FILES))];
    let mut control = SendAncillaryBuffer::new(&mut space);
    if !files.is_empty() && !control.push(SendAncillaryMessage::ScmRights(files)) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    sendmsg(
        socket,
        &[IoSlice::new(&bytes)],
        &mut control,
        SendFlags::NOSIGNAL,
    )?;
    Ok(())
}

/// The next message, or nothing once the other side has left.
pub fn receive(
    socket: impl AsFd,
    flags: RecvFlags,
) -> std::io::Result<Option<(Message, Vec<OwnedFd>)>> {
    let mut bytes = [0; MOST_WORDS * 8];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(MOST_FILES))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    let received = recvmsg(
        socket,
        &mut [IoSliceMut::new(&mut bytes)],
        &mut control,
        flags | RecvFlags::CMSG_CLOEXEC,
    )?;
    let files = control
        .drain()
        .filter_map(|message| match message {
            RecvAncillaryMessage::ScmRights(files) => Some(files),
            _ => None,
        })
        .flatten()
        .collect();
    if received.bytes == 0 {
        return Ok(None);
    }
    let words: Vec<u64> = bytes[..received.bytes]
        .as_chunks::<8>()
        .0
        .iter()
        .map(|word| u64::from_le_bytes(*word))
        .collect();
    let message = Message::read(&words).ok_or(std::io::ErrorKind::InvalidData)?;
    Ok(Some((message, files)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::net::{AddressFamily, SocketFlags, SocketType, socketpair};

    #[test]
    fn messages_arrive_whole_and_with_their_files() {
        let (a, b) = socketpair(
            AddressFamily::UNIX,
            SocketType::SEQPACKET,
            SocketFlags::CLOEXEC,
            None,
        )
        .unwrap();
        let plane = |offset| Plane { offset, stride: 64 };
        let messages = [
            Message::Hello {
                modifiers: vec![0, 7],
            },
            Message::Setup {
                size: (16, 9),
                scale: 150,
                light: true,
                modifier: 7,
                inputs: 1,
                planes: vec![plane(0), plane(4)],
            },
            Message::Accepted,
            Message::Generate {
                id: 9,
                previous: 1,
                next: 2,
                output: 0,
                at: 128,
                again: true,
            },
            Message::Tune {
                scale: 75,
                light: false,
            },
            Message::Tuned,
            Message::Done { id: 9, time: 5 },
        ];
        for message in &messages {
            send(&a, message, &[a.as_fd()]).unwrap();
        }
        for message in &messages {
            let (received, files) = receive(&b, RecvFlags::empty()).unwrap().unwrap();
            assert_eq!(&received, message);
            assert_eq!(files.len(), 1);
        }
        drop(a);
        assert!(receive(&b, RecvFlags::empty()).unwrap().is_none());
    }

    #[test]
    fn nonsense_is_refused() {
        assert!(Message::read(&[]).is_none());
        assert!(Message::read(&[1, VERSION + 1]).is_none());
        assert!(Message::read(&[4, 1, u64::MAX, 0, 0, 0, 0]).is_none());
    }
}
