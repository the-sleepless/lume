use super::*;

pub const TOAST_TIME: f32 = 3.0;

pub(super) const TOAST_IN: f32 = 0.28;

pub(super) const TOAST_OUT: f32 = 0.35;

pub fn toast_phase(elapsed: f32, animated: bool) -> Option<(f32, i32)> {
    if elapsed >= TOAST_TIME {
        return None;
    }
    if !animated {
        return Some((1.0, 0));
    }
    let entering = (elapsed / TOAST_IN).min(1.0);
    let leaving = ((TOAST_TIME - elapsed) / TOAST_OUT).min(1.0);
    let shown = 1.0 - (1.0 - entering.min(leaving)).powi(3);
    Some((shown, ((1.0 - shown) * 26.0).round() as i32))
}

pub fn paint_toast(
    canvas: &mut Canvas,
    font: Option<&Font>,
    (width, height): (i32, i32),
    (message, ok): (&str, bool),
    (shown, drop): (f32, i32),
) {
    let fade = |mut color: [u8; 4]| {
        color[3] = (color[3] as f32 * shown) as u8;
        color
    };
    let toast = (theme::text_width(font, message) + 62).min(width - 40);
    let area = ((width - toast) / 2, height - 56 + drop, toast, 38);
    canvas.glow(area, 12, 8, fade(theme::shade(110)));
    canvas.rounded(area, 12, fade(theme::raised()));
    canvas.ring(area, 12, 1, fade(theme::edge()));
    if ok {
        canvas.rounded((area.0 + 18, area.1 + 15, 8, 8), 4, fade(theme::good()));
    } else {
        canvas.glyph(
            "warning",
            (area.0 + 13, area.1 + 10),
            18,
            fade(theme::alarm()),
        );
    }
    if let Some(font) = font {
        let at = (area.0 + 40, area.1 + 24);
        canvas.text(font, message, at, area.0 + toast - 12, fade(text()));
    }
}
