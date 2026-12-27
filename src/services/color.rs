use std::{fs, path::PathBuf};

pub type Ramps = [Vec<u16>; 3];

const SIZE_LIMIT: u64 = 8 * 1024 * 1024;

fn word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn half(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn fixed(data: &[u8], at: usize) -> Option<f64> {
    Some(word(data, at)? as i32 as f64 / 65536.0)
}

pub fn identity(size: usize) -> Ramps {
    let ramp: Vec<u16> = (0..size)
        .map(|index| (index as u64 * 65535 / (size.max(2) - 1) as u64) as u16)
        .collect();
    [ramp.clone(), ramp.clone(), ramp]
}

fn from_table(tag: &[u8], size: usize) -> Option<Ramps> {
    let channels = half(tag, 12)? as usize;
    let entries = half(tag, 14)? as usize;
    let width = half(tag, 16)? as usize;
    if !matches!(channels, 1 | 3) || entries < 2 || !matches!(width, 1 | 2) {
        return None;
    }
    let value = |channel: usize, index: usize| -> Option<f64> {
        let at = 18 + (channel * entries + index) * width;
        if width == 1 {
            Some(*tag.get(at)? as f64 / 255.0)
        } else {
            Some(half(tag, at)? as f64 / 65535.0)
        }
    };
    let mut ramps: Ramps = Default::default();
    for (channel, ramp) in ramps.iter_mut().enumerate() {
        let channel = channel.min(channels - 1);
        for index in 0..size {
            let position = index as f64 / (size.max(2) - 1) as f64 * (entries - 1) as f64;
            let low = position.floor() as usize;
            let high = (low + 1).min(entries - 1);
            let start = value(channel, low)?;
            let mixed = start + (value(channel, high)? - start) * (position - low as f64);
            ramp.push((mixed * 65535.0).round() as u16);
        }
    }
    Some(ramps)
}

fn from_formula(tag: &[u8], size: usize) -> Option<Ramps> {
    let mut ramps: Ramps = Default::default();
    for (channel, ramp) in ramps.iter_mut().enumerate() {
        let at = 12 + channel * 12;
        let (gamma, low, high) = (fixed(tag, at)?, fixed(tag, at + 4)?, fixed(tag, at + 8)?);
        for index in 0..size {
            let input = index as f64 / (size.max(2) - 1) as f64;
            let output = (low + (high - low) * input.powf(gamma)).clamp(0.0, 1.0);
            ramp.push((output * 65535.0).round() as u16);
        }
    }
    Some(ramps)
}

pub fn calibration(profile: &[u8], size: usize) -> Option<Ramps> {
    if profile.get(36..40)? != b"acsp" {
        return None;
    }
    let count = word(profile, 128)? as usize;
    for index in 0..count.min(256) {
        let entry = 132 + index * 12;
        if profile.get(entry..entry + 4)? == b"vcgt" {
            let start = word(profile, entry + 4)? as usize;
            let length = word(profile, entry + 8)? as usize;
            let tag = profile.get(start..start.checked_add(length)?)?;
            return match word(tag, 8)? {
                0 => from_table(tag, size),
                1 => from_formula(tag, size),
                _ => None,
            };
        }
    }
    None
}

pub fn load(path: &str, size: usize) -> Result<Ramps, String> {
    let length = fs::metadata(path).map_err(|error| error.to_string())?.len();
    if length > SIZE_LIMIT {
        return Err("profile file is too large".into());
    }
    let data = fs::read(path).map_err(|error| error.to_string())?;
    calibration(&data, size).ok_or_else(|| "no calibration curves in this profile".into())
}

pub fn profiles() -> Vec<String> {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut found: Vec<String> = [
        PathBuf::from(home).join(".local/share/icc"),
        PathBuf::from("/usr/share/color/icc"),
    ]
    .iter()
    .flat_map(|folder| fs::read_dir(folder).into_iter().flatten().flatten())
    .map(|entry| entry.path())
    .filter(|path| {
        path.extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| matches!(extension, "icc" | "icm"))
    })
    .filter_map(|path| path.to_str().map(str::to_string))
    .take(100)
    .collect();
    found.sort();
    found
}

/// How much of red, green and blue is left at a white point of `kelvin`,
/// relative to daylight (Tanner Helland's fit of black body radiation).
fn white(kelvin: f32) -> [f32; 3] {
    let t = kelvin.clamp(1000.0, 6500.0) / 100.0;
    let green = |t: f32| (99.470_8 * t.ln() - 161.119_57).clamp(0.0, 255.0);
    let blue = |t: f32| {
        if t <= 19.0 {
            0.0
        } else {
            (138.517_73 * (t - 10.0).ln() - 305.044_8).clamp(0.0, 255.0)
        }
    };
    [1.0, green(t) / green(65.0), blue(t) / blue(65.0)]
}

/// Adds the night light to the calibration of a monitor.
pub fn warm(tables: &mut [Vec<u16>; 3], kelvin: usize) {
    for (table, factor) in tables.iter_mut().zip(white(kelvin as f32)) {
        for value in table {
            *value = (f32::from(*value) * factor).round() as u16;
        }
    }
}

/// Turns premultiplied RGBA pixels gray: every icon the desktop draws is black
/// and white. On the dark theme the dark ones are lifted off the background.
pub fn grayscale(pixels: &mut [u8], lifted: bool) {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let [r, g, b, a] = [pixel[0], pixel[1], pixel[2], pixel[3]].map(u32::from);
        let mut gray = (r * 2126 + g * 7152 + b * 722) / 10_000;
        if lifted {
            gray = (gray * 3 + a) / 4;
        }
        pixel[..3].fill(gray as u8);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_become_gray_and_keep_their_transparency() {
        let mut pixels = [255, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 0];
        grayscale(&mut pixels, false);
        assert_eq!(pixels, [54, 54, 54, 255, 0, 0, 0, 255, 0, 0, 0, 0]);
        grayscale(&mut pixels, true);
        assert_eq!(pixels[4..], [63, 63, 63, 255, 0, 0, 0, 0]);
    }

    #[test]
    fn night_light_takes_blue_first_and_keeps_red() {
        let mut tables = identity(256);
        warm(&mut tables, 3000);
        let [red, green, blue] = &tables;
        assert_eq!(red[255], 65535);
        assert!(blue[255] < green[255] && green[255] < red[255]);
        assert_eq!(blue[0], 0);
    }

    fn profile(tag: &[u8]) -> Vec<u8> {
        let mut data = vec![0; 128];
        data[36..40].copy_from_slice(b"acsp");
        data.extend(1u32.to_be_bytes());
        data.extend(b"vcgt");
        data.extend(144u32.to_be_bytes());
        data.extend((tag.len() as u32).to_be_bytes());
        data.extend(tag);
        data
    }

    #[test]
    fn reads_a_calibration_table() {
        let mut tag = b"vcgt\0\0\0\0\0\0\0\0".to_vec();
        for value in [1u16, 2, 2] {
            tag.extend(value.to_be_bytes());
        }
        tag.extend([0u16, 32768].iter().flat_map(|value| value.to_be_bytes()));
        let ramps = calibration(&profile(&tag), 3).unwrap();
        assert_eq!(ramps[2], vec![0, 16384, 32768]);
    }

    #[test]
    fn rejects_broken_profiles() {
        assert!(calibration(b"not a profile", 4).is_none());
        assert!(calibration(&profile(b"vcgt\0\0\0\0\0\0\0\0"), 4).is_none());
    }
}
