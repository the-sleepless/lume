use std::{collections::HashMap, fs, sync::mpsc, thread, time::SystemTime};

use crate::core::wake::wake;
use crate::shell::theme::Sprite;

use crate::{
    services::settings,
    shell::{paper, theme::Canvas},
};

const FLAT: [[u8; 3]; 4] = [[12, 24, 34], [18, 36, 49], [22, 45, 59], [28, 56, 70]];

#[derive(Clone, PartialEq)]
struct Source {
    picture: String,
    changed: Option<SystemTime>,
    style: usize,
    /// The default look shows the drawn ones in greys.
    grey: bool,
}

impl Source {
    fn current() -> Self {
        let chosen = settings::text(settings::PICTURE);
        Self {
            changed: fs::metadata(&chosen).and_then(|data| data.modified()).ok(),
            picture: chosen,
            style: settings::wallpaper_style(),
            grey: settings::beacon(),
        }
    }

    fn paint(&self, (width, height): (i32, i32)) -> Canvas {
        picture(width, height, &self.picture)
            .unwrap_or_else(|| draw(width, height, self.style, self.grey))
    }
}

pub struct Wallpapers {
    wanted: Source,
    ready: HashMap<(i32, i32), (Source, Sprite)>,
    pending: HashMap<(i32, i32), (Source, mpsc::Receiver<Canvas>)>,
    cards: HashMap<(u32, u32), (Source, Card)>,
}

enum Card {
    Pending(mpsc::Receiver<Option<Vec<u8>>>),
    Ready(Option<Vec<u8>>),
}

impl Wallpapers {
    pub fn new() -> Self {
        Self {
            wanted: Source::current(),
            ready: HashMap::new(),
            pending: HashMap::new(),
            cards: HashMap::new(),
        }
    }

    pub fn follow(&mut self) {
        self.wanted = Source::current();
    }

    /// The wallpaper's pixels at a small size, decoded in a thread: `None`
    /// until they are ready.
    pub fn card(&mut self, size: (u32, u32)) -> Option<&[u8]> {
        if self
            .cards
            .get(&size)
            .is_none_or(|(source, _)| *source != self.wanted)
        {
            let (sender, receiver) = mpsc::channel();
            thread::spawn(move || {
                let _ = sender.send(current(size));
                wake();
            });
            self.cards
                .insert(size, (self.wanted.clone(), Card::Pending(receiver)));
        }
        let (_, card) = self.cards.get_mut(&size)?;
        if let Card::Pending(receiver) = card
            && let Ok(pixels) = receiver.try_recv()
        {
            *card = Card::Ready(pixels);
        }
        match card {
            Card::Ready(pixels) => pixels.as_deref(),
            Card::Pending(_) => None,
        }
    }

    pub fn get(&mut self, size: (i32, i32)) -> Option<Sprite> {
        if let Some((source, receiver)) = self.pending.get(&size)
            && let Ok(canvas) = receiver.try_recv()
        {
            self.ready
                .insert(size, (source.clone(), canvas.into_buffer()));
            self.pending.remove(&size);
        }
        let wanted = &self.wanted;
        if self
            .ready
            .get(&size)
            .is_none_or(|(source, _)| source != wanted)
            && self
                .pending
                .get(&size)
                .is_none_or(|(source, _)| source != wanted)
        {
            let source = wanted.clone();
            let (sender, receiver) = mpsc::channel();
            let job = source.clone();
            thread::spawn(move || {
                let _ = sender.send(job.paint(size));
                wake();
            });
            self.pending.insert(size, (source, receiver));
        }
        self.ready
            .get(&size)
            .or_else(|| self.ready.values().next())
            .map(|(_, buffer)| buffer.clone())
    }

    /// Whether everything asked for has been painted.
    pub fn settled(&self) -> bool {
        !self.ready.is_empty() && self.pending.is_empty()
    }
}

pub const THUMBNAIL: (u32, u32) = (212, 119);

const DRAWN: &str = "style:";
const RENDER: (i32, i32) = (848, 476);

const GREY: &str = ":grey";

pub fn drawn(style: usize, grey: bool) -> String {
    format!("{DRAWN}{style}{}", if grey { GREY } else { "" })
}

pub fn thumbnail(path: &str) -> Option<Vec<u8>> {
    sized(path, THUMBNAIL)
}

pub fn current(size: (u32, u32)) -> Option<Vec<u8>> {
    let picture = settings::text(settings::PICTURE);
    if !picture.is_empty()
        && let Some(pixels) = sized(&picture, size)
    {
        return Some(pixels);
    }
    sized(
        &drawn(settings::wallpaper_style(), settings::beacon()),
        size,
    )
}

fn sized(path: &str, (to_width, to_height): (u32, u32)) -> Option<Vec<u8>> {
    let decoded = match path.strip_prefix(DRAWN) {
        Some(style) => {
            let (style, grey) = match style.strip_suffix(GREY) {
                Some(style) => (style, true),
                None => (style, false),
            };
            let style = style.parse::<usize>().ok()?.min(2);
            let canvas = draw(RENDER.0, RENDER.1, style, grey);
            let (width, height) = (RENDER.0 as u32, RENDER.1 as u32);
            image::RgbaImage::from_raw(width, height, canvas.into_pixels())?.into()
        }
        None => decode(path)?,
    };
    let mut pixels = decoded
        .resize_to_fill(to_width, to_height, image::imageops::FilterType::Triangle)
        .to_rgba8()
        .into_raw();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
    Some(pixels)
}

fn decode(path: &str) -> Option<image::DynamicImage> {
    image::ImageReader::open(path)
        .and_then(image::ImageReader::with_guessed_format)
        .map_err(image::ImageError::from)
        .and_then(image::ImageReader::decode)
        .map_err(|error| eprintln!("wallpaper {path}: {error}"))
        .ok()
}

fn picture(width: i32, height: i32, path: &str) -> Option<Canvas> {
    if path.is_empty() {
        return None;
    }
    let decoded = decode(path)?;
    let filled = decoded
        .resize_to_fill(
            width as u32,
            height as u32,
            image::imageops::FilterType::Triangle,
        )
        .to_rgba8();
    let mut canvas = Canvas::plain(width, height);
    for (x, y, pixel) in filled.enumerate_pixels() {
        let [r, g, b, _] = pixel.0;
        canvas.blend(x as i32, y as i32, [r, g, b, 255], 1.0);
    }
    Some(canvas)
}

pub fn draw(width: i32, height: i32, style: usize, grey: bool) -> Canvas {
    let mut canvas = painted(width, height, style);
    if grey {
        canvas.grey();
    }
    canvas
}

fn painted(width: i32, height: i32, style: usize) -> Canvas {
    if style < 2 {
        return paper::paint(width, height, style == 1);
    }
    let mut canvas = Canvas::plain(width, height);
    let h = height as f32;

    for y in 0..height {
        let position = y as f32 / h * 3.0;
        let index = (position as usize).min(2);
        let amount = position - index as f32;
        let color: [u8; 3] = std::array::from_fn(|i| {
            let (from, to) = (FLAT[index][i] as f32, FLAT[index + 1][i] as f32);
            (from + (to - from) * amount) as u8
        });
        for x in 0..width {
            canvas.blend(x, y, [color[0], color[1], color[2], 255], 1.0);
        }
    }

    canvas
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(wallpapers: &mut Wallpapers, size: (i32, i32), style: usize) {
        for _ in 0..500 {
            wallpapers.get(size);
            if wallpapers
                .ready
                .get(&size)
                .is_some_and(|(source, _)| source.style == style)
            {
                return;
            }
            thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the wallpaper was not painted");
    }

    #[test]
    fn the_old_wallpaper_stays_until_the_new_one_is_painted() {
        let style = |style| Source {
            picture: String::new(),
            changed: None,
            style,
            grey: false,
        };
        let mut wallpapers = Wallpapers {
            wanted: style(2),
            ready: HashMap::new(),
            pending: HashMap::new(),
            cards: HashMap::new(),
        };
        assert!(wallpapers.get((64, 36)).is_none());
        wait(&mut wallpapers, (64, 36), 2);
        wallpapers.wanted = style(0);
        assert!(wallpapers.get((64, 36)).is_some());
        assert_eq!(wallpapers.pending.len(), 1);
        wait(&mut wallpapers, (64, 36), 0);
        assert!(wallpapers.pending.is_empty());
    }
}
