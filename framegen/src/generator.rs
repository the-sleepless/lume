use image::RgbaImage;

use crate::gpu::Gpu;
use crate::interpolate::{Position, same_size};
use crate::warp;

/// Creates frames on the GPU, and on the CPU from the first time that the GPU fails.
pub struct Generator {
    gpu: Option<Gpu>,
}

impl Generator {
    pub fn new() -> Self {
        let gpu = Gpu::new().inspect_err(|error| report(error)).ok();
        Self { gpu }
    }

    pub fn device(&self) -> &'static str {
        if self.gpu.is_some() { "GPU" } else { "CPU" }
    }

    pub fn generate(
        &mut self,
        previous: &RgbaImage,
        next: &RgbaImage,
        at: Position,
    ) -> Result<RgbaImage, String> {
        same_size(previous, next)?;
        if let Some(gpu) = &mut self.gpu {
            match gpu.interpolate(previous, next, at) {
                Ok((frame, _)) => return Ok(frame),
                Err(error) => {
                    report(&error);
                    self.gpu = None;
                }
            }
        }
        warp::interpolate(previous, next, at)
    }
}

fn report(error: &str) {
    eprintln!("lume-framegen: using the CPU: {error}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Scene;

    #[test]
    fn continues_on_the_cpu_when_the_gpu_fails() {
        // Too large for any GPU, and small enough for the CPU.
        let frame = RgbaImage::from_pixel(70_000, 1, image::Rgba([9, 9, 9, 255]));
        let mut generator = Generator::new();
        let output = generator.generate(&frame, &frame, Position::MIDDLE);
        assert_eq!(output.unwrap(), frame);
        assert_eq!(generator.device(), "CPU");

        let small = Scene::Object.render((64, 64), 0.0, 0.0);
        let output = generator.generate(&small, &small, Position::MIDDLE);
        assert_eq!(output.unwrap(), small);
    }
}
