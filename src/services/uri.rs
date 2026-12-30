//! Files as `text/uri-list` carries them, which drops and the clipboard share.

use std::{
    ffi::OsString,
    fmt::Write,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

/// The files of a list, `most` at most. Lines that are not local files are left out.
pub fn files(list: &str, most: usize) -> Vec<PathBuf> {
    list.lines()
        .filter_map(|line| line.trim().strip_prefix("file://"))
        .filter_map(|uri| uri.find('/').map(|at| &uri[at..]))
        .map(|path| {
            let mut bytes = Vec::new();
            let mut rest = path.as_bytes();
            while let Some((&first, tail)) = rest.split_first() {
                let code = (first == b'%')
                    .then(|| tail.get(..2))
                    .flatten()
                    .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
                match code {
                    Some(byte) => {
                        bytes.push(byte);
                        rest = &tail[2..];
                    }
                    None => {
                        bytes.push(first);
                        rest = tail;
                    }
                }
            }
            PathBuf::from(OsString::from_vec(bytes))
        })
        .take(most)
        .collect()
}

pub fn of(path: &Path) -> String {
    let mut uri = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            uri.push(byte as char);
        } else {
            let _ = write!(uri, "%{byte:02X}");
        }
    }
    uri
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_survives_the_way_to_a_list_and_back() {
        let path = PathBuf::from("/home/a b/relatório #1.txt");
        let list = format!("# comment\r\n{}\r\nhttps://example.org/x\r\n", of(&path));
        assert_eq!(files(&list, 10), [path]);
    }

    #[test]
    fn uri_lists_become_paths() {
        let list = "# comment\r\nfile:///tmp/a%20b.desktop\r\nhttps://example.com/x\r\nfile://host/bin/100%\r\n";
        assert_eq!(
            files(list, 8),
            [
                PathBuf::from("/tmp/a b.desktop"),
                PathBuf::from("/bin/100%")
            ]
        );
    }
}
