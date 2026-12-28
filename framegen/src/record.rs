//! Keeps the last real frames of a game, to measure with them later. Only with the variable
//! `LUME_FRAMEGEN_RECORD`, because it takes memory and time from the game.

use std::collections::VecDeque;
use std::fmt::Write;
use std::path::PathBuf;
use std::time::{Instant, SystemTime};

use image::RgbaImage;

use crate::save;

const VARIABLE: &str = "LUME_FRAMEGEN_RECORD";
/// About 250 MB at 1366x768.
const KEPT: usize = 60;

pub struct Recorder {
    folder: PathBuf,
    start: Instant,
    frames: VecDeque<(f64, RgbaImage)>,
}

impl Recorder {
    pub fn from_environment() -> Option<Self> {
        let folder = std::env::var_os(VARIABLE).filter(|folder| !folder.is_empty())?;
        Some(Self::new(folder.into()))
    }

    fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            start: Instant::now(),
            frames: VecDeque::new(),
        }
    }

    pub fn add(&mut self, frame: RgbaImage) {
        if self.frames.len() == KEPT {
            self.frames.pop_front();
        }
        let time = self.start.elapsed().as_secs_f64() * 1000.0;
        self.frames.push_back((time, frame));
    }

    /// Writes the frames in a new folder, with the milliseconds at which each one came. `score`
    /// reads it.
    fn write(&self) -> Result<PathBuf, String> {
        let name = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |time| time.as_millis());
        let folder = self.folder.join(format!("frames-{name}"));
        let fail = |error: std::io::Error| format!("{}: {error}", folder.display());
        std::fs::create_dir_all(&self.folder).map_err(fail)?;
        std::fs::create_dir(&folder).map_err(fail)?;
        let mut times = String::new();
        for (index, (time, frame)) in self.frames.iter().enumerate() {
            save(frame, &folder.join(format!("{index:05}.png")))?;
            let _ = writeln!(times, "{index:05} {time:.2}");
        }
        std::fs::write(folder.join("times.txt"), times).map_err(fail)?;
        Ok(folder)
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if self.frames.is_empty() {
            return;
        }
        match self.write() {
            Ok(folder) => eprintln!("lume-framegen: recorded in {}", folder.display()),
            Err(error) => eprintln!("lume-framegen: not recorded: {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_frames_are_written_when_it_ends() {
        let folder = std::env::temp_dir().join(format!("lume-record-{}", std::process::id()));
        let mut recorder = Recorder::new(folder.clone());
        for value in 0..KEPT as u8 + 5 {
            recorder.add(RgbaImage::from_pixel(2, 2, image::Rgba([value, 0, 0, 255])));
        }
        drop(recorder);
        let written = std::fs::read_dir(&folder).unwrap().next().unwrap().unwrap();
        let times = std::fs::read_to_string(written.path().join("times.txt")).unwrap();
        assert_eq!(times.lines().count(), KEPT);
        let first = crate::load(&written.path().join("00000.png")).unwrap();
        assert_eq!(first.get_pixel(0, 0).0[0], 5);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
