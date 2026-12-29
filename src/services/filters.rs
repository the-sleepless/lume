//! What the pictures of assistants leave out, or wait for, in each application.
//! The user's filters are kept here; those of an assistant only while it lasts.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

use image::GrayImage;
use serde_json::{Value, json};

use crate::services::settings;

/// The smallest side of a cut picture, and the most pixels of one.
const SMALLEST: u32 = 8;
const LARGEST: u32 = 400 * 400;
/// How much a cut picture has to vary, or it would be found everywhere.
const PLAIN: f64 = 12.0;

#[derive(Clone)]
pub enum Rule {
    /// x, y, width and height inside the window.
    Area([i32; 4]),
    /// Something cut out of the window, one pixel for each logical one.
    Picture(Arc<GrayImage>),
}

#[derive(Clone)]
pub struct Filter {
    pub id: u32,
    /// The application, as `windows` names it.
    pub app: String,
    /// Tell only when this appears, instead of leaving it out.
    pub watch: bool,
    pub rule: Rule,
}

impl Filter {
    pub fn describe(&self) -> Value {
        let mut told = json!({
            "id": self.id,
            "app": self.app,
            "mode": if self.watch { "watch" } else { "ignore" },
        });
        match &self.rule {
            Rule::Area(area) => told["area"] = json!(area),
            Rule::Picture(picture) => told["picture"] = json!([picture.width(), picture.height()]),
        }
        told
    }
}

/// Why a picture cannot be a filter, if it cannot.
pub fn refused(picture: &GrayImage) -> Option<&'static str> {
    let (width, height) = picture.dimensions();
    if width.min(height) < SMALLEST {
        return Some("the cut is too small");
    }
    if width.saturating_mul(height) > LARGEST {
        return Some("the cut is too large: take only what tells it apart");
    }
    let count = f64::from(width * height);
    let mean = picture.pixels().map(|p| f64::from(p.0[0])).sum::<f64>() / count;
    let spread = picture
        .pixels()
        .map(|p| (f64::from(p.0[0]) - mean).powi(2))
        .sum::<f64>()
        / count;
    (spread.sqrt() < PLAIN).then_some("the cut is too plain: it would be found everywhere")
}

pub fn directory() -> PathBuf {
    settings::directory().join("filters")
}

pub fn load() -> Vec<Filter> {
    read(&directory())
}

/// Keeps a filter of the user, and gives the number that it got.
pub fn add(app: &str, watch: bool, rule: Rule) -> io::Result<u32> {
    keep(&directory(), app, watch, rule)
}

pub fn remove(id: u32) -> io::Result<()> {
    drop_one(&directory(), id)
}

fn picture_of(directory: &Path, id: u32) -> PathBuf {
    directory.join(format!("{id}.png"))
}

fn entries(directory: &Path) -> Vec<Value> {
    fs::read(directory.join("list.json"))
        .ok()
        .and_then(|content| serde_json::from_slice(&content).ok())
        .unwrap_or_default()
}

fn write(directory: &Path, entries: &[Value]) -> io::Result<()> {
    let new = directory.join("list.new");
    fs::write(&new, serde_json::to_vec_pretty(entries)?)?;
    fs::rename(new, directory.join("list.json"))
}

fn read(directory: &Path) -> Vec<Filter> {
    entries(directory)
        .iter()
        .filter_map(|entry| {
            let id = u32::try_from(entry["id"].as_u64()?).ok()?;
            let rule = if entry["picture"] == true {
                let picture = image::open(picture_of(directory, id)).ok()?;
                Rule::Picture(Arc::new(picture.into_luma8()))
            } else {
                Rule::Area(serde_json::from_value(entry["area"].clone()).ok()?)
            };
            Some(Filter {
                id,
                app: entry["app"].as_str()?.to_string(),
                watch: entry["watch"] == true,
                rule,
            })
        })
        .collect()
}

fn keep(directory: &Path, app: &str, watch: bool, rule: Rule) -> io::Result<u32> {
    fs::create_dir_all(directory)?;
    let mut entries = entries(directory);
    let taken = entries.iter().filter_map(|entry| entry["id"].as_u64());
    let id = u32::try_from(taken.max().unwrap_or(0) + 1).map_err(io::Error::other)?;
    let mut entry = json!({ "id": id, "app": app, "watch": watch });
    match rule {
        Rule::Area(area) => entry["area"] = json!(area),
        Rule::Picture(picture) => {
            picture
                .save(picture_of(directory, id))
                .map_err(io::Error::other)?;
            entry["picture"] = json!(true);
        }
    }
    entries.push(entry);
    write(directory, &entries)?;
    Ok(id)
}

fn drop_one(directory: &Path, id: u32) -> io::Result<()> {
    let mut entries = entries(directory);
    entries.retain(|entry| entry["id"].as_u64() != Some(u64::from(id)));
    write(directory, &entries)?;
    match fs::remove_file(picture_of(directory, id)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_are_kept_and_forgotten() {
        let directory = std::env::temp_dir().join(format!("lume-filters-{}", std::process::id()));
        let picture = GrayImage::from_fn(16, 16, |x, _| image::Luma([(x * 16) as u8]));
        let cut = Rule::Picture(Arc::new(picture.clone()));
        let first = keep(&directory, "game", false, cut).unwrap();
        let watched = Rule::Picture(Arc::new(picture.clone()));
        keep(&directory, "game", true, watched).unwrap();
        keep(&directory, "editor", false, Rule::Area([1, 2, 3, 4])).unwrap();
        let kept = read(&directory);
        assert_eq!(kept.len(), 3);
        assert!(matches!(&kept[0].rule, Rule::Picture(kept) if **kept == picture));
        assert!(kept[1].watch);
        drop_one(&directory, first).unwrap();
        assert_eq!(read(&directory).len(), 2);
        assert!(!picture_of(&directory, first).exists());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn a_plain_or_tiny_cut_is_refused() {
        assert!(refused(&GrayImage::new(40, 40)).is_some());
        assert!(refused(&GrayImage::new(4, 40)).is_some());
        let varied = GrayImage::from_fn(40, 40, |x, y| image::Luma([((x ^ y) * 8) as u8]));
        assert!(refused(&varied).is_none());
    }
}
