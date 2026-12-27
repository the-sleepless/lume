use std::{
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, TryRecvError},
};

use smithay::input::keyboard::Keysym;

use crate::{
    services::{
        apps, desktop,
        launchers::{self, Launcher},
        picker, settings,
    },
    shell::input::{Input, Style},
    shell::{
        flyout::{Action, Kind, Look, Painter},
        theme,
    },
    state::Lume,
};

pub const SIZE: (i32, i32) = (460, 454);

const LABELS: [&str; 5] = ["Name", "Description", "Command", "Arguments", "Icon"];
const ICON: usize = 4;

#[derive(Clone, Copy, PartialEq)]
pub enum Press {
    Field(usize),
    Terminal,
    Browse,
    Save,
}

#[derive(Clone)]
pub enum Place {
    Menu,
    Panel(u32),
    Desktop,
}

#[derive(Clone)]
enum Subject {
    App(Option<String>, Place),
    File(PathBuf),
    NewFile,
}

pub struct Editor {
    subject: Subject,
    fields: [Input; 5],
    terminal: bool,
    focus: usize,
    pub picking: Option<picker::Choice>,
    error: Option<String>,
    pub revision: u64,
}

impl Editor {
    fn launcher(&self) -> Launcher {
        let [name, description, command, arguments, icon] =
            self.fields.clone().map(|mut field| field.take());
        Launcher {
            name,
            description,
            command,
            arguments,
            icon,
            terminal: self.terminal,
        }
    }
}

const TOP: i32 = 60;
const FIELD: i32 = 58;

pub fn paint(p: &mut Painter, editor: &Editor, width: i32, height: i32) {
    let title = if matches!(editor.subject, Subject::App(Some(_), _) | Subject::File(_)) {
        "Edit launcher"
    } else {
        "New launcher"
    };
    p.header(title, "pencil", width);
    let pick = p.measure("Picker") + 30;
    for (index, label) in LABELS.iter().enumerate() {
        let y = TOP + index as i32 * FIELD;
        p.caption(label, 20, y + 12, width);
        let wide = if index == ICON {
            width - 40 - pick - 52
        } else {
            width - 40
        };
        let style = Style {
            focused: editor.focus == index,
            ..Style::default()
        };
        let press = Action::Launcher(Press::Field(index));
        p.input(
            (20, y + 18, wide, 34),
            &editor.fields[index],
            "",
            style,
            press,
        );
    }
    let y = TOP + ICON as i32 * FIELD + 18;
    let left = width - 20 - pick;
    p.preview(editor.fields[ICON].text(), (left - 42, y + 1));
    let browse = Action::Launcher(Press::Browse);
    p.button((left, y, pick, 34), "Picker", browse, Look::Plain);
    p.toggle(
        (20, TOP + LABELS.len() as i32 * FIELD + 2, width - 40, 40),
        "Run in a terminal",
        editor.terminal,
        Action::Launcher(Press::Terminal),
    );
    let save = p.measure("Save") + 44;
    if let Some(error) = &editor.error {
        p.text(error, 20, height - 28, width - 32 - save, theme::alarm());
    }
    p.button(
        (width - 20 - save, height - 50, save, 34),
        "Save",
        Action::Launcher(Press::Save),
        Look::Primary,
    );
}

impl Lume {
    /// The file chooser is a window, which the editor would cover: it steps
    /// aside until the choice is made.
    pub fn picking_icon(&self) -> bool {
        self.shell
            .editor
            .as_ref()
            .is_some_and(|editor| editor.picking.is_some())
    }

    pub fn edit_launcher(&mut self, id: &str) {
        let apps = apps::list();
        if let Some(app) = apps.iter().find(|app| app.id == id) {
            let subject = Subject::App(Some(app.id.clone()), Place::Menu);
            self.open_editor(subject, Some(app));
        }
    }

    pub fn new_launcher(&mut self, place: Place) {
        let subject = match place {
            Place::Desktop => Subject::NewFile,
            place => Subject::App(None, place),
        };
        self.open_editor(subject, None);
    }

    pub fn edit_desktop_launcher(&mut self, path: &Path) {
        if let Some(app) = apps::read(path) {
            self.open_editor(Subject::File(path.to_path_buf()), Some(&app));
        }
    }

    fn open_editor(&mut self, subject: Subject, app: Option<&apps::App>) {
        let fields = app.as_ref().map_or_else(Default::default, |app| {
            let (command, arguments) = launchers::split(&app.exec);
            [
                app.name.clone(),
                app.description.clone(),
                command,
                arguments,
                app.icon.clone(),
            ]
            .map(Input::new)
        });
        let panel = match subject {
            Subject::App(_, Place::Panel(panel)) => Some(panel),
            _ => None,
        };
        self.close_flyout();
        self.toggle_flyout(Kind::Launcher, panel);
        self.shell.editor = Some(Editor {
            subject,
            fields,
            terminal: app.is_some_and(|app| app.terminal),
            focus: 0,
            picking: None,
            error: None,
            revision: 0,
        });
    }

    pub fn press_launcher(&mut self, press: Press) {
        let Some(editor) = &mut self.shell.editor else {
            return;
        };
        editor.revision += 1;
        match press {
            Press::Field(index) => editor.focus = index,
            Press::Terminal => editor.terminal = !editor.terminal,
            Press::Browse => match self.choose_picture(&picker::WITH_VECTORS) {
                Ok(choice) => {
                    if let Some(editor) = &mut self.shell.editor {
                        editor.picking = Some(choice);
                    }
                }
                Err(error) => {
                    if let Some(editor) = &mut self.shell.editor {
                        editor.error = Some(error);
                    }
                }
            },
            Press::Save => self.save_launcher(),
        }
    }

    pub fn key_launcher(&mut self, key: Keysym) {
        let (ctrl, shift) = self.modifiers();
        let Some(editor) = &mut self.shell.editor else {
            return;
        };
        editor.revision += 1;
        match key {
            Keysym::Escape => self.close_flyout(),
            Keysym::Tab | Keysym::Down => editor.focus = (editor.focus + 1) % LABELS.len(),
            Keysym::ISO_Left_Tab | Keysym::Up => {
                editor.focus = (editor.focus + LABELS.len() - 1) % LABELS.len();
            }
            Keysym::Return | Keysym::KP_Enter => self.save_launcher(),
            key => {
                let edit = editor.fields[editor.focus].key(key, ctrl, shift, false);
                self.after_edit(edit);
            }
        }
    }

    pub fn advance_launcher(&mut self) {
        let Some(editor) = &mut self.shell.editor else {
            return;
        };
        let answer = match editor.picking.as_ref().map(Receiver::try_recv) {
            None | Some(Err(TryRecvError::Empty)) => return,
            Some(Err(TryRecvError::Disconnected)) => None,
            Some(Ok(result)) => Some(result),
        };
        editor.picking = None;
        editor.revision += 1;
        match answer {
            Some(Ok(path)) => editor.fields[ICON] = Input::new(path),
            Some(Err(error)) => editor.error = Some(error),
            // Closed without choosing.
            None => {}
        }
    }

    pub fn paste_launcher(&mut self, value: &str) {
        if let Some(editor) = &mut self.shell.editor {
            editor.fields[editor.focus].insert(value);
            editor.revision += 1;
        }
    }

    pub fn click_launcher_field(&mut self, x: i32, width: i32) {
        let font = self.shell.art.font.as_ref();
        if let Some(editor) = &mut self.shell.editor {
            editor.fields[editor.focus].click(font, x, width, Style::default());
            editor.revision += 1;
        }
    }

    fn save_launcher(&mut self) {
        let Some(editor) = &mut self.shell.editor else {
            return;
        };
        let (subject, launcher) = (editor.subject.clone(), editor.launcher());
        let result = match &subject {
            Subject::App(id, _) => launchers::save(id.as_deref(), &launcher).map(Some),
            Subject::File(path) => {
                launchers::save_file(&desktop::directory(), Some(path), &launcher).map(|()| None)
            }
            Subject::NewFile => {
                launchers::save_file(&desktop::directory(), None, &launcher).map(|()| None)
            }
        };
        match result {
            Ok(id) => {
                self.close_flyout();
                match (subject, id) {
                    (Subject::App(None, Place::Panel(panel)), Some(id)) => {
                        self.launchers_changed();
                        self.pin_to(Some(panel), &id);
                    }
                    (Subject::App(..), _) => self.launchers_changed(),
                    (Subject::NewFile, _) => self.show_desktop_icons(true),
                    (Subject::File(_), _) => self.refresh_desktop(),
                }
            }
            Err(error) => editor.error = Some(error.to_string()),
        }
    }

    pub fn show_desktop_icons(&mut self, shown: bool) {
        settings::DESKTOP_ICONS.set(usize::from(shown));
        self.persist();
        self.refresh_desktop();
    }

    pub fn restore_desktop_launcher(&mut self, path: &Path) {
        if let Err(error) = launchers::restore_file(path) {
            eprintln!("failed to restore {}: {error}", path.display());
        }
        self.refresh_desktop();
    }

    pub fn restore_launcher(&mut self, id: &str) {
        let created = launchers::origin(id) == launchers::Origin::Created;
        if let Err(error) = launchers::restore(id) {
            eprintln!("failed to restore {id}: {error}");
            return;
        }
        if created {
            self.unpin(id);
        }
        self.launchers_changed();
    }

    pub fn launchers_changed(&mut self) {
        self.shell.menu.reload();
        self.shell.art.reset();
    }
}
