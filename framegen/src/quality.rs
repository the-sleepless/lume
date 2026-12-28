use image::RgbaImage;

const WINDOW: usize = 8;
const STEP: usize = 4;
const REGION: usize = 64;

#[derive(Debug, Clone, Copy)]
pub struct Similarity {
    pub mean: f64,
    /// Lowest average among 64x64 regions: small artifacts vanish in the average of the whole frame.
    pub worst_region: f64,
}

/// Peak signal-to-noise ratio over RGB, in dB; infinite for equal images of the same size.
pub fn psnr(image: &RgbaImage, reference: &RgbaImage) -> f64 {
    assert_eq!(image.dimensions(), reference.dimensions());
    let squares: u64 = image
        .pixels()
        .zip(reference.pixels())
        .flat_map(|(a, b)| (0..3).map(move |channel| a.0[channel].abs_diff(b.0[channel])))
        .map(|difference| u64::from(difference).pow(2))
        .sum();
    let samples = f64::from(image.width()) * f64::from(image.height()) * 3.0;
    10.0 * (255.0 * 255.0 * samples / squares as f64).log10()
}

/// Structural similarity over luma, 8x8 windows every 4 pixels (the variant used by x264 and ffmpeg).
/// Both images need the same size, at least 8x8.
pub fn ssim(image: &RgbaImage, reference: &RgbaImage) -> Similarity {
    assert_eq!(image.dimensions(), reference.dimensions());
    let (width, height) = (image.width() as usize, image.height() as usize);
    assert!(width >= WINDOW && height >= WINDOW);
    let (a, b) = (luma(image), luma(reference));

    let columns = width.div_ceil(REGION);
    let mut regions = vec![(0.0, 0u32); columns * height.div_ceil(REGION)];
    for y in (0..=height - WINDOW).step_by(STEP) {
        for x in (0..=width - WINDOW).step_by(STEP) {
            let region = &mut regions[y / REGION * columns + x / REGION];
            region.0 += window_ssim(&a, &b, width, x, y);
            region.1 += 1;
        }
    }
    let (sum, count) = regions.iter().fold((0.0, 0), |total, region| {
        (total.0 + region.0, total.1 + region.1)
    });
    Similarity {
        mean: sum / f64::from(count),
        worst_region: regions
            .iter()
            .filter(|region| region.1 > 0)
            .map(|region| region.0 / f64::from(region.1))
            .fold(f64::INFINITY, f64::min),
    }
}

/// How much the error of consecutive frames changes, as the mean over luma: what stays wrong in the
/// same way is seen less than what comes and goes.
pub fn flicker(frames: &[RgbaImage], exact: &[RgbaImage]) -> f64 {
    assert_eq!(frames.len(), exact.len());
    let errors: Vec<Vec<f64>> = frames
        .iter()
        .zip(exact)
        .map(|(frame, exact)| {
            assert_eq!(frame.dimensions(), exact.dimensions());
            let pairs = luma(frame).into_iter().zip(luma(exact));
            pairs.map(|(a, b)| a - b).collect()
        })
        .collect();
    let changes = errors.windows(2).flat_map(|pair| {
        let pixels = pair[0].iter().zip(&pair[1]);
        pixels.map(|(a, b)| (a - b).abs())
    });
    let count = errors.iter().skip(1).map(Vec::len).sum::<usize>();
    changes.sum::<f64>() / count.max(1) as f64
}

fn window_ssim(a: &[f64], b: &[f64], stride: usize, x: usize, y: usize) -> f64 {
    const C1: f64 = (0.01 * 255.0) * (0.01 * 255.0);
    const C2: f64 = (0.03 * 255.0) * (0.03 * 255.0);
    const COUNT: f64 = (WINDOW * WINDOW) as f64;
    let (mut sum_a, mut sum_b, mut aa, mut bb, mut ab) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for row in y..y + WINDOW {
        let range = row * stride + x..row * stride + x + WINDOW;
        for (&a, &b) in a[range.clone()].iter().zip(&b[range]) {
            sum_a += a;
            sum_b += b;
            aa += a * a;
            bb += b * b;
            ab += a * b;
        }
    }
    let (mean_a, mean_b) = (sum_a / COUNT, sum_b / COUNT);
    let variances = (aa + bb - sum_a * mean_a - sum_b * mean_b) / (COUNT - 1.0);
    let covariance = (ab - sum_a * mean_b) / (COUNT - 1.0);
    (2.0 * mean_a * mean_b + C1) * (2.0 * covariance + C2)
        / ((mean_a * mean_a + mean_b * mean_b + C1) * (variances + C2))
}

fn luma(image: &RgbaImage) -> Vec<f64> {
    image
        .pixels()
        .map(|pixel| {
            let [r, g, b, _] = pixel.0.map(f64::from);
            0.2126 * r + 0.7152 * g + 0.0722 * b
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn pattern(size: u32) -> RgbaImage {
        RgbaImage::from_fn(size, size, |x, y| {
            let value = ((x * 37 + y * 91) % 200) as u8;
            Rgba([value, value, value, 255])
        })
    }

    #[test]
    fn equal_images_have_perfect_scores() {
        let image = pattern(128);
        let similarity = ssim(&image, &image);
        assert_eq!(psnr(&image, &image), f64::INFINITY);
        assert!((similarity.mean - 1.0).abs() < 1e-9);
        assert!((similarity.worst_region - 1.0).abs() < 1e-9);
    }

    #[test]
    fn psnr_matches_known_values() {
        let solid = |value| RgbaImage::from_pixel(8, 8, Rgba([value, value, value, 255]));
        assert!(psnr(&solid(0), &solid(255)).abs() < 1e-9);
        assert!((psnr(&solid(10), &solid(11)) - 48.1308).abs() < 1e-3);
    }

    #[test]
    fn a_steady_error_does_not_flicker() {
        let solid = |value| RgbaImage::from_pixel(8, 8, Rgba([value, value, value, 255]));
        let exact = [solid(100), solid(100), solid(100)];
        assert!(flicker(&[solid(110), solid(110), solid(110)], &exact).abs() < 1e-9);
        let changing = flicker(&[solid(100), solid(110), solid(100)], &exact);
        assert!((changing - 10.0).abs() < 1e-6);
    }

    #[test]
    fn worst_region_exposes_a_small_artifact() {
        let reference = pattern(512);
        let mut damaged = reference.clone();
        for y in 200..240 {
            for x in 200..240 {
                damaged.put_pixel(x, y, Rgba([128, 128, 128, 255]));
            }
        }
        let similarity = ssim(&damaged, &reference);
        assert!(similarity.mean > 0.98);
        assert!(similarity.worst_region < 0.75);
    }
}
