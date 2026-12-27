//! The drawn wallpapers: a lighthouse on a headland, at night or at dawn.

use crate::shell::theme::Canvas;

type Color = [f32; 3];

/// What changes between night and dawn.
struct Hour {
    sky: [u32; 5],
    cloud: (u32, f32),
    sea: [u32; 3],
    ripple: (u32, f32),
    trough: u32,
    far: (u32, f32),
    mid: u32,
    near: (u32, f32),
    tower: (u32, u32),
    beam: f32,
    stars: usize,
    rim: f32,
    lamp: f32,
    path: f32,
}

const NIGHT: Hour = Hour {
    sky: [0x06121B, 0x0B2230, 0x123645, 0x1E4F60, 0x2C6373],
    cloud: (0x2A5767, 0.20),
    sea: [0x1D4B5B, 0x0E2B38, 0x06141C],
    ripple: (0x2E6677, 0.16),
    trough: 0x030B10,
    far: (0x17404F, 0.75),
    mid: 0x0D2A36,
    near: (0x040D13, 0.72),
    tower: (0x071219, 0x24363C),
    beam: 1.0,
    stars: 520,
    rim: 0.35,
    lamp: 0.85,
    path: 0.85,
};

const DAWN: Hour = Hour {
    sky: [0x6FA0B4, 0x9DC0CB, 0xCFD9D3, 0xF2D9B4, 0xF7C98C],
    cloud: (0xFFF0D8, 0.42),
    sea: [0xC9BFA4, 0x6E98A4, 0x3F7386],
    ripple: (0xF6E6C6, 0.32),
    trough: 0x2F6173,
    far: (0xA9BDBB, 0.6),
    mid: 0x5F8893,
    near: (0x1D4353, 0.50),
    tower: (0x24505F, 0x6F95A0),
    beam: 0.55,
    stars: 0,
    rim: 0.18,
    lamp: 0.55,
    path: 0.5,
};

const GLOW: u32 = 0xF0B35B;
const HOT: u32 = 0xFFE3AE;
const STOPS: [f32; 5] = [0.0, 0.30, 0.62, 0.88, 1.0];

fn rgb(hex: u32) -> Color {
    [16, 8, 0].map(|shift| ((hex >> shift) & 255) as f32 / 255.0)
}

fn unit(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

fn step(from: f32, to: f32, v: f32) -> f32 {
    let v = unit((v - from) / (to - from));
    v * v * (3.0 - 2.0 * v)
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// Screen blend: light added to what is there.
fn light(a: Color, b: Color, t: f32) -> Color {
    std::array::from_fn(|i| 1.0 - (1.0 - a[i]) * (1.0 - b[i] * t))
}

fn random(x: i32, y: i32) -> f32 {
    let mut h = (x as u32)
        .wrapping_mul(374_761_393)
        .wrapping_add((y as u32).wrapping_mul(668_265_263));
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    ((h ^ (h >> 16)) & 0xff_ffff) as f32 / 16_777_216.0
}

fn noise(x: f32, y: f32) -> f32 {
    let (ix, iy) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - ix as f32, y - iy as f32);
    let (fx, fy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let (a, b) = (random(ix, iy), random(ix + 1, iy));
    let (c, d) = (random(ix, iy + 1), random(ix + 1, iy + 1));
    a + (b - a) * fx + (c - a) * fy + (a - b - c + d) * fx * fy
}

fn fbm(mut x: f32, mut y: f32, octaves: u32) -> f32 {
    let (mut sum, mut amount) = (0.0, 0.5);
    for _ in 0..octaves {
        sum += amount * noise(x, y);
        (x, y) = (x * 2.03 + 17.0, y * 2.03 + 9.0);
        amount *= 0.5;
    }
    sum
}

struct Picture {
    pixels: Vec<Color>,
    width: i32,
    height: i32,
}

impl Picture {
    fn change(&mut self, x: i32, y: i32, to: impl FnOnce(Color) -> Color) {
        if x >= 0 && y >= 0 && x < self.width && y < self.height {
            let pixel = &mut self.pixels[(y * self.width + x) as usize];
            *pixel = to(*pixel);
        }
    }

    /// Fills what `inside` accepts, smoothing its edge with 16 samples.
    fn shape(
        &mut self,
        (x0, x1): (f32, f32),
        (y0, y1): (f32, f32),
        color: Color,
        inside: impl Fn(f32, f32) -> bool,
    ) {
        for y in y0 as i32 - 1..=y1 as i32 + 1 {
            for x in x0 as i32 - 1..=x1 as i32 + 1 {
                let hits = (0..16)
                    .filter(|s| {
                        inside(
                            x as f32 + ((s % 4) as f32 + 0.5) / 4.0,
                            y as f32 + ((s / 4) as f32 + 0.5) / 4.0,
                        )
                    })
                    .count();
                if hits > 0 {
                    self.change(x, y, |under| mix(under, color, hits as f32 / 16.0));
                }
            }
        }
    }
}

/// The height of the headland's edge at `x`.
fn ridge(x: f32, w: f32, h: f32, horizon: f32) -> f32 {
    let along = (x - w * 0.655) / (w * 0.345);
    if along < 0.0 {
        return horizon + h;
    }
    let grain = fbm(x / h * 5.5 + 11.0, 21.0, 6);
    let knoll = (-((x - w * 0.775) / (h * 0.085)).powi(2)).exp() * 0.010;
    horizon + h * 0.003
        - h * (0.050 * step(0.0, 0.55, along).powf(0.7)
            + 0.034 * (grain - 0.5) * step(0.02, 0.3, along)
            + 0.030 * step(0.55, 1.0, along)
            + knoll * step(0.0, 0.1, along))
}

fn sky_and_sea(picture: &mut Picture, hour: &Hour, horizon: f32) {
    let h = picture.height as f32;
    let sky = hour.sky.map(rgb);
    let [top, middle, low] = hour.sea.map(rgb);
    for y in 0..picture.height {
        for x in 0..picture.width {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let color = if py < horizon {
                let v = py / horizon;
                let color = (1..5).find(|&i| v < STOPS[i]).map_or(sky[4], |i| {
                    mix(sky[i - 1], sky[i], step(STOPS[i - 1], STOPS[i], v))
                });
                let cloud = fbm(px / h * 1.6 + 3.0, py / h * 7.0, 5);
                let band =
                    step(0.52, 0.74, cloud) * step(0.18, 0.55, v) * (1.0 - step(0.93, 1.0, v));
                mix(color, rgb(hour.cloud.0), band * hour.cloud.1)
            } else {
                let t = (py - horizon) / (h - horizon);
                let color = if t < 0.35 {
                    mix(top, middle, step(0.0, 0.35, t))
                } else {
                    mix(middle, low, step(0.35, 1.0, t))
                };
                let depth = 1.0 / (t + 0.035);
                let ripple = fbm(px / h * (2.2 + 1.05 * depth), depth * 9.0 + 3.0, 4);
                let color = mix(
                    color,
                    rgb(hour.ripple.0),
                    step(0.50, 0.78, ripple) * hour.ripple.1 * (1.0 - t * 0.75),
                );
                let trough = step(0.52, 0.20, ripple) * 0.30 * step(0.0, 0.3, t);
                mix(color, rgb(hour.trough), trough)
            };
            picture.change(x, y, |_| color);
        }
    }
}

/// Many faint stars and a few bright ones, thinner near the horizon.
fn stars(picture: &mut Picture, count: usize, horizon: f32) {
    let (w, unit_size) = (picture.width as f32, picture.height as f32 / 1200.0);
    for i in 0..count as i32 {
        let v = random(i, 2);
        let (sx, sy) = (
            random(i, 1) * w,
            v * v * horizon * 0.92 + random(i, 7) * horizon * 0.08,
        );
        let size = random(i, 3).powi(7);
        let radius = (0.55 + size) * unit_size + 0.15;
        let alpha = (0.16 + 0.84 * size) * (1.0 - step(0.55, 0.95, sy / horizon));
        let warm = if random(i, 4) > 0.8 { 0.8 } else { 0.1 };
        let tint = mix(rgb(0xBFE0EA), rgb(0xFFE2B8), warm);
        let reach = (radius * 4.0).ceil() as i32;
        for y in sy as i32 - reach..=sy as i32 + reach {
            for x in sx as i32 - reach..=sx as i32 + reach {
                if y as f32 >= horizon {
                    continue;
                }
                let q = (x as f32 + 0.5 - sx).hypot(y as f32 + 0.5 - sy) / radius;
                picture.change(x, y, |c| light(c, tint, alpha * (-q * q * 0.9).exp()));
            }
        }
    }
}

/// Two soft cones from the lamp, plus its halo.
fn beam(picture: &mut Picture, strength: f32, (lx, ly): (f32, f32), horizon: f32) {
    let h = picture.height as f32;
    for y in 0..picture.height {
        for x in 0..picture.width {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let (dx, dy) = (px - lx, py - ly);
            let distance = dx.hypot(dy) / h;
            let haze = 0.75 + 0.5 * fbm(px / h * 3.0, py / h * 3.0 + 40.0, 4);
            let up = (-((-dy).atan2(-dx) - 0.155) / 0.075).powi(2);
            let down = (-(dy.atan2(dx) + 0.155) / 0.075).powi(2);
            let near = step(0.0, 0.035, distance);
            let first = (-up).exp() * (-distance * 1.25).exp() * near;
            let second = (-down).exp() * (-distance * 2.2).exp() * near;
            let core = (-up * 9.0).exp() * (-distance * 2.6).exp() * step(0.0, 0.03, distance);
            let below = if (y as f32) < horizon {
                1.0
            } else {
                (-(y as f32 - horizon) / h * 9.0).exp()
            };
            let halo = (-distance * 15.0).exp() * 0.62 + (-distance * 5.2).exp() * 0.24;
            let all = strength * below;
            let soft = all * (halo + (first * 0.34 + second * 0.22) * haze);
            picture.change(x, y, |c| {
                light(light(c, rgb(GLOW), soft), rgb(HOT), all * core * 0.16)
            });
        }
    }
}

/// Two far shores, then the headland and its shadow on the water.
fn land(picture: &mut Picture, hour: &Hour, lx: f32, horizon: f32) {
    let (w, h) = (picture.width as f32, picture.height as f32);
    let unit_size = h / 1200.0;
    let near = rgb(hour.near.0);
    for x in 0..picture.width {
        let at = x as f32 / h;
        let far = horizon
            - h * (0.012 + 0.030 * fbm(at * 2.1 + 5.0, 2.0, 5))
                * step(0.02, 0.55, at)
                * (1.0 - 0.55 * step(0.7, 1.6, at));
        let mid = horizon - h * (0.075 * fbm(at * 1.7 + 31.0, 7.0, 6)) * step(0.98, 1.30, at);
        let along = (x as f32 - w * 0.655) / (w * 0.345);
        let grain = fbm(at * 5.5 + 11.0, 21.0, 6);
        let top = ridge(x as f32, w, h, horizon);
        let shore = horizon
            + h * 0.010 * step(0.0, 0.22, along)
            + h * 0.004 * (grain - 0.5) * step(0.0, 0.1, along);
        for y in (horizon - h * 0.14) as i32..picture.height {
            let py = y as f32 + 0.5;
            if py < horizon {
                picture.change(x, y, |c| {
                    let c = mix(c, rgb(hour.far.0), unit(py - far + 0.5) * hour.far.1);
                    mix(c, rgb(hour.mid), unit(py - mid + 0.5) * 0.85)
                });
            }
            if along >= 0.0 && py > shore {
                let deep = (py - shore) / (shore - top).max(1.0);
                let ripple = fbm(at * 9.0, 40.0 / (0.1 + (py - horizon) / h * 6.0), 3);
                let amount = hour.near.1
                    * (-deep * deep * 0.55).exp()
                    * (1.0 - 0.75 * step(0.42, 0.70, ripple))
                    * step(0.0, 0.06, along);
                picture.change(x, y, |c| mix(c, near, amount));
            }
            if along >= 0.0 && py < shore + 1.0 {
                let inside = unit(py - top + 0.5) * unit(shore - py + 0.5);
                let rim = (-(py - top) / (3.0 * unit_size)).exp()
                    * (-(x as f32 - lx).abs() / (h * 0.10)).exp();
                let glow = rgb(GLOW);
                let color = std::array::from_fn(|i| near[i] + glow[i] * rim * hour.rim);
                picture.change(x, y, |c| mix(c, color, inside));
            }
        }
    }
}

fn lighthouse(picture: &mut Picture, hour: &Hour, (lx, ly): (f32, f32), horizon: f32) {
    let (w, h) = (picture.width as f32, picture.height as f32);
    let base = ridge(lx, w, h, horizon) - h * 0.008;
    let top = ly + h * 0.012;
    let foot = base + h * 0.012;
    let (body, side) = (rgb(hour.tower.0), rgb(hour.tower.1));
    let (wide, narrow) = (h * 0.0125, h * 0.0078);
    let half = |y: f32| narrow + (wide - narrow) * unit((y - top) / (base - top)).powf(1.4);
    picture.shape((lx - wide, lx + wide), (top, foot), body, |x, y| {
        y > top && y < foot && (x - lx).abs() < half(y)
    });
    picture.shape((lx - wide, lx), (top, foot), side, |x, y| {
        y > top && y < foot && x - lx > -half(y) && x - lx < -half(y) * 0.55
    });
    let gallery = top - h * 0.003;
    picture.shape(
        (lx - wide * 1.2, lx + wide * 1.2),
        (gallery, top),
        body,
        |x, y| y > gallery && y < top && (x - lx).abs() < narrow * 1.55,
    );
    picture.shape(
        (lx - narrow, lx + narrow),
        (ly - h * 0.014, ly - h * 0.008),
        body,
        |x, y| {
            y > ly - h * 0.0135
                && y < ly - h * 0.0085
                && (x - lx).abs() < narrow * 0.95 * unit((y - ly + h * 0.0145) / (h * 0.006))
        },
    );
    picture.shape(
        (lx - narrow * 0.75, lx + narrow * 0.75),
        (ly - h * 0.009, gallery),
        rgb(HOT),
        |x, y| y > ly - h * 0.009 && y < gallery && (x - lx).abs() < narrow * 0.70,
    );
    // The keeper's house and its window.
    let roof = |x: f32| h * 0.008 * (1.0 - ((x - lx - wide * 2.5) / (wide * 1.6)).abs());
    picture.shape(
        (lx + wide, lx + wide * 4.2),
        (base - h * 0.008, foot),
        body,
        |x, y| {
            x > lx + wide * 1.1 && x < lx + wide * 3.9 && y > base - h * 0.002 - roof(x) && y < foot
        },
    );
    picture.shape(
        (lx + wide * 2.0, lx + wide * 2.4),
        (base + h * 0.002, base + h * 0.0055),
        rgb(GLOW),
        |x, y| {
            x > lx + wide * 2.0
                && x < lx + wide * 2.35
                && y > base + h * 0.002
                && y < base + h * 0.0055
        },
    );
    let reach = h * 0.06;
    for y in (ly - reach) as i32..(ly + reach) as i32 {
        for x in (lx - reach) as i32..(lx + reach) as i32 {
            let distance = (x as f32 + 0.5 - lx).hypot(y as f32 + 0.5 - ly) / h;
            picture.change(x, y, |c| {
                let c = light(c, rgb(HOT), hour.lamp * (-distance * 130.0).exp());
                light(c, rgb(GLOW), 0.35 * (-distance * 45.0).exp())
            });
        }
    }
}

/// The lamp's path on the water: short glints, wider and rarer with depth.
fn glints(picture: &mut Picture, strength: f32, lx: f32, horizon: f32) {
    let h = picture.height as f32;
    let first = horizon + h * 0.013;
    for y in first as i32..picture.height {
        let t = (y as f32 + 0.5 - first) / (h - first);
        let depth = 1.0 / (t + 0.05);
        let half = h * (0.010 + 0.060 * t);
        for x in 0..picture.width {
            let grain = fbm(x as f32 / h * (26.0 - 14.0 * t), depth * 6.5 + 60.0, 3);
            let dx = (x as f32 + 0.5 - lx) / half;
            let spark = step(0.44 + 0.10 * t, 0.57 + 0.10 * t, grain)
                * (-dx * dx * 1.1).exp()
                * (1.0 - t).max(0.0).powf(1.2);
            let wash = (-dx * dx * 0.22).exp() * 0.10 * (1.0 - t).max(0.0).powi(2);
            picture.change(x, y, |c| {
                light(light(c, rgb(GLOW), spark * strength), rgb(GLOW), wash)
            });
        }
    }
}

pub fn paint(width: i32, height: i32, dawn: bool) -> Canvas {
    let mut canvas = Canvas::plain(width, height);
    let (width, height) = canvas.pixel_size();
    let hour = if dawn { &DAWN } else { &NIGHT };
    let (w, h) = (width as f32, height as f32);
    let horizon = h * 0.70;
    let lamp = (w * 0.765, h * 0.555);
    let mut picture = Picture {
        pixels: vec![[0.0; 3]; (width * height) as usize],
        width,
        height,
    };
    sky_and_sea(&mut picture, hour, horizon);
    stars(&mut picture, hour.stars, horizon);
    beam(&mut picture, hour.beam, lamp, horizon);
    land(&mut picture, hour, lamp.0, horizon);
    lighthouse(&mut picture, hour, lamp, horizon);
    glints(&mut picture, hour.path, lamp.0, horizon);
    for y in 0..height {
        for x in 0..width {
            // Dithering keeps the gradients free of bands.
            let grain = random(x + 9999, y) + random(x, y + 7777) - 1.0;
            let color = picture.pixels[(y * width + x) as usize]
                .map(|value| (value * 255.0 + 0.5 + grain).clamp(0.0, 255.0) as u8);
            canvas.blend(x, y, [color[0], color[1], color[2], 255], 1.0);
        }
    }
    canvas
}
