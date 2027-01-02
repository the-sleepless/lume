use crate::core::wake::wake;
use crate::i18n;
use crate::services::userdirs;
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
};

pub const PICTURES: &[&str] = &["png", "jpg", "jpeg", "webp"];
pub const WITH_VECTORS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "svg"];

pub type Choice = mpsc::Receiver<Result<String, String>>;

fn filter(extensions: &[&str]) -> String {
    let patterns: Vec<String> = extensions
        .iter()
        .flat_map(|extension| {
            [
                format!("*.{extension}"),
                format!("*.{}", extension.to_uppercase()),
            ]
        })
        .collect();
    i18n::fill("Images ({})", &[&patterns.join(" ")])
}

pub fn allowed(path: &str, extensions: &[&str]) -> bool {
    let path = Path::new(path);
    path.is_absolute()
        && path.is_file()
        && path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|found| extensions.iter().any(|one| found.eq_ignore_ascii_case(one)))
}

/// A dialog for a shared library, whose name can end in a version.
pub fn open_library(dialog: Command) -> Result<Choice, String> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    choose(
        dialog,
        "Choose a library",
        home.into(),
        i18n::fill("Libraries ({})", &["*.so *.so.*"]),
        |path| {
            let path = Path::new(path);
            path.is_absolute() && path.is_file()
        },
        "That is not a file",
    )
}

pub fn open(
    dialog: Command,
    title: &str,
    extensions: &'static [&'static str],
) -> Result<Choice, String> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    let pictures = userdirs::path("PICTURES", "Pictures");
    let start = if pictures.is_dir() {
        pictures
    } else {
        home.into()
    };
    choose(
        dialog,
        title,
        start,
        filter(extensions),
        move |path| allowed(path, extensions),
        "That file is not a supported image",
    )
}

fn choose(
    mut dialog: Command,
    title: &str,
    start: PathBuf,
    filter: String,
    accepts: impl Fn(&str) -> bool + Send + 'static,
    refusal: &'static str,
) -> Result<Choice, String> {
    let child = dialog
        .args(["--title", i18n::tr(title), "--getopenfilename"])
        .arg(start)
        .arg(filter)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| format!("The file chooser (kdialog) could not start: {error}"))?;
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let Ok(output) = child.wait_with_output() else {
            return;
        };
        let text = String::from_utf8_lossy(&output.stdout);
        let path = text.strip_suffix('\n').unwrap_or(&text);
        if !output.status.success() || path.is_empty() {
            return;
        }
        let result = if accepts(path) && !path.contains('\n') {
            Ok(path.to_string())
        } else {
            Err(refusal.to_string())
        };
        let _ = sender.send(result);
        wake();
    });
    Ok(receiver)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_existing_images_are_accepted() {
        assert!(!allowed("relative.png", PICTURES));
        assert!(!allowed("/etc/passwd", PICTURES));
        assert!(!allowed("/does/not/exist.png", PICTURES));
        assert!(filter(PICTURES).contains("*.png *.PNG"));
    }
}
