use std::path::Path;
use std::time::{Duration, Instant};

use image::{RgbaImage, imageops};

use crate::gpu::Gpu;
use crate::interpolate::{self, Position};
use crate::scene::Scene;
use crate::{load, quality, save, warp};

const SIZE: (u32, u32) = (1280, 720);
/// The last ones are turns of the camera at a low frame rate.
const SPEEDS: [f32; 5] = [5.0, 20.0, 50.0, 100.0, 150.0];
const RUNS: usize = 5;
/// A recording seldom has its frames at even times, so each one is compared at the place that fits
/// it best.
const PLACES: [f32; 5] = [0.1, 0.3, 0.5, 0.7, 0.9];
/// The quality modes of Lume: the scale and whether the search is the lighter one.
const MODES: [(&str, u32, bool); 3] = [
    ("light", 50, true),
    ("half", 50, false),
    ("gpu", 100, false),
];

/// Frames that follow each other: the new one goes between the last two.
type Sequence = [RgbaImage; 4];
/// Creates a frame, and tells how long it took if the wall clock is not the right measure.
type Interpolate<'a> = Box<dyn FnMut(&Sequence, Position) -> Outcome + 'a>;
type Outcome = Result<(RgbaImage, Option<Duration>), String>;

/// Scores the generated middle frame of every scene against the exact one.
/// With `images`, also saves both there to compare by eye.
pub fn run(images: Option<&Path>) -> Result<(), String> {
    if let Some(folder) = images {
        std::fs::create_dir_all(folder)
            .map_err(|error| format!("{}: {error}", folder.display()))?;
    }
    println!("{}x{}, median of {RUNS} runs", SIZE.0, SIZE.1);
    println!("scene   px/frame  method  PSNR dB    SSIM  worst region   focus flicker      ms");
    let gpus = MODES.map(|(name, scale, light)| {
        let mut gpu = Gpu::new()?;
        gpu.set_scale(scale);
        gpu.set_light(light)?;
        Ok::<_, String>((name, gpu))
    });
    let mut methods: Vec<(&str, Interpolate)> = vec![
        (
            "blend",
            Box::new(|[.., a, b], at| Ok((interpolate::blend(a, b, at)?, None))),
        ),
        (
            "cpu",
            Box::new(|[.., a, b], at| Ok((warp::interpolate(a, b, at)?, None))),
        ),
    ];
    for gpu in gpus {
        match gpu {
            Ok((name, mut gpu)) => methods.push((
                name,
                Box::new(move |[first, second, a, b], at| {
                    // As in a game, it starts from the motion of the frames before.
                    gpu.interpolate(first, second, at)?;
                    gpu.follow(second, a, at)?;
                    let (frame, time) = gpu.follow(a, b, at)?;
                    Ok((frame, Some(time)))
                }),
            )),
            Err(error) => eprintln!("lume-framegen: GPU skipped: {error}"),
        }
    }
    for scene in Scene::ALL {
        for speed in SPEEDS {
            let frames = [-2.0, -1.0, 0.0, 1.0].map(|at| scene.render(SIZE, speed, at));
            let places = [0.25, 0.5, 0.75];
            let exact = places.map(|at| scene.render(SIZE, speed, at));
            let reference = &exact[1];
            let name = format!("{}-{speed}", scene.name());
            if let Some(folder) = images {
                save(reference, &folder.join(format!("{name}-reference.png")))?;
            }
            for (method, interpolate) in &mut methods {
                let (output, milliseconds) = measure(interpolate, &frames)?;
                let similarity = quality::ssim(&output, reference);
                let mut made = Vec::new();
                for at in places.into_iter().filter_map(Position::new) {
                    made.push(interpolate(&frames, at)?.0);
                }
                let flicker = quality::flicker(&made, &exact);
                let focus = scene
                    .focus(SIZE)
                    .map_or("-".into(), |(x, y, width, height)| {
                        let crop =
                            |image| imageops::crop_imm(image, x, y, width, height).to_image();
                        let focus = quality::ssim(&crop(&output), &crop(reference));
                        format!("{:.4}", focus.mean)
                    });
                println!(
                    "{:<8}{speed:>8}{method:>8}{:>9.2}{:>8.4}{:>14.4}{focus:>8}{flicker:>8.3}{milliseconds:>8.2}",
                    scene.name(),
                    quality::psnr(&output, reference),
                    similarity.mean,
                    similarity.worst_region,
                );
                if let Some(folder) = images {
                    save(&output, &folder.join(format!("{name}-{method}.png")))?;
                }
            }
        }
    }
    Ok(())
}

/// Prints what this card takes, in microseconds, for each quality mode: for the first frame
/// between two real ones and for each of the others. Lume picks its suggestion from it.
pub fn probe(size: (u32, u32), card: Option<(i64, i64)>) -> Result<(), String> {
    let mut gpu = Gpu::on(card)?;
    let [previous, next] = [0.0, 1.0].map(|at| Scene::Camera.render(size, 20.0, at));
    for (_, scale, light) in MODES {
        gpu.set_light(light)?;
        gpu.set_scale(scale);
        let mut times = [[Duration::ZERO; 5]; 2];
        // The clock of the card goes up with work, so the first ones do not count.
        for turn in 0..10 {
            let first = gpu.interpolate(&previous, &next, Position::MIDDLE)?.1;
            let other = gpu.another(Position::MIDDLE)?.1;
            times[0][turn % 5] = first;
            times[1][turn % 5] = other;
        }
        let [first, other] = times.map(|mut times| {
            times.sort();
            times[2].as_micros()
        });
        println!("{scale} {} {first} {other}", u8::from(light));
    }
    Ok(())
}

/// SSIM, PSNR, worst region and index of a frame.
type Score = (f64, f64, f64, usize);

/// Hides every other frame of a recording, generates it again from its neighbours and compares it
/// with the hidden one. The motion is twice that of the recording. The frames are PNG files, in the
/// order of their names.
pub fn score(folder: &Path, scale: u32) -> Result<(), String> {
    let fail = |error: std::io::Error| format!("{}: {error}", folder.display());
    let mut paths = std::fs::read_dir(folder)
        .map_err(fail)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(fail)?;
    paths.retain(|path| path.extension().is_some_and(|extension| extension == "png"));
    paths.sort();
    if paths.len() < 3 {
        return Err(format!("{}: needs 3 PNG frames", folder.display()));
    }

    let mut gpu = Gpu::new()
        .inspect_err(|error| eprintln!("lume-framegen: GPU skipped: {error}"))
        .ok();
    if let Some(gpu) = &mut gpu {
        gpu.set_scale(scale);
    }
    let mut results = ["blend", "motion"].map(|name| (name, Vec::<Score>::new()));
    let mut previous = load(&paths[0])?;
    for index in (1..paths.len() - 1).step_by(2) {
        let (reference, next) = (load(&paths[index])?, load(&paths[index + 1])?);
        let mut best = [None::<Score>; 2];
        for (turn, at) in PLACES.into_iter().filter_map(Position::new).enumerate() {
            let made = match &mut gpu {
                Some(gpu) if turn == 0 => gpu.follow(&previous, &next, at)?.0,
                Some(gpu) => gpu.another(at)?.0,
                None => warp::interpolate(&previous, &next, at)?,
            };
            let outputs = [interpolate::blend(&previous, &next, at)?, made];
            for (best, output) in best.iter_mut().zip(&outputs) {
                let similarity = quality::ssim(output, &reference);
                if best.is_none_or(|best| similarity.mean > best.0) {
                    let psnr = quality::psnr(output, &reference);
                    *best = Some((similarity.mean, psnr, similarity.worst_region, index));
                }
            }
        }
        for ((_, scores), best) in results.iter_mut().zip(best) {
            scores.extend(best);
        }
        previous = next;
    }

    println!("method  PSNR dB    SSIM  worst tenth  worst regions  worst frames");
    for (name, mut scores) in results {
        if scores.is_empty() {
            continue;
        }
        scores.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mean = |scores: &[Score]| {
            scores.iter().map(|score| score.0).sum::<f64>() / scores.len() as f64
        };
        // Equal frames have an infinite PSNR.
        let psnr = scores.iter().map(|score| score.1.min(60.0)).sum::<f64>() / scores.len() as f64;
        let region = scores.iter().map(|score| score.2).sum::<f64>() / scores.len() as f64;
        let worst: Vec<String> = scores
            .iter()
            .take(5)
            .map(|&(.., index)| {
                let name = paths[index].file_stem().unwrap_or_default();
                name.to_string_lossy().into_owned()
            })
            .collect();
        println!(
            "{name:<6}{psnr:>9.2}{:>8.4}{:>13.4}{region:>15.4}  {}",
            mean(&scores),
            mean(&scores[..scores.len().div_ceil(10)]),
            worst.join(" ")
        );
    }
    Ok(())
}

fn measure(interpolate: &mut Interpolate, frames: &Sequence) -> Result<(RgbaImage, f64), String> {
    let mut times = [0.0; RUNS];
    let mut output = None;
    for time in &mut times {
        let start = Instant::now();
        let (frame, measured) = interpolate(frames, Position::MIDDLE)?;
        *time = measured.unwrap_or_else(|| start.elapsed()).as_secs_f64() * 1000.0;
        output = Some(frame);
    }
    times.sort_by(f64::total_cmp);
    let output = output.ok_or("no runs")?;
    Ok((output, times[RUNS / 2]))
}
