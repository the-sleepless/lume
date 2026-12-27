use smithay::utils::{Logical, Point};

use crate::{
    services::media::{self, COVER_SIDE, Control, Track},
    shell::theme::{self, Canvas, WHITE},
    state::Lume,
};

const GREEN: [u8; 4] = [30, 215, 96, 255];
const FAINT: [u8; 4] = [255, 255, 255, 170];
const LEFT: i32 = 136;
const PREVIOUS: (i32, i32, i32, i32) = (164, 98, 30, 30);
const PLAY: (i32, i32, i32, i32) = (204, 95, 36, 36);
const NEXT: (i32, i32, i32, i32) = (250, 98, 30, 30);
const OPEN: (i32, i32, i32, i32) = (LEFT, 84, 136, 34);
const PLAYERS: [&str; 3] = ["spotify", "spotify-launcher", "com.spotify.Client"];

fn inside((x, y, width, height): (i32, i32, i32, i32), at: Point<i32, Logical>) -> bool {
    at.x >= x && at.x < x + width && at.y >= y && at.y < y + height
}

pub fn hovered(track: &Track, at: Point<i32, Logical>) -> Option<usize> {
    let buttons: &[_] = if track.running {
        &[PREVIOUS, PLAY, NEXT]
    } else {
        &[OPEN]
    };
    buttons.iter().position(|&button| inside(button, at))
}

fn clock(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn triangle(canvas: &mut Canvas, x: i32, y: i32, width: i32, height: i32, right: bool) {
    let half = height as f32 / 2.0;
    for row in 0..height {
        let reach = 1.0 - (row as f32 + 0.5 - half).abs() / half;
        let length = (width as f32 * reach).round().max(1.0) as i32;
        let start = if right { x } else { x + width - length };
        canvas.rounded((start, y + row, length, 1), 0, WHITE);
    }
}

pub fn paint(
    canvas: &mut Canvas,
    font: Option<&crate::shell::theme::Font>,
    (width, height): (i32, i32),
    track: &Track,
    installed: bool,
    hover: Option<usize>,
) {
    let tone = track
        .cover
        .as_ref()
        .map_or([24, 54, 40], |cover| cover.tone);
    let deep = tone.map(|channel| (u16::from(channel) * 2 / 5) as u8);
    canvas.rounded((0, 0, width, height), 18, [deep[0], deep[1], deep[2], 242]);
    match &track.cover {
        Some(cover) if track.running => {
            let mut art = Canvas::new(COVER_SIDE as i32, COVER_SIDE as i32);
            art.image(
                &cover.pixels,
                (COVER_SIDE, COVER_SIDE),
                (0, 0, COVER_SIDE as i32, COVER_SIDE as i32),
            );
            canvas.blit(&art, (16, 16), 12);
        }
        _ => {
            canvas.rounded((16, 16, 104, 104), 12, [0, 0, 0, 90]);
            canvas.rounded((44, 44, 48, 48), 24, GREEN);
            for (row, inset) in [(58, 10), (67, 13), (76, 16)] {
                canvas.rounded((44 + inset, row, 48 - inset * 2, 4), 2, [0, 0, 0, 220]);
            }
        }
    }
    let Some(font) = font else {
        return;
    };
    let edge = width - 16;
    if !track.running {
        canvas.text(font, "Spotify", (LEFT, 42), edge, WHITE);
        let state = if installed {
            "Not playing"
        } else {
            "Not installed"
        };
        canvas.text(font, state, (LEFT, 66), edge, FAINT);
        if installed {
            let back = if hover == Some(0) {
                GREEN
            } else {
                [30, 215, 96, 200]
            };
            canvas.rounded(OPEN, 17, back);
            let label = "Open Spotify";
            let x = OPEN.0 + (OPEN.2 - theme::text_width(Some(font), label)) / 2;
            canvas.text(font, label, (x, OPEN.1 + 22), edge, [0, 0, 0, 255]);
        }
        return;
    }
    let title = if track.title.is_empty() {
        "Spotify"
    } else {
        &track.title
    };
    canvas.raw(font, title, (LEFT, 34), edge, WHITE);
    canvas.raw(font, &track.artist, (LEFT, 56), edge, FAINT);
    let bar = edge - LEFT;
    canvas.rounded((LEFT, 68, bar, 4), 2, [255, 255, 255, 60]);
    let filled = (bar as u64 * track.position.min(track.length)) / track.length.max(1);
    if filled >= 4 {
        canvas.rounded((LEFT, 68, filled as i32, 4), 2, GREEN);
    }
    let end = clock(track.length);
    canvas.text(font, &clock(track.position), (LEFT, 89), edge, FAINT);
    let x = edge - theme::text_width(Some(font), &end);
    canvas.text(font, &end, (x, 89), edge, FAINT);

    for (index, button) in [PREVIOUS, PLAY, NEXT].into_iter().enumerate() {
        let (x, y, side, _) = button;
        if index == 1 {
            let back = if hover == Some(1) {
                GREEN
            } else {
                [255, 255, 255, 46]
            };
            canvas.rounded(button, side / 2, back);
        } else if hover == Some(index) {
            canvas.rounded(button, side / 2, [255, 255, 255, 46]);
        }
        match index {
            0 => {
                canvas.rounded((x + 9, y + 9, 3, 12), 1, WHITE);
                triangle(canvas, x + 12, y + 9, 10, 12, false);
            }
            1 if track.playing => {
                canvas.rounded((x + 12, y + 11, 4, 14), 1, WHITE);
                canvas.rounded((x + 20, y + 11, 4, 14), 1, WHITE);
            }
            1 => triangle(canvas, x + 13, y + 11, 13, 14, true),
            _ => {
                triangle(canvas, x + 8, y + 9, 10, 12, true);
                canvas.rounded((x + 18, y + 9, 3, 12), 1, WHITE);
            }
        }
    }
}

impl Lume {
    pub fn player_app(&self) -> Option<&'static str> {
        PLAYERS
            .into_iter()
            .find(|id| self.shell.menu.find(id).is_some())
    }

    pub fn click_music(&mut self, at: Point<i32, Logical>) {
        let track = self.services.media.read(true);
        let Some(index) = hovered(&track, at) else {
            return;
        };
        if !track.running {
            if let Some(id) = self.player_app() {
                self.launch_app(id);
            }
            return;
        }
        media::control([Control::Previous, Control::PlayPause, Control::Next][index]);
    }
}
