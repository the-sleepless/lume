use std::{env, fs, path::PathBuf};

pub fn path(kind: &str, fallback: &str) -> PathBuf {
    let home = PathBuf::from(env::var("HOME").unwrap_or_else(|_| "/".into()));
    let key = format!("XDG_{kind}_DIR");
    if let Some(chosen) = env::var_os(&key)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
    {
        return chosen;
    }
    let config = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    let listed = fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
    find(&listed, &key, &home).unwrap_or_else(|| home.join(fallback))
}

fn find(listed: &str, key: &str, home: &std::path::Path) -> Option<PathBuf> {
    let value = listed.lines().find_map(|line| {
        line.trim()
            .strip_prefix(key)?
            .strip_prefix("=\"")?
            .strip_suffix('"')
    })?;
    match value.strip_prefix("$HOME/") {
        Some(rest) if !rest.is_empty() => Some(home.join(rest)),
        Some(_) => None,
        None => Some(PathBuf::from(value)).filter(|path| path.is_absolute()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn translated_folders_are_read() {
        let listed =
            "# comment\nXDG_DESKTOP_DIR=\"$HOME/Área de trabalho\"\nXDG_MUSIC_DIR=\"$HOME/\"\n";
        let home = Path::new("/home/a");
        let desktop = find(listed, "XDG_DESKTOP_DIR", home);
        assert_eq!(desktop, Some(home.join("Área de trabalho")));
        assert_eq!(find(listed, "XDG_MUSIC_DIR", home), None);
    }
}
