use std::{collections::HashMap, fs, time::Instant};

use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    input::pointer::CursorIcon,
    utils::{Logical, Point, Transform},
};
use std::path::PathBuf;

use crate::{
    services::settings,
    shell::theme::{self, Sprite},
};

const THEMES: [&str; 2] = ["breeze_cursors", "Adwaita"];
const IMAGE: u32 = 0xfffd_0002;
/// Limits on what a cursor file of the user's can make us load.
const TABLE: usize = 1024;
const FRAMES: usize = 64;
const ARROW: [&str; 19] = [
    "#           ",
    "##          ",
    "#.#         ",
    "#..#        ",
    "#...#       ",
    "#....#      ",
    "#.....#     ",
    "#......#    ",
    "#.......#   ",
    "#........#  ",
    "#.........# ",
    "#......#####",
    "#...#..#    ",
    "#..# #..#   ",
    "#.#  #..#   ",
    "##    #..#  ",
    "#     #..#  ",
    "       #..# ",
    "       ###  ",
];

type Image = (Sprite, Point<i32, Logical>);
/// An image and how many milliseconds it stays; still pointers have one.
type Frames = Vec<(Image, u32)>;

#[derive(Default)]
pub struct Cursors {
    loaded: HashMap<&'static str, Option<Frames>>,
    look: (String, usize, u32),
    /// The icon shown and since when, so animations start from their first frame.
    shown: Option<(CursorIcon, Instant)>,
}

impl Cursors {
    pub fn get(&mut self, icon: CursorIcon) -> Option<Image> {
        let look = (
            settings::text(settings::CURSOR_THEME),
            settings::CURSOR_SIZE.get(),
            (theme::density() * 100.0).round() as u32,
        );
        if look != self.look {
            self.look = look;
            self.loaded.clear();
        }
        let since = match self.shown {
            Some((shown, since)) if shown == icon => since,
            _ => {
                let now = Instant::now();
                self.shown = Some((icon, now));
                now
            }
        };
        self.load(icon.name())
            .or_else(|| self.load(CursorIcon::Default.name()))
            .map(|frames| frame_at(&frames, since.elapsed().as_millis()))
            .or_else(|| Some(self.arrow()))
    }

    fn arrow(&mut self) -> Image {
        let (size, density) = (self.look.1, self.look.2 as f64 / 100.0);
        let frames = self.loaded.entry("built-in").or_insert_with(|| {
            let (pixels, (width, height)) = arrow_pixels((size as f64 * density) as usize);
            let buffer = MemoryRenderBuffer::from_slice(
                &pixels,
                Fourcc::Argb8888,
                (width, height),
                1,
                Transform::Normal,
                None,
            );
            let image = (
                sprite(buffer, (width, height), density),
                Point::from((0, 0)),
            );
            Some(vec![(image, 0)])
        });
        frames
            .as_ref()
            .map_or_else(Default::default, |frames| frames[0].0.clone())
    }

    fn load(&mut self, name: &'static str) -> Option<Frames> {
        let (chosen, size, density) = self.look.clone();
        let density = density as f64 / 100.0;
        self.loaded
            .entry(name)
            .or_insert_with(|| {
                std::iter::once(chosen.as_str())
                    .filter(|theme| !theme.is_empty())
                    .chain(THEMES)
                    .find_map(|theme| {
                        let data = icon_directories().iter().find_map(|root| {
                            fs::read(root.join(theme).join("cursors").join(name)).ok()
                        })?;
                        parse(&data, size as u32, density)
                    })
            })
            .clone()
    }
}

fn frame_at(frames: &Frames, elapsed: u128) -> Image {
    let total: u128 = frames.iter().map(|(_, delay)| u128::from(*delay)).sum();
    let mut rest = elapsed.checked_rem(total).unwrap_or(0);
    for (image, delay) in frames {
        match rest.checked_sub(u128::from(*delay)) {
            Some(left) => rest = left,
            None => return image.clone(),
        }
    }
    frames[0].0.clone()
}

/// Where cursor themes live, the user's before the system's.
fn icon_directories() -> [PathBuf; 3] {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    [
        home.join(".local/share/icons"),
        home.join(".icons"),
        PathBuf::from("/usr/share/icons"),
    ]
}

fn arrow_pixels(size: usize) -> (Vec<u8>, (i32, i32)) {
    let scale = (size / 24).max(1);
    let (width, height) = (ARROW[0].len() * scale, ARROW.len() * scale);
    let pixels = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x / scale, y / scale)))
        .flat_map(|(x, y)| match ARROW[y].as_bytes()[x] {
            b'#' => [0, 0, 0, 255],
            b'.' => [255, 255, 255, 255],
            _ => [0; 4],
        })
        .collect();
    (pixels, (width as i32, height as i32))
}

fn word(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        data.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn sprite(buffer: MemoryRenderBuffer, (width, height): (i32, i32), density: f64) -> Sprite {
    let logical = |value: i32| (value as f64 / density).round() as i32;
    Sprite {
        buffer,
        size: (logical(width), logical(height)).into(),
        pixels: (width, height),
    }
}

/// Picks the images closest to `size` logical pixels on a screen of `density`.
fn parse(data: &[u8], size: u32, density: f64) -> Option<Frames> {
    let wanted = (size as f64 * density).round() as u32;
    if data.get(..4)? != b"Xcur" {
        return None;
    }
    let header = word(data, 4)? as usize;
    let count = word(data, 12)? as usize;
    let images: Vec<(u32, usize)> = (0..count.min(TABLE))
        .filter_map(|index| {
            let entry = header + index * 12;
            (word(data, entry)? == IMAGE)
                .then(|| Some((word(data, entry + 4)?, word(data, entry + 8)? as usize)))?
        })
        .collect();
    let nominal = images
        .iter()
        .map(|(size, _)| *size)
        .min_by_key(|size| size.abs_diff(wanted))?;
    let frames: Frames = images
        .into_iter()
        .filter(|(size, _)| *size == nominal)
        .take(FRAMES)
        .filter_map(|(_, chunk)| Some((image(data, chunk, density)?, word(data, chunk + 32)?)))
        .collect();
    (!frames.is_empty()).then_some(frames)
}

fn image(data: &[u8], chunk: usize, density: f64) -> Option<Image> {
    let width = word(data, chunk + 16)?;
    let height = word(data, chunk + 20)?;
    if width == 0 || height == 0 || width > 256 || height > 256 {
        return None;
    }
    let hotspot = (
        word(data, chunk + 24)? as i32,
        word(data, chunk + 28)? as i32,
    );
    let pixels = data.get(chunk + 36..chunk + 36 + (width * height * 4) as usize)?;
    let buffer = MemoryRenderBuffer::from_slice(
        pixels,
        Fourcc::Argb8888,
        (width as i32, height as i32),
        1,
        Transform::Normal,
        None,
    );
    let logical = |value: i32| (value as f64 / density).round() as i32;
    let hotspot = (logical(hotspot.0), logical(hotspot.1));
    Some((
        sprite(buffer, (width as i32, height as i32), density),
        hotspot.into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cursor file with one 1×1 image for each delay.
    fn cursor_file(delays: &[u32]) -> Vec<u8> {
        let mut words = vec![0, 16, 0x1_0000, delays.len() as u32];
        let first = 16 + delays.len() * 12;
        for index in 0..delays.len() {
            words.extend([IMAGE, 24, (first + index * 40) as u32]);
        }
        for &delay in delays {
            words.extend([36, IMAGE, 24, 1, 1, 1, 0, 0, delay, u32::MAX]);
        }
        let mut data: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        data[..4].copy_from_slice(b"Xcur");
        data
    }

    #[test]
    fn every_frame_of_an_animated_cursor_is_read() {
        let frames = parse(&cursor_file(&[30, 50]), 24, 1.0).expect("a valid file");
        let delays: Vec<u32> = frames.iter().map(|(_, delay)| *delay).collect();
        assert_eq!(delays, [30, 50]);
        assert!(parse(&cursor_file(&[]), 24, 1.0).is_none());
    }

    #[test]
    fn the_built_in_arrow_scales_with_the_cursor_size() {
        for (size, scale) in [(16, 1), (24, 1), (48, 2), (64, 2)] {
            let (pixels, (width, height)) = arrow_pixels(size);
            assert_eq!((width, height), (12 * scale, 19 * scale));
            assert_eq!(pixels.len(), (width * height * 4) as usize);
            assert_eq!(pixels[3], 255);
        }
    }
}
