use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};

use crate::core::wake::wake;
use crate::services::{apps, color, settings};
use crate::shell::theme;
const LOGO: &[u8] = include_bytes!("../../assets/lume.svg");

use resvg::{
    tiny_skia::{ColorU8, FilterQuality, Pixmap, PixmapPaint, Transform},
    usvg,
};

const ICON_BYTES: u64 = 4 * 1024 * 1024;

/// What stands for something: one of Lume's own icons or, for an application,
/// a name of the icon theme or a file.
#[derive(Clone, Debug, PartialEq)]
pub enum Symbol {
    Own(&'static str),
    Theme(String),
}

type Index = HashMap<String, (i32, PathBuf)>;

#[derive(Clone, PartialEq)]
struct Source {
    theme: String,
    light: bool,
}

impl Source {
    fn current() -> Self {
        Self {
            theme: settings::text(settings::ICON_THEME),
            light: settings::light(),
        }
    }
}

pub struct Icons {
    index: Option<Index>,
    built: Option<Source>,
    pending: Option<(Source, mpsc::Receiver<Index>)>,
    cache: HashMap<(String, u32), Option<Pixmap>>,
}

impl Icons {
    pub fn new() -> Self {
        let mut icons = Self {
            index: None,
            built: None,
            pending: None,
            cache: HashMap::new(),
        };
        icons.rescan();
        icons
    }

    pub fn follow(&mut self) {
        let wanted = Source::current();
        if self
            .pending
            .as_ref()
            .is_some_and(|(source, _)| *source == wanted)
        {
            return;
        }
        if self.built.as_ref() == Some(&wanted) {
            self.pending = None;
            return;
        }
        self.rescan();
    }

    pub fn rescan(&mut self) {
        let source = Source::current();
        let (theme, light) = (source.theme.clone(), source.light);
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let _ = sender.send(build_index(&apps::data_dirs(), &theme, light));
            wake();
        });
        self.pending = Some((source, receiver));
    }

    pub fn rescanned(&mut self) -> bool {
        let Some((_, receiver)) = &self.pending else {
            return false;
        };
        let result = receiver.try_recv();
        if matches!(result, Err(mpsc::TryRecvError::Empty)) {
            return false;
        }
        let Some((source, _)) = self.pending.take() else {
            return false;
        };
        self.built = Some(source);
        let Ok(index) = result else {
            return false;
        };
        self.index = Some(index);
        self.cache.clear();
        true
    }

    pub fn get(&mut self, name: &str, size: u32) -> Option<&Pixmap> {
        // The canvas places these one pixel to one pixel.
        let size = (size as f64 * theme::density()).round() as u32;
        let indexed = name != "lume" && !name.starts_with('/');
        if indexed && self.index.is_none() {
            return None;
        }
        let index = &self.index;
        self.cache
            .entry((name.to_string(), size))
            .or_insert_with(|| {
                if name == "lume" {
                    return render(LOGO, size);
                }
                let path = if name.starts_with('/') {
                    PathBuf::from(name)
                } else {
                    index.as_ref()?.get(without_extension(name))?.1.clone()
                };
                let mut icon = load(&path, size)?;
                color::grayscale(icon.data_mut(), !settings::light());
                Some(icon)
            })
            .as_ref()
    }
}

fn without_extension(name: &str) -> &str {
    [".png", ".svg", ".xpm"]
        .iter()
        .find_map(|extension| name.strip_suffix(extension))
        .unwrap_or(name)
}

fn load(path: &Path, size: u32) -> Option<Pixmap> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    if matches!(extension.as_str(), "jpg" | "jpeg" | "webp") {
        return picture(path, size);
    }
    let data = fs::metadata(path).ok()?;
    if !data.is_file() || data.len() > ICON_BYTES {
        return None;
    }
    let mut target = Pixmap::new(size, size)?;
    if extension == "png" {
        let source = Pixmap::load_png(path).ok()?;
        let scale = size as f32 / source.width().max(source.height()) as f32;
        let paint = PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..Default::default()
        };
        target.draw_pixmap(
            0,
            0,
            source.as_ref(),
            &paint,
            Transform::from_scale(scale, scale),
            None,
        );
    } else {
        return render(&fs::read(path).ok()?, size);
    }
    Some(target)
}

fn picture(path: &Path, size: u32) -> Option<Pixmap> {
    let decoded = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let filled = decoded
        .resize_to_fill(size, size, image::imageops::FilterType::Triangle)
        .to_rgba8();
    let mut target = Pixmap::new(size, size)?;
    for (pixel, source) in target.pixels_mut().iter_mut().zip(filled.pixels()) {
        let [r, g, b, a] = source.0;
        *pixel = ColorU8::from_rgba(r, g, b, a).premultiply();
    }
    Some(target)
}

pub fn render(data: &[u8], size: u32) -> Option<Pixmap> {
    let mut target = Pixmap::new(size, size)?;
    let tree = usvg::Tree::from_data(data, &Default::default(), &Default::default()).ok()?;
    let scale = size as f32 / tree.size().width().max(tree.size().height());
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut target.as_mut(),
    );
    Some(target)
}

fn themed(dirs: &[PathBuf], chosen: &str, light: bool) -> String {
    let base = ["-Dark", "-Light", "-dark", "-light"]
        .iter()
        .find_map(|suffix| chosen.strip_suffix(suffix))
        .unwrap_or(chosen);
    let wanted = if light {
        ["-Light", "-light"]
    } else {
        ["-Dark", "-dark"]
    };
    let exists = |name: &str| {
        dirs.iter()
            .any(|dir| dir.join("icons").join(name).join("index.theme").exists())
    };
    wanted
        .iter()
        .map(|suffix| format!("{base}{suffix}"))
        .chain(light.then(|| base.to_string()))
        .chain([chosen.to_string()])
        .find(|name| exists(name))
        .unwrap_or_else(|| chosen.to_string())
}

fn build_index(dirs: &[PathBuf], chosen: &str, light: bool) -> Index {
    let mut themes = Vec::new();
    if !chosen.is_empty() {
        themes.push(themed(dirs, chosen, light));
    }
    themes.push(themed(dirs, "Papirus", light));
    themes.push(themed(dirs, "breeze", light));
    themes.extend(["hicolor".to_string(), "Adwaita".to_string()]);
    let mut seen = Vec::new();
    themes.retain(|theme| {
        let new = !seen.contains(theme);
        seen.push(theme.clone());
        new
    });

    let mut index = HashMap::new();
    for dir in dirs {
        for (rank, theme) in themes.iter().rev().enumerate() {
            let bonus = (rank as i32 + 1) * 1000;
            scan(&dir.join("icons").join(theme), bonus, &mut index, 0);
        }
        scan(&dir.join("pixmaps"), 0, &mut index, 0);
    }
    index
}

fn scan(dir: &Path, bonus: i32, index: &mut Index, depth: u8) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        let extension = path.extension().and_then(|e| e.to_str());
        let image = matches!(extension, Some("svg" | "svgz" | "png"));
        if kind.is_dir() || (kind.is_symlink() && !image && path.is_dir()) {
            if depth < 3 {
                scan(&path, bonus, index, depth + 1);
            }
            continue;
        }
        if !image {
            continue;
        }
        let text = path.to_string_lossy();
        if text.contains("symbolic") {
            continue;
        }
        let size = if extension != Some("png") && text.contains("/scalable/") {
            100
        } else {
            text.split('/')
                .filter_map(|part| part.split('x').next()?.parse::<i32>().ok())
                .next_back()
                .map_or(1, |size| {
                    if size >= 48 {
                        90 - (size - 48) / 16
                    } else {
                        size
                    }
                })
        };
        let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let score = bonus + size;
        if index.get(name).is_none_or(|(best, _)| *best < score) {
            index.insert(name.to_string(), (score, path.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str, files: &[&str]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("lume-icons-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for file in files {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        root
    }

    #[test]
    fn themes_win_in_order_and_follow_the_mode() {
        let root = fixture(
            "order",
            &[
                "icons/Papirus/index.theme",
                "icons/Papirus-Dark/index.theme",
                "icons/Papirus-Dark/48x48/apps/discord.svg",
                "icons/Papirus/48x48/apps/discord.svg",
                "icons/hicolor/256x256/apps/discord.png",
                "icons/hicolor/48x48/apps/own.png",
                "pixmaps/loose.png",
            ],
        );
        let dirs = [root.clone()];
        let index = build_index(&dirs, "", false);
        assert!(
            index["discord"]
                .1
                .starts_with(root.join("icons/Papirus-Dark"))
        );
        assert!(index.contains_key("own") && index.contains_key("loose"));
        let light = build_index(&dirs, "Papirus-Dark", true);
        assert!(light["discord"].1.starts_with(root.join("icons/Papirus")));
        assert!(
            !light["discord"]
                .1
                .starts_with(root.join("icons/Papirus-Dark"))
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn icon_names_may_carry_an_extension() {
        assert_eq!(without_extension("discord.png"), "discord");
        assert_eq!(without_extension("org.kde.dolphin"), "org.kde.dolphin");
    }
}
