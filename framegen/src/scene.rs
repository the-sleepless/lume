use image::{Rgba, RgbaImage};

use crate::parallel;

const TEXT: [&str; 2] = ["HP 100", "AMMO 24"];
const TEXT_SCALE: i32 = 3;
const TEXT_ORIGIN: (i32, i32) = (32, 32);
/// Position and size of the translucent panel.
const GLASS: (u32, u32, u32, u32) = (16, 16, 220, 90);
const GLYPH_WIDTH: i32 = 5;
const GLYPH_HEIGHT: i32 = 7;

/// Synthetic scenes that can be drawn at any instant, so the generated frame has an exact reference.
#[derive(Debug, Clone, Copy)]
pub enum Scene {
    /// Textured disc crossing a still background: covers and uncovers pixels.
    Object,
    /// Camera turning sideways: everything moves, faster towards the left and right edges.
    Camera,
    /// The turning camera with still text on top.
    Hud,
    /// Textured disc moving slowly in front of the turning camera, as in third-person games.
    Chase,
    /// Thin poles in front of the turning camera, which pass twice as fast as what is behind them.
    Poles,
    /// The turning camera with text on top, while everything gets darker.
    Fade,
    /// The turning camera behind a translucent panel with text.
    Glass,
    /// A character that stays in the middle and moves its limbs, while the camera turns.
    Follow,
    /// A wide wall that passes in front of the turning camera, the other way: hides and shows much of
    /// what is behind it at once.
    Reveal,
    /// The camera jumps to another place half way.
    Cut,
}

impl Scene {
    pub const ALL: [Self; 10] = [
        Self::Object,
        Self::Camera,
        Self::Hud,
        Self::Chase,
        Self::Poles,
        Self::Fade,
        Self::Glass,
        Self::Follow,
        Self::Reveal,
        Self::Cut,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Object => "object",
            Self::Camera => "camera",
            Self::Hud => "hud",
            Self::Chase => "chase",
            Self::Poles => "poles",
            Self::Fade => "fade",
            Self::Glass => "glass",
            Self::Follow => "follow",
            Self::Reveal => "reveal",
            Self::Cut => "cut",
        }
    }

    fn has_text(self) -> bool {
        matches!(self, Self::Hud | Self::Fade | Self::Glass)
    }

    /// Position and size of what the scene is about: the still text, or the character.
    pub fn focus(self, (width, height): (u32, u32)) -> Option<(u32, u32, u32, u32)> {
        match self {
            Self::Glass => Some((GLASS.0, GLASS.1, GLASS.2, GLASS.3)),
            _ if self.has_text() => Some((30, 30, 132, 54)),
            Self::Follow => {
                let side = height / 2;
                Some(((width - side) / 2, (height - side) / 2, side, side))
            }
            _ => None,
        }
    }

    /// Draws the scene at `time`, where 0 is the previous real frame and 1 the next one.
    /// `speed` is in pixels per real frame, measured at the centre of the image for the camera.
    pub fn render(self, (width, height): (u32, u32), speed: f32, time: f32) -> RgbaImage {
        const SAMPLES: [(f32, f32); 4] = [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)];
        let size = (width as f32, height as f32);
        let color = |x: u32, y: u32| {
            let light = if matches!(self, Self::Fade) {
                // As in a fade of a quarter of a second at 30 frames per second.
                1.0 - 0.15 * time
            } else {
                1.0
            };
            if self.has_text()
                && let Some(value) = text(x as i32, y as i32)
            {
                let value = (f32::from(value) * light).round() as u8;
                return Rgba([value, value, value, 255]);
            }
            let panel = matches!(self, Self::Glass)
                && (GLASS.0..GLASS.0 + GLASS.2).contains(&x)
                && (GLASS.1..GLASS.1 + GLASS.3).contains(&y);
            // The panel lets less than half of the scene through.
            let light = if panel { 0.4 } else { light };
            let mut sum = [0.0; 3];
            for (dx, dy) in SAMPLES {
                let color = self.sample((x as f32 + dx, y as f32 + dy), size, speed * time, time);
                for (total, channel) in sum.iter_mut().zip(color) {
                    *total += channel / SAMPLES.len() as f32;
                }
            }
            let [r, g, b] = sum.map(|channel| (channel * light * 255.0).round() as u8);
            Rgba([r, g, b, 255])
        };
        let mut image = RgbaImage::new(width, height);
        parallel::rows(&mut image, width as usize * 4, |y, row| {
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                *pixel = color(x as u32, y as u32).0;
            }
        });
        image
    }

    fn sample(
        self,
        (x, y): (f32, f32),
        (width, height): (f32, f32),
        travel: f32,
        time: f32,
    ) -> [f32; 3] {
        match self {
            Self::Object => {
                // A 3-4-5 direction keeps the motion on whole pixels when the speed is a multiple of 5.
                let dx = x - width * 0.4 - travel * 0.8;
                let dy = y - height * 0.4 - travel * 0.6;
                if dx.hypot(dy) < height / 6.0 {
                    texture(dx + 5000.0, dy + 5000.0)
                } else {
                    texture(x, y)
                }
            }
            _ => {
                // 90 degrees of horizontal view over a cylinder.
                let focal = width / 2.0;
                let (dx, dy) = ((x - focal) / focal, y - height / 2.0);
                let from_disc = x - focal - travel * 0.2;
                if matches!(self, Self::Chase) && from_disc.hypot(dy) < height / 6.0 {
                    return texture(from_disc + 5000.0, dy + 5000.0);
                }
                if matches!(self, Self::Follow)
                    && let Some(color) = character(x - focal, dy, height, time)
                {
                    return color;
                }
                // One every 220 pixels, 12 wide.
                let from_pole = x + travel * 2.0;
                if matches!(self, Self::Poles) && from_pole.rem_euclid(220.0) < 12.0 {
                    return texture(from_pole + 5000.0, dy + 5000.0);
                }
                let from_wall = x - width * 0.4 - travel;
                if matches!(self, Self::Reveal) && (0.0..width / 4.0).contains(&from_wall) {
                    return texture(from_wall + 5000.0, dy + 5000.0);
                }
                if matches!(self, Self::Cut) && time >= 0.5 {
                    // Outdoors: a bright sky over dark ground.
                    let color = texture(focal * dx.atan() + travel + 20_000.0, dy / dx.hypot(1.0));
                    let (least, range) = if dy < 0.0 { (0.7, 0.25) } else { (0.1, 0.3) };
                    return color.map(|channel| least + range * channel);
                }
                texture(focal * dx.atan() + travel, dy / dx.hypot(1.0))
            }
        }
    }
}

/// A body that stays, and two arms and two legs that swing, around the middle of the frame.
fn character(x: f32, y: f32, height: f32, time: f32) -> Option<[f32; 3]> {
    let unit = height / 24.0;
    let (x, y) = (x / unit, y / unit);
    let swing = 0.7 * time;
    let inside = |(x, y): (f32, f32), (wide, high): (f32, f32)| x.abs() < wide && y.abs() < high;
    let look = |x: f32, y: f32, part: f32| {
        let color = texture((x + part) * 11.0 + 9000.0, y * 11.0 + 9000.0);
        Some(color.map(|channel| 0.35 + 0.5 * channel))
    };
    if inside((x, y), (1.5, 2.2)) || x.hypot(y + 3.3) < 1.2 {
        return look(x, y, 0.0);
    }
    for (side, way) in [(-1.0, 1.0), (1.0, -1.0)] {
        // The arms go up and down, and the legs to the sides.
        let arm = (x - side * 2.2, y + 0.4 - way * swing);
        if inside(arm, (0.6, 1.8)) {
            return look(arm.0, arm.1, 20.0);
        }
        let leg = (x - side * 0.8 - way * swing, y - 4.0);
        if inside(leg, (0.6, 1.8)) {
            return look(leg.0, leg.1, 40.0);
        }
    }
    None
}

/// Hard-edged tiles with smooth detail inside.
fn texture(x: f32, y: f32) -> [f32; 3] {
    let tile = ((x / 40.0).floor() as i32, (y / 40.0).floor() as i32);
    let detail = 0.5 * noise(x / 24.0, y / 24.0, 3) + 0.5 * noise(x / 6.0, y / 6.0, 4);
    [0, 1, 2].map(|channel| 0.6 * hash(tile.0, tile.1, channel) + 0.4 * detail)
}

fn noise(x: f32, y: f32, seed: u32) -> f32 {
    let (column, row) = (x.floor(), y.floor());
    let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
    let (tx, ty) = (smooth(x - column), smooth(y - row));
    let at = |dx, dy| hash(column as i32 + dx, row as i32 + dy, seed);
    let top = at(0, 0) + (at(1, 0) - at(0, 0)) * tx;
    let bottom = at(0, 1) + (at(1, 1) - at(0, 1)) * tx;
    top + (bottom - top) * ty
}

/// Repeatable pseudo-random value from 0 to 1.
fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut value = (x as u32).wrapping_mul(0x9E37_79B1)
        ^ (y as u32).wrapping_mul(0x85EB_CA77)
        ^ seed.wrapping_mul(0xC2B2_AE3D);
    value = (value ^ (value >> 15)).wrapping_mul(0x2C1B_3C6D);
    value = (value ^ (value >> 12)).wrapping_mul(0x297A_2D39);
    value ^= value >> 15;
    (value >> 8) as f32 / 0xFF_FFFF as f32
}

/// White text with a black outline; `None` outside it.
fn text(x: i32, y: i32) -> Option<u8> {
    if text_covers(x, y) {
        return Some(255);
    }
    let outline = (-1..=1).any(|dy| (-1..=1).any(|dx| text_covers(x + dx, y + dy)));
    outline.then_some(0)
}

fn text_covers(x: i32, y: i32) -> bool {
    let column = (x - TEXT_ORIGIN.0).div_euclid(TEXT_SCALE);
    let row = (y - TEXT_ORIGIN.1).div_euclid(TEXT_SCALE);
    let (line, row) = (row.div_euclid(9), row.rem_euclid(9));
    let (index, column) = (column.div_euclid(6), column.rem_euclid(6));
    if row >= GLYPH_HEIGHT || column >= GLYPH_WIDTH {
        return false;
    }
    let letter = usize::try_from(line)
        .ok()
        .and_then(|line| TEXT.get(line))
        .zip(usize::try_from(index).ok())
        .and_then(|(line, index)| line.as_bytes().get(index));
    letter.is_some_and(|&letter| glyph(letter)[row as usize] >> (GLYPH_WIDTH - 1 - column) & 1 == 1)
}

fn glyph(letter: u8) -> [u8; GLYPH_HEIGHT as usize] {
    match letter {
        b'0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        b'1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        b'2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        b'4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        b'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        b'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        b'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        b'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        b'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        _ => [0; GLYPH_HEIGHT as usize],
    }
}

/// A white frame and the scene that follows it.
#[cfg(test)]
pub fn flash(size: (u32, u32)) -> (RgbaImage, RgbaImage) {
    (
        RgbaImage::from_pixel(size.0, size.1, image::Rgba([255; 4])),
        Scene::Camera.render(size, 0.0, 0.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u32, u32) = (320, 180);

    #[test]
    fn object_moves_by_the_speed_and_the_background_stays() {
        let first = Scene::Object.render(SIZE, 20.0, 0.0);
        let second = Scene::Object.render(SIZE, 20.0, 1.0);
        for (x, y) in [(128, 72), (120, 60), (140, 80)] {
            assert_eq!(first.get_pixel(x, y), second.get_pixel(x + 16, y + 12));
        }
        assert_ne!(first.get_pixel(128, 72), second.get_pixel(128, 72));
        assert_eq!(first.get_pixel(300, 10), second.get_pixel(300, 10));
    }

    #[test]
    fn camera_moves_the_centre_by_the_speed() {
        let first = Scene::Camera.render(SIZE, 4.0, 0.0);
        let second = Scene::Camera.render(SIZE, 4.0, 1.0);
        let difference = |shift: u32| -> u32 {
            (60..120)
                .flat_map(|y| (156..164).map(move |x| (x, y)))
                .map(|(x, y)| {
                    let a = first.get_pixel(x, y).0[0];
                    u32::from(a.abs_diff(second.get_pixel(x - shift, y).0[0]))
                })
                .sum()
        };
        let best = (0..10).min_by_key(|&shift| difference(shift));
        assert_eq!(best, Some(4));
    }

    #[test]
    fn hud_text_stays_still_over_the_moving_scene() {
        let first = Scene::Hud.render(SIZE, 20.0, 0.0);
        let second = Scene::Hud.render(SIZE, 20.0, 1.0);
        let mut covered = 0;
        for (x, y, pixel) in first.enumerate_pixels() {
            if text(x as i32, y as i32).is_some() {
                assert_eq!(pixel, second.get_pixel(x, y));
                covered += 1;
            }
        }
        assert!(covered > 1000);
        assert_ne!(first, second);
    }
}
