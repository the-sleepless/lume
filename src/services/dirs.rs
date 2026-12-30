//! The user's folders, as the XDG specification places them, so that every part
//! of Lume reads and writes in the same ones. A variable that is empty or not an
//! absolute path counts as unset.

use std::{env, ffi::OsString, path::PathBuf};

pub fn home() -> PathBuf {
    absolute(env::var_os("HOME")).unwrap_or_else(|| "/".into())
}

fn absolute(value: Option<OsString>) -> Option<PathBuf> {
    value.map(PathBuf::from).filter(|path| path.is_absolute())
}

fn folder(variable: &str, fallback: &str) -> PathBuf {
    absolute(env::var_os(variable)).unwrap_or_else(|| home().join(fallback))
}

pub fn config() -> PathBuf {
    folder("XDG_CONFIG_HOME", ".config")
}

pub fn data() -> PathBuf {
    folder("XDG_DATA_HOME", ".local/share")
}

pub fn state() -> PathBuf {
    folder("XDG_STATE_HOME", ".local/state")
}

pub fn cache() -> PathBuf {
    folder("XDG_CACHE_HOME", ".cache")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_absolute_paths_count() {
        assert_eq!(absolute(Some("".into())), None);
        assert_eq!(absolute(Some("relative/path".into())), None);
        assert_eq!(absolute(Some("/a".into())), Some("/a".into()));
    }
}
