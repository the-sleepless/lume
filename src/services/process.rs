use std::{io, process::Command, thread};

pub fn installed(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).exists()))
}

/// Whether this Lume is a window of another desktop.
pub fn nested() -> bool {
    ["WAYLAND_DISPLAY", "DISPLAY"]
        .iter()
        .any(|name| std::env::var_os(name).is_some())
}

pub trait Detach {
    fn detach(&mut self) -> io::Result<u32>;
}

impl Detach for Command {
    fn detach(&mut self) -> io::Result<u32> {
        let mut child = self.spawn()?;
        let id = child.id();
        thread::spawn(move || child.wait());
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, time::Duration};

    use super::*;

    #[test]
    fn a_finished_program_leaves_no_zombie() {
        let id = Command::new("true").detach().unwrap();
        let entry = format!("/proc/{id}/stat");
        let gone = (0..100).any(|_| {
            thread::sleep(Duration::from_millis(20));
            !fs::exists(&entry).unwrap_or(true)
        });
        assert!(gone);
    }
}
