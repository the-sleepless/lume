use crate::i18n;
use crate::shell::pointer::clickable;
use smithay::input::pointer::CursorIcon;
use std::{
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use crate::core::wake::wake;
use crate::shell::theme::Sprite;
use crate::shell::theme::{BODY, Font};
use smithay::{
    input::{keyboard::Keysym, pointer::CursorImageStatus},
    reexports::calloop::channel,
    utils::{Logical, Physical, Point, Rectangle, SERIAL_COUNTER, Size},
};

use crate::{
    core::render,
    services::{
        attempts::{self, Attempts},
        face, logind, settings,
        users::{self, User},
    },
    shell::input::{Input, Style},
    shell::theme::{self, Canvas},
    state::Lume,
};

const MESSAGES: [&str; 12] = [
    "The lighthouse keeps watch while you rest.",
    "Small steps still move you forward.",
    "Have you had some water today?",
    "Good things take a quiet moment.",
    "Your work is safe. Take your time.",
    "Every night has a morning.",
    "Breathe in. Breathe out. Begin.",
    "Make something you are proud of.",
    "The sea is calm. You can be too.",
    "One thing at a time.",
    "Welcome back. The light is still on.",
    "Rest is part of the job.",
];
const SLIDE: f32 = 0.35;
const IDLE_AFTER: u64 = 60;
const WRONG: &str = "Wrong user name or password";
/// Who is signing in and the field under it.
const CARD: (i32, i32) = (400, 100);
const FIELD: (i32, i32) = (340, 46);
const FACE: i32 = 40;
const AVATAR: u32 = 80;

pub struct Lock {
    password: Input,
    message: String,
    blank_attempt: bool,
    checking: Option<mpsc::Receiver<Result<(), String>>>,
    user: User,
    face: Option<Vec<u8>>,
    attempts: Attempts,
    open: bool,
    changed: Instant,
    touched: Instant,
    seed: usize,
}

impl Lock {
    fn progress(&self) -> f32 {
        let elapsed = match settings::motion() {
            Some(speed) => self.changed.elapsed().as_secs_f32() / (SLIDE * speed),
            None => 1.0,
        };
        let eased = render::ease(elapsed.min(1.0));
        if self.open { eased } else { 1.0 - eased }
    }

    fn show(&mut self, open: bool) {
        if self.open != open {
            self.open = open;
            self.changed = Instant::now();
        }
        self.password.clear();
        if !open {
            self.message.clear();
        }
    }

    fn submit(&mut self) {
        let user = self.user.name.clone();
        if self.checking.is_some()
            || user.is_empty()
            || self.attempts.record(&user).wait(attempts::now()) > 0
        {
            return;
        }
        let password = self.password.take();
        self.blank_attempt = password.is_empty();
        let (sender, receiver) = mpsc::channel();
        self.checking = Some(receiver);
        self.message.clear();
        thread::spawn(move || {
            let result = match check(&user, &password) {
                Ok(true) => Ok(()),
                Ok(false) => Err(WRONG.into()),
                Err(error) => Err(i18n::fill(
                    "The password cannot be checked: {}",
                    &[&error.to_string()],
                )),
            };
            let _ = sender.send(result);
            wake();
        });
    }

    fn status(&self) -> (String, bool) {
        if self.checking.is_some() {
            return ("Checking".into(), false);
        }
        let record = self.attempts.record(&self.user.name);
        let wait = record.wait(attempts::now());
        if wait > 0 {
            let time = format!("{}:{:02}", wait / 60, wait % 60);
            return (
                i18n::fill("Too many attempts. Try again in {}", &[&time]),
                true,
            );
        }
        let left = record.left();
        if left < attempts::TRIES {
            let template = if left == 1 {
                "{} attempt left"
            } else {
                "{} attempts left"
            };
            let wrong = if self.message == WRONG {
                i18n::tr("Wrong password. ")
            } else {
                ""
            };
            let remaining = i18n::fill(template, &[&left.to_string()]);
            return (format!("{wrong}{remaining}"), true);
        }
        (self.message.clone(), true)
    }
}

fn check(user: &str, password: &str) -> std::io::Result<bool> {
    let mut child = Command::new("/usr/bin/unix_chkpwd")
        .args([user, "nullok"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(mut input) = child.stdin.take() {
        input.write_all(password.as_bytes())?;
        input.write_all(&[0])?;
    }
    Ok(child.wait()?.success())
}

fn session_attempts() -> Attempts {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state")));
    state.map_or_else(Attempts::default, |state| {
        Attempts::load(state.join("lume/attempts"))
    })
}

struct Areas {
    card: Rectangle<i32, Logical>,
    field: Rectangle<i32, Logical>,
    enter: Rectangle<i32, Logical>,
}

fn area(x: i32, y: i32, width: i32, height: i32) -> Rectangle<i32, Logical> {
    Rectangle::new((x, y).into(), (width, height).into())
}

/// The left edge of the column that holds the clock and the field.
fn column(screen: Size<i32, Logical>) -> i32 {
    if screen.w >= 1000 { 84 } else { 32 }
}

fn areas(screen: Size<i32, Logical>) -> Areas {
    let (x, y) = (column(screen), screen.h - 238);
    Areas {
        card: area(x, y, CARD.0, CARD.1),
        field: area(x, y + 54, FIELD.0, FIELD.1),
        enter: area(x + FIELD.0 - 40, y + 60, 34, 34),
    }
}

fn measure(font: &Font, value: &str, size: f32) -> i32 {
    theme::width_at(Some(font), size, i18n::tr(value))
}

/// Colors over the wallpaper, which follow how bright it is and not the theme.
#[derive(Clone, Copy)]
struct Ink {
    bright: bool,
    text: [u8; 4],
    dim: [u8; 4],
    warning: [u8; 4],
}

impl Ink {
    /// From the pixels of a small copy of the wallpaper, on the side where the
    /// column sits.
    fn over(pixels: Option<&[u8]>, width: usize) -> Self {
        let bright = pixels.is_some_and(|pixels| {
            let (mut sum, mut count) = (0.0, 0);
            for (index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
                if index % width < width * 2 / 5 {
                    sum += 0.2126 * pixel[0] as f32
                        + 0.7152 * pixel[1] as f32
                        + 0.0722 * pixel[2] as f32;
                    count += 1;
                }
            }
            count > 0 && sum / count as f32 > 135.0
        });
        if bright {
            Self {
                bright,
                text: [17, 48, 62, 255],
                dim: [52, 78, 94, 255],
                warning: [160, 45, 28, 255],
            }
        } else {
            Self {
                bright,
                text: [232, 240, 243, 255],
                dim: [176, 198, 208, 255],
                warning: [242, 132, 114, 255],
            }
        }
    }

    /// A wash from the left that keeps the column readable on any picture.
    fn dusk(&self, width: i32) -> Canvas {
        let (color, from, to) = if self.bright {
            ([240, 247, 249], 0.72, 0.0)
        } else {
            ([5, 17, 24], 0.62, 0.10)
        };
        let mut canvas = Canvas::plain(width, 1);
        for x in 0..width {
            let t = (x as f32 / (width as f32 * 0.62)).min(1.0);
            let alpha = ((from + (to - from) * t) * 255.0) as u8;
            canvas.blend(x, 0, [color[0], color[1], color[2], alpha], 1.0);
        }
        canvas
    }
}

impl Lume {
    pub fn lock(&mut self) {
        if self.shell.lock.is_some() {
            return;
        }
        self.close_flyout();
        self.shell.menu.open = false;
        self.shell.context = None;
        self.shell.screenshot = Default::default();
        self.services.notifications.popups.clear();
        self.window_arrived();
        self.cursor = CursorImageStatus::default_named();
        self.end_x11_grab();
        if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.set_focus(self, None, SERIAL_COUNTER.next_serial());
        }
        let name = std::env::var("USER").unwrap_or_default();
        let user = users::list()
            .into_iter()
            .find(|user| user.name == name)
            .unwrap_or_else(|| User::named(&name));
        let now = Instant::now();
        self.shell.lock = Some(Lock {
            password: Input::default(),
            message: String::new(),
            checking: None,
            blank_attempt: false,
            face: face::load(&user.name, AVATAR),
            user,
            attempts: session_attempts(),
            open: false,
            changed: now
                .checked_sub(std::time::Duration::from_secs(5))
                .unwrap_or(now),
            touched: now,
            seed: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.subsec_micros() as usize),
        });
    }

    pub fn watch_session(&mut self) {
        let (sender, receiver) = channel::channel();
        let registered = self.handle.insert_source(receiver, |event, _, state| {
            if let channel::Event::Msg(event) = event {
                state.session_event(event);
                wake();
            }
        });
        match registered {
            Ok(_) => logind::watch(move |event| {
                let _ = sender.send(event);
            }),
            Err(error) => eprintln!("suspend and lock requests are not heard: {error}"),
        }
    }

    fn session_event(&mut self, event: logind::Event) {
        match event {
            logind::Event::Lock => self.lock(),
            logind::Event::Suspending(inhibitor) => {
                if settings::LOCK_SLEEP.get() == 1 {
                    self.lock();
                    self.outputs.sleep_inhibitor = inhibitor;
                }
            }
            logind::Event::Resumed => {
                self.outputs.sleep_inhibitor = None;
                self.last_input = Instant::now();
            }
        }
    }

    pub fn lock_cursor(&self, position: Point<f64, Logical>) -> CursorIcon {
        let (Some(screen), Some(lock)) = (self.screen(), &self.shell.lock) else {
            return CursorIcon::Default;
        };
        let point = position.to_i32_floor::<i32>();
        if !lock.open || lock.checking.is_some() {
            return CursorIcon::Default;
        }
        let areas = areas(screen.size);
        if areas.field.contains(point) && !areas.enter.contains(point) {
            CursorIcon::Text
        } else {
            clickable(areas.enter.contains(point))
        }
    }

    pub fn click_lock(&mut self, position: Point<f64, Logical>, secondary: bool) {
        let Some(screen) = self.screen() else {
            return;
        };
        let Some(lock) = &mut self.shell.lock else {
            return;
        };
        lock.touched = Instant::now();
        let point = position.to_i32_floor::<i32>();
        if !lock.open {
            lock.show(true);
            return;
        }
        if lock.checking.is_some() {
            return;
        }
        let areas = areas(screen.size);
        if areas.enter.contains(point) && !secondary {
            lock.submit();
        } else if areas.field.contains(point) {
            let font = self.shell.art.font.as_ref();
            let style = Style {
                secret: true,
                search: false,
                focused: true,
            };
            let x = point.x - areas.field.loc.x;
            lock.password.click(font, x, areas.field.size.w, style);
            if secondary {
                self.offer_paste(point);
            }
        }
    }

    pub fn key_lock(&mut self, key: Keysym) {
        let (ctrl, shift) = self.modifiers();
        let Some(lock) = &mut self.shell.lock else {
            return;
        };
        lock.touched = Instant::now();
        if !lock.open {
            match key {
                Keysym::Return | Keysym::KP_Enter | Keysym::space => lock.show(true),
                _ => {}
            }
            return;
        }
        if lock.checking.is_some() {
            return;
        }
        match key {
            Keysym::Return | Keysym::KP_Enter => lock.submit(),
            Keysym::Escape if lock.password.is_empty() => lock.show(false),
            Keysym::Escape => lock.password.clear(),
            key => {
                let edit = lock.password.key(key, ctrl, shift, true);
                self.after_edit(edit);
            }
        }
    }

    pub fn paste_lock(&mut self, value: &str) {
        if let Some(lock) = &mut self.shell.lock
            && lock.checking.is_none()
        {
            if !lock.open {
                lock.show(true);
            }
            lock.touched = Instant::now();
            lock.password.insert(value);
        }
    }

    pub fn advance_lock(&mut self) {
        let Some(lock) = &mut self.shell.lock else {
            return;
        };
        if lock.open && lock.checking.is_none() && lock.touched.elapsed().as_secs() >= IDLE_AFTER {
            lock.show(false);
        }
        let Some(Ok(result)) = lock.checking.as_ref().map(mpsc::Receiver::try_recv) else {
            return;
        };
        lock.checking = None;
        let user = lock.user.name.clone();
        match result {
            Err(message) => {
                if message != WRONG {
                    lock.message = message;
                } else if lock.blank_attempt {
                    lock.message = "Type your password".into();
                } else {
                    lock.attempts.fail(&user, attempts::now());
                    lock.message = message;
                }
            }
            Ok(()) => {
                lock.attempts.succeed(&user);
                self.shell.lock = None;
                let top = self
                    .space
                    .elements()
                    .rev()
                    .find(|window| !crate::core::xwayland::unmanaged(window))
                    .cloned();
                self.focus(top);
            }
        }
    }

    pub fn lock_layers(
        &mut self,
        size: Size<i32, Physical>,
    ) -> Vec<(Sprite, Point<i32, Logical>, f32)> {
        let screen: Size<i32, Logical> = (size.w, size.h).into();
        let pointer = self
            .seat
            .get_pointer()
            .map(|pointer| pointer.current_location().to_i32_floor::<i32>())
            .unwrap_or_default();
        let status = self.services.monitor.read();
        let ink = Ink::over(self.shell.wallpapers.card((48, 27)), 48);
        let Some(lock) = &self.shell.lock else {
            return Vec::new();
        };
        let progress = lock.progress();
        let light = settings::light();
        let art = &mut self.shell.art;
        let mut layers = Vec::new();

        let x = column(screen);
        if progress > 0.0 {
            let lift = Point::from((0, ((1.0 - progress) * 16.0) as i32));
            let areas = areas(screen);
            let password = lock.password.clone();
            let typed = password.state(true);
            let full = lock.user.full.clone();
            let local = |inner: Rectangle<i32, Logical>| {
                let at = inner.loc - areas.card.loc;
                (at.x, at.y, inner.size.w, inner.size.h)
            };
            let (field, enter) = (local(areas.field), local(areas.enter));
            let over_enter = areas.enter.contains(pointer);
            let face = lock.face.as_deref();
            let key = format!(
                "lock-card-{full}-{typed}-{over_enter}-{}-{light}",
                ink.bright
            );
            let buffer = art.cached(key, CARD, |canvas, font, _| {
                let style = Style {
                    secret: true,
                    search: false,
                    focused: true,
                };
                canvas.rounded(field, 12, theme::raised());
                password.paint(canvas, font, field, "Password", style);
                canvas.primary(enter, 8, over_enter);
                canvas.glyph(
                    "arrow-right",
                    (enter.0 + 8, enter.1 + 8),
                    18,
                    theme::on_accent(),
                );
                let disc = (0, 0, FACE, FACE);
                canvas.rounded(disc, FACE / 2, theme::FACE);
                let Some(font) = font else {
                    return;
                };
                let strong = font.strong();
                match face {
                    Some(face) => canvas.image(face, (AVATAR, AVATAR), disc),
                    None => {
                        let initial: String =
                            full.chars().take(1).flat_map(char::to_uppercase).collect();
                        let at = (FACE - measure(&strong, &initial, 17.0)) / 2;
                        canvas.sized(&strong, 17.0, &initial, (at, 26), FACE, theme::WHITE);
                    }
                }
                canvas.sized(&strong, 16.0, &full, (FACE + 12, 26), 276, ink.text);
            });
            layers.push((buffer, areas.card.loc + lift, progress));
        }

        // The clock and the date stay where they are in both states.
        let (time, date) = (status.time.clone(), status.date.clone());
        let key = format!("lock-clock-{time}-{}", ink.bright);
        let buffer = art.cached(key, (520, 130), |canvas, font, _| {
            if let Some(font) = font {
                let (digits, half) = time.split_once(' ').unwrap_or((&time, ""));
                let thin = font.thin();
                canvas.sized(&thin, 118.0, digits, (0, 106), 520, ink.text);
                let after = measure(&thin, digits, 118.0) + 14;
                canvas.sized(font, 26.0, half, (after, 106), 520, ink.dim);
            }
        });
        layers.push((buffer, Point::from((x - 7, screen.h - 432)), 1.0));
        let key = format!("lock-date-{date}-{}", ink.bright);
        let buffer = art.cached(key, (520, 34), |canvas, font, _| {
            if let Some(font) = font {
                canvas.sized(font, 23.0, &date, (0, 24), 520, ink.text);
            }
        });
        layers.push((buffer, Point::from((x, screen.h - 312)), 1.0));

        if progress < 1.0 {
            let hint = "Press Enter, Space or click to sign in";
            let key = format!("lock-hint-{}", ink.bright);
            let buffer = art.cached(key, (460, 28), |canvas, font, _| {
                if let Some(font) = font {
                    canvas.sized(font, BODY, hint, (0, 19), 460, ink.dim);
                }
            });
            let at = Point::from((x, screen.h - 175));
            layers.push((buffer, at, 1.0 - progress));
        }

        // What went wrong takes the place of the phrase.
        let (message, warns) = lock.status();
        let (line, color) = if progress > 0.0 && !message.is_empty() {
            (message, if warns { ink.warning } else { ink.dim })
        } else {
            (MESSAGES[lock.seed % MESSAGES.len()].into(), ink.dim)
        };
        let key = format!("lock-message-{line}-{}-{}", ink.bright, warns);
        let buffer = art.cached(key, (520, 26), |canvas, font, _| {
            if let Some(font) = font {
                canvas.sized(font, 15.0, &line, (0, 18), 520, color);
            }
        });
        layers.push((buffer, Point::from((x, screen.h - 112)), 1.0));

        let (network, battery) = (status.network, status.battery.map(|battery| battery.0));
        let key = format!("lock-status-{network}-{battery:?}-{}", ink.bright);
        let buffer = art.cached(key, (120, 20), |canvas, font, _| {
            let mut x = 120 - 18;
            if let Some(level) = battery {
                if let Some(font) = font {
                    let value = format!("{level}%");
                    x = 120 - measure(font, &value, BODY);
                    canvas.sized(font, BODY, &value, (x, 15), 121, ink.text);
                }
                x -= 24;
                canvas.glyph("battery", (x, 1), 18, ink.text);
                x -= 36;
            }
            let icon = if network { "network" } else { "network-off" };
            canvas.glyph(icon, (x, 1), 18, ink.text);
        });
        layers.push((buffer, Point::from((screen.w - 146, 20)), 1.0));

        let small = (screen.w / 4).max(1);
        let key = format!("lock-dusk-{small}-{}", ink.bright);
        let buffer = art.cached(key, (small, 1), |canvas, _, _| *canvas = ink.dusk(small));
        layers.push((buffer.sized((screen.w, screen.h)), Point::from((0, 0)), 1.0));
        layers
    }
}
