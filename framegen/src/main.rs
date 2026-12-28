mod bench;
mod generator;
mod gpu;
mod interpolate;
mod motion;
mod parallel;
mod protocol;
mod quality;
mod record;
mod scene;
mod serve;
mod warp;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use generator::Generator;
use image::{ImageFormat, ImageReader, RgbaImage};
use interpolate::Position;

const USAGE: &str = "usage: lume-framegen <previous.png> <next.png> <output.png> [--at 0.5]
       lume-framegen bench [images folder]
       lume-framegen score <frames folder> [scale, 25 to 150]
       lume-framegen serve [major:minor], started by Lume
       lume-framegen probe <width>x<height> [major:minor], started by Lume";

struct Arguments {
    previous: PathBuf,
    next: PathBuf,
    output: PathBuf,
    at: Position,
}

fn parse(arguments: impl IntoIterator<Item = OsString>) -> Result<Arguments, String> {
    let mut paths = Vec::new();
    let mut at = Position::MIDDLE;
    let mut arguments = arguments.into_iter();
    while let Some(argument) = arguments.next() {
        if argument == "--at" {
            at = arguments
                .next()
                .and_then(|value| value.to_str()?.parse().ok())
                .and_then(Position::new)
                .ok_or("--at takes a number above 0 and below 1")?;
        } else {
            paths.push(PathBuf::from(argument));
        }
    }
    let [previous, next, output]: [PathBuf; 3] = paths.try_into().map_err(|_| USAGE)?;
    Ok(Arguments {
        previous,
        next,
        output,
        at,
    })
}

fn load(path: &Path) -> Result<RgbaImage, String> {
    let mut reader =
        ImageReader::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    reader.set_format(ImageFormat::Png);
    let decoded = reader
        .decode()
        .map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(decoded.into_rgba8())
}

fn save(image: &RgbaImage, path: &Path) -> Result<(), String> {
    image
        .save_with_format(path, ImageFormat::Png)
        .map_err(|error| format!("{}: {error}", path.display()))
}

fn run(arguments: Arguments) -> Result<(), String> {
    let previous = load(&arguments.previous)?;
    let next = load(&arguments.next)?;
    let mut generator = Generator::new();
    let start = Instant::now();
    let output = generator.generate(&previous, &next, arguments.at)?;
    let elapsed = start.elapsed();
    save(&output, &arguments.output)?;
    println!(
        "interpolated {}x{} on the {} in {:.2} ms",
        output.width(),
        output.height(),
        generator.device(),
        elapsed.as_secs_f64() * 1000.0
    );
    Ok(())
}

fn start(arguments: &[OsString]) -> Result<(), String> {
    match arguments {
        [command] if command == "bench" => bench::run(None),
        [command, folder] if command == "bench" => bench::run(Some(Path::new(folder))),
        [command] if command == "serve" => serve::run(None),
        [command, card] if command == "serve" => serve::run(card.to_str()),
        [command, folder] if command == "score" => bench::score(Path::new(folder), 100),
        [command, folder, scale] if command == "score" => {
            let scale = scale.to_str().and_then(|scale| scale.parse().ok());
            bench::score(Path::new(folder), scale.ok_or("the scale is a number")?)
        }
        [command, size, card @ ..] if command == "probe" => {
            let size = size.to_str().and_then(|size| {
                let (width, height) = size.split_once('x')?;
                Some((width.parse().ok()?, height.parse().ok()?))
            });
            let card = match card {
                [] => None,
                [card] => Some(
                    card.to_str()
                        .and_then(serve::number)
                        .ok_or("the card is given as major:minor")?,
                ),
                _ => return Err(USAGE.into()),
            };
            bench::probe(size.ok_or("the size is given as 1920x1080")?, card)
        }
        _ => run(parse(arguments.iter().cloned())?),
    }
}

fn main() -> ExitCode {
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    match start(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("lume-framegen: {error}");
            ExitCode::FAILURE
        }
    }
}
