//! Why the session ended: written to the standard error and to a file, since
//! a display manager may keep neither.

use std::{
    backtrace::Backtrace,
    env, fs,
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

/// Where the reason for the last crashes is kept.
pub fn log_path() -> Option<PathBuf> {
    let state = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(env::var_os("HOME")?).join(".local/state")))?;
    Some(state.join("lume/crash.log"))
}

/// Past this size the log starts over.
const LARGEST: u64 = 256 * 1024;

fn append(path: &PathBuf, report: &str) -> io::Result<()> {
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)?;
    }
    let full = fs::metadata(path).is_ok_and(|file| file.len() > LARGEST);
    let mut file = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(!full)
        .truncate(full)
        .mode(0o600)
        .open(path)?;
    file.write_all(report.as_bytes())
}

pub fn record(reason: &str) {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs());
    let report = format!(
        "lume {} at unix time {seconds}: {reason}\n{}\n",
        env!("CARGO_PKG_VERSION"),
        Backtrace::force_capture()
    );
    eprint!("{report}");
    if let Some(path) = log_path()
        && let Err(error) = append(&path, &report)
    {
        eprintln!("the crash log cannot be written: {error}");
    }
}

/// Records every panic, on any thread.
pub fn watch() {
    std::panic::set_hook(Box::new(|info| record(&info.to_string())));
}
