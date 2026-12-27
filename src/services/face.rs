use std::{
    fs::{self, File},
    io::{Cursor, Read},
    path::{Path, PathBuf},
};

use image::{DynamicImage, ImageFormat, ImageReader, Limits, imageops::FilterType};
use zbus::{Connection, OwnedObjectPath};

const DIRECTORY: &str = "/var/lib/AccountsService/icons";
const STORED_LIMIT: u64 = 1024 * 1024;
const SOURCE_LIMIT: u64 = 20 * 1024 * 1024;
const SIDE_LIMIT: u32 = 8192;
const SIDE: u32 = 256;
const SERVICE: &str = "org.freedesktop.Accounts";

fn decode(path: &Path, limit: u64) -> Option<DynamicImage> {
    if !fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let mut data = Vec::new();
    File::open(path)
        .ok()?
        .take(limit + 1)
        .read_to_end(&mut data)
        .ok()?;
    if data.len() as u64 > limit {
        return None;
    }
    let mut reader = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(SIDE_LIMIT);
    limits.max_image_height = Some(SIDE_LIMIT);
    reader.limits(limits);
    reader.decode().ok()
}

fn circle(image: &DynamicImage, side: u32) -> Vec<u8> {
    let mut pixels = image
        .resize_to_fill(side, side, FilterType::CatmullRom)
        .to_rgba8();
    let radius = side as f32 / 2.0;
    for (x, y, pixel) in pixels.enumerate_pixels_mut() {
        let distance = (x as f32 + 0.5 - radius).hypot(y as f32 + 0.5 - radius);
        let alpha = pixel[3] as f32 / 255.0 * (radius - distance + 0.5).clamp(0.0, 1.0);
        for channel in 0..3 {
            pixel[channel] = (pixel[channel] as f32 * alpha) as u8;
        }
        pixel[3] = (alpha * 255.0) as u8;
    }
    pixels.into_raw()
}

/// Whether the account service holds a picture of this user.
pub fn stored() -> bool {
    std::env::var("USER").is_ok_and(|user| {
        !user.is_empty() && !user.contains('/') && Path::new(DIRECTORY).join(user).is_file()
    })
}

pub fn load(user: &str, side: u32) -> Option<Vec<u8>> {
    if user.is_empty() || user.starts_with('.') || user.contains('/') {
        return None;
    }
    let image = decode(&Path::new(DIRECTORY).join(user), STORED_LIMIT)?;
    Some(circle(&image, side))
}

fn prepare(source: &str) -> Result<PathBuf, String> {
    let image = decode(Path::new(source), SOURCE_LIMIT)
        .ok_or("The picture cannot be read or is larger than 20 MB")?;
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".cache")))
        .ok_or("No home folder")?
        .join("lume");
    fs::create_dir_all(&cache).map_err(|error| error.to_string())?;
    let target = cache.join("face.png");
    image
        .resize_to_fill(SIDE, SIDE, FilterType::Lanczos3)
        .save_with_format(&target, ImageFormat::Png)
        .map_err(|error| error.to_string())?;
    Ok(target)
}

async fn publish(file: &str) -> zbus::Result<()> {
    let user = std::env::var("USER").unwrap_or_default();
    let connection = Connection::system().await?;
    let account: OwnedObjectPath = connection
        .call_method(
            Some(SERVICE),
            "/org/freedesktop/Accounts",
            Some(SERVICE),
            "FindUserByName",
            &(user.as_str(),),
        )
        .await?
        .body()
        .deserialize()?;
    connection
        .call_method(
            Some(SERVICE),
            account.as_str(),
            Some("org.freedesktop.Accounts.User"),
            "SetIconFile",
            &(file,),
        )
        .await?;
    Ok(())
}

pub fn set(source: &str) -> Result<(), String> {
    let file = match source {
        "" => String::new(),
        source => prepare(source)?.to_string_lossy().into_owned(),
    };
    zbus::block_on(publish(&file))
        .map_err(|error| format!("The account service refused the picture: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_is_cut_into_a_circle() {
        let image = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            40,
            20,
            image::Rgba([200, 100, 50, 255]),
        ));
        let pixels = circle(&image, 16);
        assert_eq!(pixels[3], 0);
        let middle = (8 * 16 + 8) * 4;
        assert_eq!(&pixels[middle..middle + 4], [200, 100, 50, 255]);
    }

    #[test]
    fn names_cannot_leave_the_folder() {
        assert!(load("../passwd", 16).is_none());
        assert!(load("", 16).is_none());
    }
}
