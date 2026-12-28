use image::RgbaImage;

/// Position of a generated frame, strictly between the previous (0) and the next (1) one.
#[derive(Debug, Clone, Copy)]
pub struct Position(f32);

impl Position {
    pub const MIDDLE: Self = Self(0.5);

    pub fn new(value: f32) -> Option<Self> {
        (value > 0.0 && value < 1.0).then_some(Self(value))
    }

    pub fn value(self) -> f32 {
        self.0
    }
}

pub fn same_size(previous: &RgbaImage, next: &RgbaImage) -> Result<(), String> {
    let (a, b) = (previous.dimensions(), next.dimensions());
    if a != b {
        return Err(format!(
            "frame sizes differ: {}x{} and {}x{}",
            a.0, a.1, b.0, b.1
        ));
    }
    Ok(())
}

/// Weighted average of the two frames. It ignores motion: moving objects ghost.
pub fn blend(previous: &RgbaImage, next: &RgbaImage, at: Position) -> Result<RgbaImage, String> {
    same_size(previous, next)?;
    // Fixed point: the weights add up to 256.
    let weight = (at.0 * 256.0).round() as u32;
    let mut output = previous.clone();
    for (out, &to) in output.iter_mut().zip(next.iter()) {
        *out = ((u32::from(*out) * (256 - weight) + u32::from(to) * weight + 128) >> 8) as u8;
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn solid(width: u32, value: u8) -> RgbaImage {
        RgbaImage::from_pixel(width, 2, Rgba([value; 4]))
    }

    #[test]
    fn middle_is_the_average() {
        let output = blend(&solid(2, 0), &solid(2, 255), Position::MIDDLE).unwrap();
        assert_eq!(output, solid(2, 128));
    }

    #[test]
    fn position_weights_the_frames() {
        let at = Position::new(0.25).unwrap();
        let output = blend(&solid(2, 0), &solid(2, 200), at).unwrap();
        assert_eq!(output, solid(2, 50));
    }

    #[test]
    fn rejects_different_sizes() {
        assert!(blend(&solid(2, 0), &solid(3, 0), Position::MIDDLE).is_err());
    }

    #[test]
    fn rejects_positions_outside_the_interval() {
        for value in [0.0, 1.0, -1.0, f32::NAN] {
            assert!(Position::new(value).is_none());
        }
    }
}
