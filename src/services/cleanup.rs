//! Removes what programs left behind in `/tmp` and will never use again. Only
//! what is proved to be that: a folder or file of a known temporary kind, owned
//! by this user, that no process has open, runs from or listens on, untouched
//! for a day. Anything else stays, whatever it looks like.

use std::{
    collections::HashSet,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    thread,
    time::{Duration, SystemTime},
};

const OLD: Duration = Duration::from_secs(24 * 3600);
const EVERY: Duration = Duration::from_secs(3600);
/// Names that only a program makes, for itself, and leaves when it dies.
const LEFTOVERS: [&str; 5] = [
    ".org.chromium.Chromium.",
    ".com.google.Chrome.",
    "scoped_dir",
    "playwright-artifacts-",
    "vscode-typescript",
];

fn leftover(name: &str) -> bool {
    LEFTOVERS.iter().any(|start| name.starts_with(start))
}

/// Every path a process has open, mapped, as its folder or its program, and
/// every socket that is bound to one.
fn in_use() -> Option<Vec<PathBuf>> {
    let mut used = Vec::new();
    for process in fs::read_dir("/proc").ok()?.flatten() {
        let folder = process.path();
        if !process
            .file_name()
            .to_string_lossy()
            .bytes()
            .all(|byte| byte.is_ascii_digit())
        {
            continue;
        }
        for link in ["cwd", "exe", "root"] {
            used.extend(fs::read_link(folder.join(link)).ok());
        }
        for open in fs::read_dir(folder.join("fd"))
            .into_iter()
            .flatten()
            .flatten()
        {
            used.extend(fs::read_link(open.path()).ok());
        }
        let maps = fs::read_to_string(folder.join("maps")).unwrap_or_default();
        used.extend(
            maps.lines()
                .filter_map(|line| line.find('/').map(|at| PathBuf::from(&line[at..]))),
        );
        // A program may keep only the path, to read again later.
        let command = fs::read(folder.join("cmdline")).unwrap_or_default();
        used.extend(
            command
                .split(|&byte| byte == 0)
                .map(|part| String::from_utf8_lossy(part).into_owned())
                .filter_map(|part| part.find('/').map(|at| PathBuf::from(&part[at..]))),
        );
    }
    // Without this list a listening socket would look abandoned.
    let sockets = fs::read_to_string("/proc/net/unix").ok()?;
    used.extend(
        sockets
            .lines()
            .filter_map(|line| line.find('/').map(|at| PathBuf::from(&line[at..]))),
    );
    Some(used)
}

/// Whether all of it belongs to `user` and none of it changed lately.
fn abandoned(path: &Path, user: u32, now: SystemTime) -> bool {
    let Ok(data) = fs::symlink_metadata(path) else {
        return false;
    };
    let old = data
        .modified()
        .is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age >= OLD));
    if data.uid() != user || !old {
        return false;
    }
    !data.is_dir()
        || fs::read_dir(path).is_ok_and(|entries| {
            entries
                .into_iter()
                .all(|entry| entry.is_ok_and(|entry| abandoned(&entry.path(), user, now)))
        })
}

fn sweep(folder: &Path, used: &[PathBuf], now: SystemTime) -> HashSet<PathBuf> {
    let user = rustix::process::getuid().as_raw();
    let mut removed = HashSet::new();
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if !leftover(&entry.file_name().to_string_lossy())
            || used.iter().any(|other| other.starts_with(&path))
            || !abandoned(&path, user, now)
        {
            continue;
        }
        // A link is removed itself, never followed.
        let gone = if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        match gone {
            Ok(()) => {
                removed.insert(path);
            }
            Err(error) => eprintln!("cannot remove {}: {error}", path.display()),
        }
    }
    removed
}

/// Sweeps every hour for as long as Lume runs.
pub fn start() {
    thread::spawn(|| {
        loop {
            thread::sleep(EVERY);
            if let Some(used) = in_use() {
                sweep(Path::new("/tmp"), &used, SystemTime::now());
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_old_leftovers_nobody_uses_are_removed() {
        let folder = std::env::temp_dir().join(format!("lume-sweep-{}", std::process::id()));
        for name in ["scoped_dirA", "scoped_dirB", "my-notes"] {
            fs::create_dir_all(folder.join(name)).unwrap();
            fs::write(folder.join(name).join("file"), "x").unwrap();
        }
        let used = [folder.join("scoped_dirB/file")];
        assert!(sweep(&folder, &used, SystemTime::now()).is_empty());
        let later = SystemTime::now() + OLD * 2;
        let removed = sweep(&folder, &used, later);
        assert_eq!(removed, HashSet::from([folder.join("scoped_dirA")]));
        assert!(folder.join("my-notes/file").is_file());
        fs::remove_dir_all(folder).unwrap();
    }
}
