use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use pipewire::{
    self as pw,
    properties::properties,
    spa::{
        self,
        param::{
            ParamType,
            format::{FormatProperties, MediaSubtype, MediaType},
            video::{VideoFormat, VideoInfoRaw},
        },
        pod::{Object, Pod, Property, Value, serialize::PodSerializer},
        utils::{Direction, Fraction, Rectangle, SpaTypes},
    },
    stream::{StreamFlags, StreamRc, StreamState},
};

enum Message {
    Frame(Arc<[u8]>),
    Stop,
}

pub struct Stream(pw::channel::Sender<Message>);

impl Stream {
    pub fn frame(&self, pixels: Arc<[u8]>) {
        let _ = self.0.send(Message::Frame(pixels));
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.0.send(Message::Stop);
    }
}

pub fn start(size: (u32, u32)) -> Option<(Stream, u32)> {
    let (sender, receiver) = pw::channel::channel();
    let (node, ready) = mpsc::channel();
    thread::spawn(move || {
        if let Err(error) = run(size, receiver, node) {
            eprintln!("screen sharing stream: {error}");
        }
    });
    let stream = Stream(sender);
    let node = ready.recv_timeout(Duration::from_secs(5)).ok()?;
    Some((stream, node))
}

struct Frames {
    latest: Option<Arc<[u8]>>,
    swap: bool,
}

fn serialize(object: Object) -> Result<Vec<u8>, pw::Error> {
    PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &Value::Object(object))
        .map(|(cursor, _)| cursor.into_inner())
        .map_err(|_| pw::Error::CreationFailed)
}

fn format((width, height): (u32, u32)) -> Object {
    spa::pod::object!(
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        spa::pod::property!(FormatProperties::MediaType, Id, MediaType::Video),
        spa::pod::property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        spa::pod::property!(
            FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            VideoFormat::BGRx,
            VideoFormat::BGRx,
            VideoFormat::RGBx
        ),
        spa::pod::property!(
            FormatProperties::VideoSize,
            Rectangle,
            Rectangle { width, height }
        ),
        spa::pod::property!(
            FormatProperties::VideoFramerate,
            Fraction,
            Fraction { num: 0, denom: 1 }
        ),
        spa::pod::property!(
            FormatProperties::VideoMaxFramerate,
            Fraction,
            Fraction { num: 30, denom: 1 }
        ),
    )
}

fn buffers((width, height): (u32, u32)) -> Object {
    let number = |key, value: u32| Property::new(key, Value::Int(value as i32));
    Object {
        type_: SpaTypes::ObjectParamBuffers.as_raw(),
        id: ParamType::Buffers.as_raw(),
        properties: vec![
            number(spa::sys::SPA_PARAM_BUFFERS_buffers, 4),
            number(spa::sys::SPA_PARAM_BUFFERS_blocks, 1),
            number(spa::sys::SPA_PARAM_BUFFERS_size, width * height * 4),
            number(spa::sys::SPA_PARAM_BUFFERS_stride, width * 4),
        ],
    }
}

fn copy(from: &[u8], to: &mut [u8], swap: bool) {
    let length = from.len().min(to.len());
    to[..length].copy_from_slice(&from[..length]);
    if swap {
        for pixel in to[..length].as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
    }
}

fn run(
    size: (u32, u32),
    receiver: pw::channel::Receiver<Message>,
    node: mpsc::Sender<u32>,
) -> Result<(), pw::Error> {
    pw::init();
    let main_loop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&main_loop, None)?;
    let core = context.connect_rc(None)?;
    let stream = StreamRc::new(
        core,
        "lume-screencast",
        properties! {
            *pw::keys::MEDIA_CLASS => "Video/Source",
        },
    )?;
    let frames = Rc::new(RefCell::new(Frames {
        latest: None,
        swap: false,
    }));

    let _listener = stream
        .add_local_listener_with_user_data(frames.clone())
        .state_changed(move |stream, _, _, state| {
            if state == StreamState::Paused {
                let _ = node.send(stream.node_id());
            }
            if state == StreamState::Streaming {
                let _ = stream.trigger_process();
            }
        })
        .param_changed(move |stream, frames, id, param| {
            let Some(param) = param else {
                return;
            };
            if id != ParamType::Format.as_raw() {
                return;
            }
            let mut chosen = VideoInfoRaw::default();
            if chosen.parse(param).is_err() {
                return;
            }
            frames.borrow_mut().swap = chosen.format() == VideoFormat::BGRx;
            if let Ok(bytes) = serialize(buffers(size))
                && let Some(pod) = Pod::from_bytes(&bytes)
                && let Err(error) = stream.update_params(&mut [pod])
            {
                eprintln!("screen sharing stream: {error}");
            }
        })
        .process(move |stream, frames| {
            let frames = frames.borrow();
            let Some(pixels) = &frames.latest else {
                return;
            };
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let Some(data) = buffer.datas_mut().first_mut() else {
                return;
            };
            let Some(target) = data.data() else {
                return;
            };
            copy(pixels, target, frames.swap);
            let chunk = data.chunk_mut();
            *chunk.offset_mut() = 0;
            *chunk.stride_mut() = (size.0 * 4) as i32;
            *chunk.size_mut() = size.0 * size.1 * 4;
        })
        .register()?;

    let bytes = serialize(format(size))?;
    let pod = Pod::from_bytes(&bytes).ok_or(pw::Error::CreationFailed)?;
    stream.connect(
        Direction::Output,
        None,
        StreamFlags::DRIVER | StreamFlags::MAP_BUFFERS,
        &mut [pod],
    )?;

    let quit = main_loop.clone();
    let driven = stream.clone();
    let _messages = receiver.attach(main_loop.loop_(), move |message| match message {
        Message::Frame(pixels) => {
            frames.borrow_mut().latest = Some(pixels);
            if driven.state() == StreamState::Streaming {
                let _ = driven.trigger_process();
            }
        }
        Message::Stop => quit.quit(),
    });
    main_loop.run();
    Ok(())
}
