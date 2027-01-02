//! The "Auto inject" page: its window, where a library is checked before it is
//! kept, and the switch.

use std::sync::{Arc, mpsc};

use super::*;
use crate::services::autoinject::{self, Check, Event, Kind};

/// The window that adds a library to one application.
pub struct Dialog {
    /// Desktop file of the application.
    pub app: String,
    pub name: String,
    pub icon: String,
    exec: String,
    terminal: bool,
    /// The library as chosen, shown in the field.
    pub path: String,
    pub lines: Vec<(Kind, String)>,
    /// How far the check is, from 0 to 100.
    pub progress: u32,
    pub checking: Option<Check>,
    /// The file's name and the bytes that passed.
    pub passed: Option<(String, Arc<Vec<u8>>)>,
    pub failed: bool,
    picking: Option<picker::Choice>,
    pub saving: Option<mpsc::Receiver<bool>>,
    /// Lines scrolled up from the end of the log.
    pub scroll: usize,
    /// Lines that fit, as last painted, and how many there are.
    pub rows: usize,
    pub total: usize,
}

impl Dialog {
    /// Apply works only for a library that passed and is not being saved.
    pub fn ready(&self) -> bool {
        self.passed.is_some() && self.saving.is_none()
    }

    pub fn wheel(&mut self, up: bool) {
        let most = self.total.saturating_sub(self.rows);
        self.scroll = if up {
            (self.scroll + 3).min(most)
        } else {
            self.scroll.saturating_sub(3)
        };
    }
}

impl Lume {
    pub(super) fn open_injection(&mut self, app: &str) {
        let list = apps::list();
        let (Some(entry), Some(prefs)) = (list.iter().find(|entry| entry.id == app), self.prefs())
        else {
            return;
        };
        prefs.inject = Some(Dialog {
            app: entry.id.clone(),
            name: entry.name.clone(),
            icon: entry.icon.clone(),
            exec: entry.exec.clone(),
            terminal: entry.terminal,
            path: String::new(),
            lines: Vec::new(),
            progress: 0,
            checking: None,
            passed: None,
            failed: false,
            picking: None,
            saving: None,
            scroll: 0,
            rows: 1,
            total: 0,
        });
        prefs.cursor = None;
        prefs.revision += 1;
    }

    pub(super) fn click_injection(&mut self, act: Act) {
        match act {
            Act::InjectSwitch(on) => {
                let verb = if on { "library-on" } else { "library-off" };
                self.change_injection(vec![verb.to_string()]);
            }
            Act::InjectRemove(app) => {
                self.change_injection(vec!["library-forget".to_string(), app]);
            }
            Act::InjectChoose => {
                let chooser = picker::open_library(self.client_command("kdialog"));
                let Some(prefs) = self.prefs() else {
                    return;
                };
                match chooser {
                    Ok(choice) => {
                        if let Some(dialog) = &mut prefs.inject {
                            dialog.picking = Some(choice);
                        }
                    }
                    Err(error) => prefs.notify(error, false),
                }
            }
            Act::InjectCancel => {
                if let Some(prefs) = self.prefs() {
                    // Dropping the window ends a test that is still running.
                    prefs.inject = None;
                    prefs.cursor = None;
                }
            }
            Act::InjectApply => {
                let Some(dialog) = self.prefs().and_then(|prefs| prefs.inject.as_mut()) else {
                    return;
                };
                if !dialog.ready() {
                    return;
                }
                if let Some((name, bytes)) = &dialog.passed {
                    dialog.saving = Some(autoinject::keep(&dialog.app, name, bytes.clone()));
                }
            }
            _ => {}
        }
        if let Some(prefs) = self.prefs() {
            prefs.revision += 1;
        }
    }

    fn change_injection(&mut self, arguments: Vec<String>) {
        let job = autoinject::change(arguments);
        if let Some(prefs) = self.prefs() {
            prefs.inject_job = Some(job);
        }
    }

    /// Copies the chosen library and checks it, opening a test of the
    /// application.
    fn check_library(&mut self, path: String) {
        let Some(dialog) = self.prefs().and_then(|prefs| prefs.inject.as_ref()) else {
            return;
        };
        let (app, name, exec, terminal) = (
            dialog.app.clone(),
            dialog.name.clone(),
            dialog.exec.clone(),
            dialog.terminal,
        );
        let file = path.rsplit('/').next().unwrap_or_default().to_string();
        let staged = autoinject::trial_path(&file);
        let allowed = if terminal {
            Err("An application that runs in a terminal cannot be tested".to_string())
        } else {
            self.injection_refusal(&app, &exec).map_err(str::to_string)
        };
        let bare = autoinject::bare(&app).to_string();
        let mut trial = self.app_command(&bare, "env");
        trial
            .arg(format!("LD_PRELOAD={}", {
                // With the system's, as it will be when it opens for real.
                let mut paths: Vec<_> = autoinject::system()
                    .into_iter()
                    .filter(|(listed, _)| *listed == bare)
                    .map(|(_, path)| path)
                    .collect();
                paths.push(staged.clone());
                autoinject::joined(&paths)
            }))
            .args(["sh", "-c"])
            .arg(format!("exec {}", launching::with_arguments(&app, &exec)));
        // The log puts it inside sentences, where it is not translated by itself.
        let shown = crate::i18n::tr(&name).to_string();
        let check = autoinject::check(path.clone().into(), staged, shown, allowed, trial);
        if let Some(dialog) = self.prefs().and_then(|prefs| prefs.inject.as_mut()) {
            dialog.path = path;
            dialog.checking = Some(check);
            dialog.passed = None;
            dialog.failed = false;
            dialog.lines.clear();
            dialog.progress = 0;
            dialog.scroll = 0;
        }
    }

    pub(super) fn advance_injection(&mut self) {
        let mut changed = false;
        let mut picked = None;
        let mut saved = None;
        let mut switched = false;
        let Some(prefs) = self.prefs() else {
            return;
        };
        if let Some(job) = &prefs.inject_job
            && !matches!(job.try_recv(), Err(mpsc::TryRecvError::Empty))
        {
            prefs.inject_job = None;
            switched = true;
        }
        if let Some(dialog) = &mut prefs.inject {
            if let Some(picking) = &dialog.picking {
                match picking.try_recv() {
                    Ok(result) => {
                        dialog.picking = None;
                        picked = Some(result);
                    }
                    Err(mpsc::TryRecvError::Disconnected) => dialog.picking = None,
                    Err(mpsc::TryRecvError::Empty) => {}
                }
            }
            let events: Vec<Event> = dialog
                .checking
                .as_ref()
                .map(|check| check.events.try_iter().collect())
                .unwrap_or_default();
            for event in events {
                changed = true;
                match event {
                    Event::Line(kind, text) => dialog.lines.push((kind, text)),
                    Event::Progress(percent) => dialog.progress = percent,
                    Event::Passed(bytes) => {
                        let name = dialog.path.rsplit('/').next().unwrap_or_default();
                        dialog.passed = Some((name.to_string(), bytes));
                        dialog.checking = None;
                    }
                    Event::Failed => {
                        dialog.failed = true;
                        dialog.checking = None;
                    }
                }
            }
            if let Some(saving) = &dialog.saving
                && let Ok(done) = saving.try_recv()
            {
                dialog.saving = None;
                saved = Some(done);
                changed = true;
            }
        }
        match saved {
            Some(true) => {
                prefs.inject = None;
                prefs.notify("The library will load when the application opens", true);
                switched = true;
            }
            Some(false) => prefs.notify("The library was not saved", false),
            None => {}
        }
        match picked {
            Some(Ok(path)) => self.check_library(path),
            Some(Err(error)) => {
                if let Some(prefs) = self.prefs() {
                    prefs.notify(error, false);
                }
            }
            None => {}
        }
        if switched {
            self.publish_launching();
            if let Some(prefs) = self.prefs() {
                prefs.load();
            }
        }
        if changed && let Some(prefs) = self.prefs() {
            prefs.revision += 1;
        }
        self.refresh_injection_rows();
    }

    /// Which listed applications get nothing, for the page to say so.
    fn refresh_injection_rows(&mut self) {
        if self
            .prefs()
            .is_none_or(|prefs| prefs.page != page::INJECTION)
        {
            return;
        }
        let refused: Vec<String> = autoinject::libraries()
            .into_iter()
            .map(|(app, _)| app)
            .chain(autoinject::system().into_iter().map(|(app, _)| app))
            .filter(|app| {
                let file = format!("{app}.desktop");
                apps::list()
                    .iter()
                    .find(|entry| entry.id == file)
                    .is_none_or(|entry| self.injection_refusal(&entry.id, &entry.exec).is_err())
            })
            .collect();
        if let Some(prefs) = self.prefs()
            && prefs.cache.refused != refused
        {
            prefs.cache.refused = refused;
            prefs.revision += 1;
        }
    }
}
