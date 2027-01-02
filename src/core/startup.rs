use std::{
    io,
    os::unix::process::CommandExt,
    path::Path,
    process::{Child, Command, Stdio},
};

use crate::services::process::Detach;
use crate::{
    services::{appearance, apps, autoinject, autostart, cleanup, launching, settings},
    state::Lume,
};

impl Lume {
    pub fn share_environment(&mut self) {
        match std::env::current_exe().and_then(|lume| watch_session_end("systemctl", &lume)) {
            Ok(watcher) => self.environment_watcher = Some(watcher),
            Err(error) => eprintln!("the next session may see this one: {error}"),
        }
        appearance::remember();
        appearance::sync(settings::beacon(), settings::light());
        let mut command = self.client_command("sh");
        command.args([
            "-c",
            "dbus-update-activation-environment --systemd WAYLAND_DISPLAY XDG_CURRENT_DESKTOP \
             KDE_SESSION_VERSION XDG_SESSION_TYPE ${QT_QPA_PLATFORMTHEME:+QT_QPA_PLATFORMTHEME} \
             && systemctl --user try-restart xdg-desktop-portal.service \
             plasma-xdg-desktop-portal-kde.service",
        ]);
        if let Err(error) = command.detach() {
            eprintln!("portals will not see this session: {error}");
        }
    }

    /// Waits for the watcher, so the next session does not start before it ends.
    pub fn withdraw_environment(&mut self) {
        let Some(mut watcher) = self.environment_watcher.take() else {
            return;
        };
        drop(watcher.stdin.take());
        if let Err(error) = watcher.wait() {
            eprintln!("the next session may see this one: {error}");
        }
    }

    pub fn share_display(&self) {
        if self.environment_watcher.is_none() || self.x11_display.is_none() {
            return;
        }
        let mut command = self.client_command("dbus-update-activation-environment");
        command.args(["--systemd", "DISPLAY"]);
        if let Err(error) = command.detach() {
            eprintln!("services will not see the X11 display: {error}");
        }
    }

    /// Opens the wallet with the login password, as Plasma does.
    pub fn unlock_wallet(&self) {
        const INIT: &str = "/usr/lib/pam_kwallet_init";
        if Path::new(INIT).is_file()
            && let Err(error) = self.client_command(INIT).detach()
        {
            eprintln!("the wallet will ask for its password: {error}");
        }
    }

    pub fn start_polkit_agent(&self) {
        const AGENT: &str = "/usr/lib/polkit-kde-authentication-agent-1";
        if let Err(error) = self.client_command(AGENT).detach() {
            eprintln!("administrator passwords cannot be asked: {error}");
        }
    }

    /// Writes again how applications open for the programs that are not Lume.
    /// Reading the applications' programs takes a while, so in a thread.
    pub fn publish_launching(&self) {
        self.refresh_injection_refusals();
        if settings::ACCESSIBLE.get() != 0 {
            self.services.elements.listen();
        }
        std::thread::spawn(|| {
            if let Err(error) = launching::publish(&apps::list()) {
                eprintln!("other programs open applications without your arguments: {error}");
            }
        });
    }

    pub fn run_autostart(&mut self) {
        self.publish_launching();
        cleanup::start();
        if let Err(error) = self.client_command("xdg-user-dirs-update").detach() {
            eprintln!("personal folders were not created: {error}");
        }
        for entry in autostart::entries()
            .into_iter()
            .filter(|entry| entry.enabled)
        {
            let id = entry
                .id
                .trim_start_matches("xdg:")
                .trim_start_matches("cmd:")
                .trim_end_matches(".desktop");
            let file = format!("{id}.desktop");
            // Added commands are not applications, so no arguments are added to
            // them; nor to an entry named unlike its application.
            let (id, exec) = if entry.id.starts_with("xdg:") && self.shell.menu.has(&file) {
                (id.to_string(), launching::command(&file, &entry.command))
            } else {
                with_libraries(id, &entry.command)
            };
            let mut command = self.app_command(&id, "sh");
            command.args(["-c", &exec]);
            if let Err(error) = command.detach() {
                eprintln!("failed to start {}: {error}", entry.name);
            }
        }
    }
}

/// A startup command with the libraries of the application it opens, and the id
/// it then runs as. Without one, the command and `id` as they are.
fn with_libraries(id: &str, command: &str) -> (String, String) {
    let receivers = autoinject::receivers();
    let opened = (!receivers.is_empty()).then(apps::list).and_then(|apps| {
        apps.iter()
            .filter(|app| receivers.contains(autoinject::bare(&app.id)))
            .find(|app| launching::same_application(command, &app.exec))
            .map(|app| autoinject::bare(&app.id).to_string())
    });
    match opened {
        Some(app) => {
            let exec = autoinject::preloaded(&app, command.to_string());
            (app, exec)
        }
        None => (id.to_string(), command.to_string()),
    }
}

/// The user's service manager outlives the session, and a portal left running
/// keeps serving it, so the next desktop cannot open applications. A separate
/// process cleans up because it also sees Lume crash or be killed: its input
/// closes however Lume ends.
fn watch_session_end(systemctl: &str, lume: &Path) -> io::Result<Child> {
    const SCRIPT: &str = "trap '' HUP INT TERM
        read -r _
        \"$0\" --user --no-block stop xdg-desktop-portal.service \
            xdg-desktop-portal-gtk.service plasma-xdg-desktop-portal-kde.service
        \"$0\" --user unset-environment WAYLAND_DISPLAY DISPLAY XDG_CURRENT_DESKTOP \
            KDE_SESSION_VERSION XDG_SESSION_TYPE QT_QPA_PLATFORMTHEME
        \"$1\" --restore-appearance";
    Command::new("sh")
        .args(["-c", SCRIPT, systemctl])
        .arg(lume)
        .stdin(Stdio::piped())
        .process_group(0)
        .spawn()
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt};

    use super::*;

    #[test]
    fn the_session_is_withdrawn_once_lume_is_gone() {
        let directory = std::env::temp_dir().join(format!("lume-watcher-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let log = directory.join("log");
        let fake = directory.join("systemctl");
        let script = format!("#!/bin/sh\necho \"$*\" >>'{}'\n", log.display());
        fs::write(&fake, script).unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();

        let mut watcher = watch_session_end(fake.to_str().unwrap(), &fake).unwrap();
        assert!(!log.exists());
        drop(watcher.stdin.take());
        assert!(watcher.wait().unwrap().success());

        let calls = fs::read_to_string(&log).unwrap();
        assert!(calls.contains("stop xdg-desktop-portal.service"));
        assert!(calls.contains("unset-environment WAYLAND_DISPLAY"));
        assert!(calls.contains("--restore-appearance"));
        fs::remove_dir_all(directory).unwrap();
    }
}
