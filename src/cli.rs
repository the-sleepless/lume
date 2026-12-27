//! The command line.

use std::ffi::OsString;

pub const HELP: &str = "\
Lume, the Zzzyra desktop.

Usage: lume [TERMINAL]
       lume --help | --version

  TERMINAL           program used by the terminal shortcut and launcher
  --help             print this text
  --version          print the version";

#[derive(PartialEq, Debug)]
pub enum Mode {
    Session {
        terminal: Option<String>,
    },
    /// Run by the watcher of a session that ended.
    RestoreAppearance,
    Help,
    Version,
}

pub fn parse(arguments: impl IntoIterator<Item = OsString>) -> Result<Mode, String> {
    let mut arguments = arguments.into_iter();
    let first = arguments.next();
    if let Some(extra) = arguments.next() {
        return Err(format!("unexpected argument: {}", extra.to_string_lossy()));
    }
    let Some(first) = first else {
        return Ok(Mode::Session { terminal: None });
    };
    let first = first
        .into_string()
        .map_err(|_| "the argument is not valid UTF-8".to_string())?;
    Ok(match first.as_str() {
        "--restore-appearance" => Mode::RestoreAppearance,
        "--help" | "-h" => Mode::Help,
        "--version" | "-V" => Mode::Version,
        option if option.starts_with('-') => return Err(format!("unknown option: {option}")),
        "" => return Err("the terminal name is empty".to_string()),
        _ => Mode::Session {
            terminal: Some(first),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(arguments: &[&str]) -> Result<Mode, String> {
        parse(arguments.iter().map(OsString::from))
    }

    #[test]
    fn a_terminal_is_kept_and_unknown_options_are_refused() {
        assert_eq!(run(&[]), Ok(Mode::Session { terminal: None }));
        let foot = Mode::Session {
            terminal: Some("foot".into()),
        };
        assert_eq!(run(&["foot"]), Ok(foot));
        assert!(run(&["--greeter"]).is_err());
        assert_eq!(run(&["--version"]), Ok(Mode::Version));
        assert!(run(&["--verbose"]).is_err());
        assert!(run(&["foot", "kitty"]).is_err());
    }
}
