//! Frame generation for the application the user marked, while it fills a
//! monitor. `lume-framegen`, another process, makes the frames; here they are
//! copied for it and shown at their time. Nothing waits for that process: if it
//! is late or ends, the game's own frames are shown.

mod hold;
#[path = "../../../framegen/src/protocol.rs"]
mod protocol;
mod stats;
mod timeline;

use std::{
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use rustix::net::{AddressFamily, RecvFlags, SocketFlags, SocketType, socketpair};
use smithay::{
    backend::{
        allocator::{
            Allocator, Buffer, Fourcc, Modifier,
            dmabuf::{AsDmabuf, Dmabuf},
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
        },
        drm::DrmDeviceFd,
        renderer::{
            Bind, ImportDma, Renderer,
            damage::OutputDamageTracker,
            element::{
                AsRenderElements, Id, Kind, surface::WaylandSurfaceRenderElement,
                texture::TextureRenderElement, utils::RescaleRenderElement,
            },
            gles::{GlesRenderer, GlesTexture},
            utils::{
                Buffer as GameBuffer, CommitCounter, RendererSurfaceStateUserData,
                with_renderer_surface_state,
            },
        },
    },
    desktop::Window,
    reexports::calloop::{
        Interest, LoopHandle, Mode as Polling, PostAction, RegistrationToken, generic::Generic,
        ping::Ping,
    },
    reexports::wayland_server::Resource,
    utils::{Logical, Physical, Point, Rectangle, Size, Transform},
};

use self::{
    hold::Hold,
    protocol::{Message, Plane, receive, send},
    stats::Stats,
    timeline::{Gate, Meter, Mode, Picture, Rates, Timeline, inputs, outputs},
};
use crate::{
    core::{
        render::Element,
        wake,
        xwayland::{surface_of, unmanaged},
    },
    i18n,
    services::{apps::App, process::Detach, rules, settings},
    shell::{decor::title_and_app, theme},
    state::Lume,
};

const PROGRAM: &str = "lume-framegen";
/// How long the result of the shortcut stays on the screen.
const NOTICE: Duration = Duration::from_millis(1500);
/// Starting a card's drivers takes a while; much longer means that it hangs.
const START: Duration = Duration::from_secs(10);

type Place = Point<i32, Logical>;
/// Where a monitor is, its size and its refresh rate.
pub type Monitor = (Place, Size<i32, Physical>, f64);

#[derive(Default)]
pub struct Framegen {
    session: Option<Session>,
    /// The game it was turned on for. Each game starts without it.
    active: Option<Window>,
    counter: Option<Counter>,
    /// What the shortcut just did, shown for a moment.
    told: Option<(bool, Instant)>,
    /// The card of the session, for the generator to use the same.
    pub card: Option<u64>,
    /// Tells the backend that the game drew.
    pub arrival: Option<Ping>,
}

/// What a session is made for. Another game or monitor needs another session;
/// one takes other settings as it runs.
#[derive(Clone, PartialEq)]
struct Wanted {
    window: Window,
    place: Place,
    size: Size<i32, Physical>,
    refresh: f64,
    tuning: Tuning,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Tuning {
    rates: Rates,
    /// Infinite without a limit.
    limit: f64,
    /// The number of the mode in `QUALITIES`.
    quality: usize,
    /// Shown frames that wait, to absorb a late one.
    queue: usize,
    synced: bool,
    /// The game waits for its buffers, not for its frame callbacks.
    early: bool,
}

impl Tuning {
    fn new(value: impl Fn(&'static settings::Setting) -> usize, refresh: f64) -> Self {
        let limit = if value(&settings::FRAMEGEN_LIMITED) == 1 {
            value(&settings::FRAMEGEN_LIMIT) as f64
        } else {
            f64::INFINITY
        };
        let mode = match value(&settings::FRAMEGEN_MODE) {
            0 => Mode::Fixed(value(&settings::FRAMEGEN_TIMES) as u32 + 2),
            _ => Mode::Adaptive,
        };
        let target = value(&settings::FRAMEGEN_TARGET) as f64;
        let synced = value(&settings::FRAMEGEN_VSYNC) == 1;
        Self {
            rates: Rates::new(mode, limit, target, synced.then_some(refresh)),
            limit,
            quality: value(&settings::FRAMEGEN_QUALITY),
            queue: value(&settings::FRAMEGEN_QUEUE),
            synced,
            early: value(&settings::FRAMEGEN_EARLY) == 1 && limit.is_finite(),
        }
    }

    fn search(&self) -> Search {
        QUALITIES[self.quality.min(QUALITIES.len() - 1)]
    }

    fn hold(&self, now: Instant) -> Option<Hold<GameBuffer>> {
        self.early.then(|| Hold::new(self.limit, now))
    }
}

impl Wanted {
    fn same_game(&self, other: &Self) -> bool {
        // The queue decides how much memory is shared.
        let of = |wanted: &Self| {
            let Self {
                place,
                size,
                refresh,
                ..
            } = *wanted;
            (place, size, refresh, wanted.tuning.queue)
        };
        self.window == other.window && of(self) == of(other)
    }

    /// For the log.
    fn told(&self) -> String {
        let Self {
            size,
            refresh,
            tuning,
            ..
        } = self;
        let game = if tuning.limit.is_finite() {
            format!("up to {} FPS", tuning.limit)
        } else {
            "no limit".into()
        };
        let output = match tuning.rates.mode {
            Mode::Fixed(times) => format!("{times}x"),
            Mode::Adaptive => format!("aiming at {:.0} FPS", tuning.rates.output),
        };
        format!(
            "{}x{} at {refresh:.0} Hz, game {game}, {output}, {}, queue {}, VSync {}{}",
            size.w,
            size.h,
            settings::FRAMEGEN_QUALITY.options[tuning.quality],
            tuning.queue,
            if tuning.synced { "on" } else { "off" },
            if tuning.early { ", less delay" } else { "" },
        )
    }
}

/// Counts what the marked game draws, with frames made for it or not.
struct Counter {
    window: Window,
    place: Place,
    look: Vec<CommitCounter>,
    real: Meter,
    /// The numbers on the screen, real and shown, and when they were counted.
    numbers: ((u32, u32), Instant),
}

enum Phase {
    /// The process is starting.
    Starting,
    /// It said which layouts of memory it takes.
    Hello(Vec<u64>),
    /// It is looking at the memory.
    Offered,
    Working,
}

struct Frame {
    memory: Dmabuf,
    texture: GlesTexture,
}

struct Session {
    wanted: Wanted,
    phase: Phase,
    started: Instant,
    socket: OwnedFd,
    source: RegistrationToken,
    handle: LoopHandle<'static, Lume>,
    inputs: Vec<Frame>,
    outputs: Vec<Frame>,
    timeline: Timeline,
    /// The picture on the screen, with an identity for each time it changes.
    shown: Option<(Picture, Id)>,
    /// What the window looked like when it was last copied.
    copied: Vec<CommitCounter>,
    /// When the window last changed, if that was not copied yet.
    arrived: Option<Instant>,
    /// Which frames of the game are used, and when it may draw another.
    used: Gate,
    callbacks: Gate,
    hold: Option<Hold<GameBuffer>>,
    made: Meter,
    stats: Stats,
    /// Since when the process is changing its settings.
    tuning: Option<Instant>,
}

impl Drop for Session {
    fn drop(&mut self) {
        // The process ends when the socket closes.
        self.handle.remove(self.source);
    }
}

impl Session {
    fn working(&self) -> bool {
        matches!(self.phase, Phase::Working)
    }

    /// Takes other settings without stopping.
    fn tune(&mut self, tuning: Tuning, now: Instant) -> std::io::Result<()> {
        let before = std::mem::replace(&mut self.wanted.tuning, tuning);
        let quality = before.quality != tuning.quality;
        self.stats.about(self.wanted.told());
        self.used = Gate::new(tuning.rates.real, now);
        self.callbacks = Gate::new(tuning.limit, now);
        self.hold = tuning.hold(now);
        self.timeline.retune(tuning.rates, now);
        // One that was not told its settings yet hears of these in the setup.
        if quality && matches!(self.phase, Phase::Offered | Phase::Working) {
            let Search { scale, light } = tuning.search();
            let message = Message::Tune { scale, light };
            send(&self.socket, &message, &[])?;
            self.tuning = Some(now);
        } else if self.tuning.is_none() {
            self.timeline.resume();
        }
        Ok(())
    }

    fn frame(&self, picture: Picture) -> Option<&Frame> {
        match picture {
            Picture::Real(slot) => self.inputs.get(slot),
            Picture::Made(slot) => self.outputs.get(slot),
        }
    }
}

/// How the monitor of a session is driven.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pace {
    /// Time between two pictures.
    pub period: Duration,
    /// How long before the picture is shown it is put together.
    pub ahead: Duration,
    /// Pictures do not wait for the refresh.
    pub tearing: bool,
}

/// Time to put a picture together before the refresh takes it.
const READY: Duration = Duration::from_millis(7);

fn pace_of(refresh: Duration, step: Option<Duration>) -> Pace {
    match step {
        Some(period) => Pace {
            period,
            ahead: Duration::ZERO,
            tearing: true,
        },
        None => Pace {
            period: refresh,
            ahead: refresh.min(READY),
            tearing: false,
        },
    }
}

impl Framegen {
    /// Only for the monitor with the game; the others go on as always.
    pub fn pace(&self, place: Place, refresh: Duration) -> Pace {
        match self.session_at(place) {
            Some(session) => {
                let step = (!session.wanted.tuning.synced).then(|| session.timeline.step());
                pace_of(refresh, step)
            }
            None => Pace {
                period: refresh,
                ahead: refresh,
                tearing: false,
            },
        }
    }

    fn session_at(&self, place: Place) -> Option<&Session> {
        self.session
            .as_ref()
            .filter(|session| session.working() && session.wanted.place == place)
    }

    /// Whether the game needs to be told to draw at another rate than that of
    /// the monitor.
    fn limits(session: &Session) -> bool {
        let Tuning { limit, synced, .. } = session.wanted.tuning;
        !synced || limit < session.wanted.refresh - 1.0
    }

    pub fn busy(&self) -> bool {
        self.session.is_some()
    }

    pub fn is_on(&self, window: &Window) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| session.working() && &session.wanted.window == window)
    }

    /// Whether the game may start another frame now. Asking takes its turn.
    pub fn may_draw(&mut self) -> bool {
        let Some(session) = self.session.as_mut().filter(|session| session.working()) else {
            return true;
        };
        session.hold.is_some() || !Self::limits(session) || session.callbacks.pass(Instant::now())
    }

    /// When there will be something else to show.
    pub fn next_due(&self) -> Option<Instant> {
        let session = self.session.as_ref().filter(|session| session.working())?;
        let turn = session.hold.as_ref().and_then(Hold::next);
        session.timeline.next_due().into_iter().chain(turn).min()
    }
}

/// The rates the settings give on a monitor.
pub fn rates(value: impl Fn(&'static settings::Setting) -> usize, refresh: f64) -> (f64, f64) {
    let rates = Tuning::new(value, refresh).rates;
    (rates.real, rates.output)
}

/// The name an application of the list is marked with: its windows', if known.
pub fn key_of(app: &App) -> String {
    if app.wm_class.is_empty() {
        app.id.trim_end_matches(".desktop").to_string()
    } else {
        app.wm_class.clone()
    }
}

/// What suits this card and monitor, as settings and their values. Measures the
/// card, which takes some seconds.
pub fn recommend(
    size: (i32, i32),
    refresh: f64,
    card: Option<u64>,
) -> Result<Vec<(&'static settings::Setting, usize)>, String> {
    let program = program().ok_or("lume-framegen is not installed")?;
    let mut command = Command::new(program);
    command.arg("probe").arg(format!("{}x{}", size.0, size.1));
    if let Some(card) = card {
        command.arg(number_of(card));
    }
    let output = command.output().map_err(|error| error.to_string())?;
    if !output.status.success() {
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
        return Err("This card cannot generate frames".into());
    }
    let costs = costs(&String::from_utf8_lossy(&output.stdout));
    suggest(&costs, refresh).ok_or_else(|| "This card cannot generate frames".into())
}

/// How motion is searched: at which size, in hundredths of the frame, and whether
/// fewer motions are tried.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Search {
    scale: u32,
    light: bool,
}

/// In the order of the options of `FRAMEGEN_QUALITY`.
const QUALITIES: [Search; 3] = [
    Search {
        scale: 50,
        light: true,
    },
    Search {
        scale: 50,
        light: false,
    },
    Search {
        scale: 100,
        light: false,
    },
];

/// What a mode costs, in milliseconds: the first frame between two
/// real ones and each of the others.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cost {
    /// The number of the mode in `QUALITIES`.
    quality: usize,
    first: f64,
    next: f64,
}

fn costs(text: &str) -> Vec<Cost> {
    text.lines()
        .filter_map(|line| {
            let words: Vec<usize> = line
                .split(' ')
                .map(str::parse)
                .collect::<Result<_, _>>()
                .ok()?;
            let &[scale, light, first, next] = words.as_slice() else {
                return None;
            };
            let search = Search {
                scale: scale as u32,
                light: light == 1,
            };
            let quality = QUALITIES.iter().position(|mode| *mode == search)?;
            Some(Cost {
                quality,
                first: first as f64 / 1000.0,
                next: next as f64 / 1000.0,
            })
        })
        .collect()
}

/// The part of the time of the card that the frames may take: the game needs
/// the rest.
const SHARE: f64 = 0.35;

fn suggest(costs: &[Cost], refresh: f64) -> Option<Vec<(&'static settings::Setting, usize)>> {
    // A fast monitor is filled without tearing. On a slow one that would leave
    // the game with half of its frames, so they are shown at once.
    let synced = refresh >= 100.0;
    let target = if synced {
        (refresh / 5.0).floor() * 5.0
    } else {
        120.0
    }
    .min(240.0);
    let fits = |cost: &&Cost, limit: f64, target: f64| {
        let made = (target / limit).ceil() - 1.0;
        cost.first + (made - 1.0).max(0.0) * cost.next <= 1000.0 / limit * SHARE
    };
    // A slow card gets less to do: first a lower limit, then a lower target.
    let (limit, target, cost) = [(60.0, target), (30.0, target), (30.0, 60.0)]
        .into_iter()
        .find_map(|(limit, target)| {
            let fit = costs.iter().filter(|cost| fits(cost, limit, target));
            Some((limit, target, fit.max_by_key(|cost| cost.quality)?))
        })?;
    let double = target == limit * 2.0;
    Some(vec![
        (&settings::FRAMEGEN_MODE, usize::from(!double)),
        (&settings::FRAMEGEN_TIMES, 0),
        (&settings::FRAMEGEN_TARGET, target as usize),
        (&settings::FRAMEGEN_LIMITED, 1),
        (&settings::FRAMEGEN_LIMIT, limit as usize),
        (&settings::FRAMEGEN_VSYNC, usize::from(synced)),
        (&settings::FRAMEGEN_QUALITY, cost.quality),
    ])
}

/// As the generator takes it.
fn number_of(card: u64) -> String {
    format!("{}:{}", rustix::fs::major(card), rustix::fs::minor(card))
}

/// Beside Lume's own program, where the package puts it.
fn program() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok()?.with_file_name(PROGRAM);
    beside.is_file().then_some(beside)
}

fn launch(program: &Path, card: Option<u64>) -> std::io::Result<OwnedFd> {
    let (socket, other) = socketpair(
        AddressFamily::UNIX,
        SocketType::SEQPACKET,
        SocketFlags::CLOEXEC,
        None,
    )?;
    let mut command = Command::new(program);
    command.arg("serve").stdin(Stdio::from(other));
    if let Some(card) = card {
        command.arg(number_of(card));
    }
    // Its own group: what the terminal sends to Lume is not for it.
    command.process_group(0).detach()?;
    Ok(socket)
}

impl Lume {
    /// The marked window that fills a monitor, if any.
    fn framegen_window(&self) -> Option<(Window, Rectangle<i32, Logical>)> {
        if self.shell.lock.is_some() || self.blanked || self.shell.overview.open {
            return None;
        }
        self.space
            .outputs()
            .filter_map(|output| self.space.output_geometry(output))
            .filter(|&screen| self.covered(screen))
            .find_map(|screen| {
                let window =
                    self.space.elements().rev().find(|window| {
                        !unmanaged(window) && self.output_of(window) == Some(screen)
                    })?;
                let app = title_and_app(window).1;
                self.framegen_marked(&app).then(|| (window.clone(), screen))
            })
    }

    /// The names an application may be marked with: the one its windows give
    /// and the one in the list of applications.
    pub fn framegen_keys(&self, app: &str) -> Vec<String> {
        let listed = self.shell.menu.app_of(app).map(key_of);
        let mut keys = vec![app.to_string()];
        keys.extend(listed.filter(|key| key != app));
        keys
    }

    pub fn framegen_marked(&self, app: &str) -> bool {
        !app.is_empty()
            && self
                .framegen_keys(app)
                .iter()
                .any(|key| rules::get(key).framegen)
    }

    pub fn framegen_mark(&mut self, app: &str, on: bool) {
        for key in self.framegen_keys(app).iter().take(if on { 1 } else { 2 }) {
            let rule = rules::get(key);
            if rule.framegen != on {
                rules::set(
                    key,
                    &rules::Rule {
                        framegen: on,
                        ..rule
                    },
                );
            }
        }
        if let Some(prefs) = self.prefs() {
            prefs.revision += 1;
        }
    }

    /// The shortcut: turns it on for the game in front, marking it if it was
    /// not, or off. Does nothing without a game in full screen.
    pub fn toggle_framegen(&mut self) {
        let Some(screen) = self.active_screen().filter(|&screen| self.covered(screen)) else {
            return;
        };
        let window = self
            .space
            .elements()
            .rev()
            .find(|window| !unmanaged(window) && self.output_of(window) == Some(screen))
            .cloned();
        let Some(window) = window else {
            return;
        };
        let app = title_and_app(&window).1;
        if app.is_empty() {
            return;
        }
        let on = !self.framegen_on(&window) || !self.framegen_marked(&app);
        if on {
            self.framegen.active = Some(window);
            if !self.framegen_marked(&app) {
                self.framegen_mark(&app, true);
            }
            if settings::FRAMEGEN.get() == 0 {
                settings::FRAMEGEN.set(1);
                self.persist();
            }
        } else {
            self.framegen.active = None;
        }
        self.framegen.told = Some((on, Instant::now()));
        wake::wake();
    }

    fn framegen_on(&self, window: &Window) -> bool {
        settings::FRAMEGEN.get() == 1 && self.framegen.active.as_ref() == Some(window)
    }

    pub fn framegen_wanted(&self) -> bool {
        self.framegen.counter.is_some()
            || self.framegen_window().is_some_and(|(window, _)| {
                settings::FRAMEGEN_FPS.get() == 1 || self.framegen_on(&window)
            })
    }

    /// Starts, replaces or ends the session.
    pub fn framegen_update(&mut self, monitors: &[Monitor], card: Option<u64>) {
        let now = Instant::now();
        let gone = |window: &Window| !self.windows.open.contains(window);
        if self.framegen.active.as_ref().is_some_and(gone) {
            self.framegen.active = None;
        }
        let marked = self.framegen_window();
        self.framegen_count(marked.as_ref(), now);
        let marked = marked.filter(|(window, _)| self.framegen_on(window));
        let wanted = marked.and_then(|(window, screen)| {
            let &(place, size, refresh) = monitors.iter().find(|(at, ..)| *at == screen.loc)?;
            Some(Wanted {
                window,
                place,
                size,
                refresh,
                tuning: Tuning::new(settings::Setting::get, refresh),
            })
        });
        let Some(wanted) = wanted else {
            self.framegen.session = None;
            return;
        };
        if let Some(session) = &mut self.framegen.session
            && session.wanted.same_game(&wanted)
        {
            session.stats.late(session.timeline.take_late());
            if session.working() {
                session.stats.advance(now);
            }
            if session.wanted != wanted
                && let Err(error) = session.tune(wanted.tuning, now)
            {
                return self.framegen_failed(&error.to_string());
            }
            if let Some(hold) = &mut session.hold {
                hold.advance(now);
                if hold.useless() {
                    eprintln!("frame generation: the game does not wait for its buffers");
                    session.hold = None;
                }
            }
            let stuck = (!session.working() && session.started.elapsed() > START)
                || session.tuning.is_some_and(|since| since.elapsed() > START);
            if stuck {
                self.framegen_failed("it did not start");
            } else if session.timeline.hopeless() {
                self.framegen_failed("the graphics card cannot keep up");
            }
            return;
        }
        self.framegen.session = None;
        match self.start_framegen(wanted, card) {
            Ok(session) => self.framegen.session = Some(session),
            Err(error) => {
                self.framegen.active = None;
                self.framegen.told = None;
                self.tell_framegen(&error.to_string());
            }
        }
    }

    /// Keeps the counter on the marked game, while it is to be shown.
    fn framegen_count(&mut self, marked: Option<&(Window, Rectangle<i32, Logical>)>, now: Instant) {
        let marked = marked.filter(|_| settings::FRAMEGEN_FPS.get() == 1);
        let Some((window, screen)) = marked else {
            self.framegen.counter = None;
            return;
        };
        let place = screen.loc;
        let same = |counter: &Counter| &counter.window == window && counter.place == place;
        if !self.framegen.counter.as_ref().is_some_and(same) {
            self.framegen.counter = Some(Counter {
                window: window.clone(),
                place,
                look: look_of(window),
                real: Meter::default(),
                numbers: ((0, 0), now),
            });
        }
        let session = self.framegen.session.as_mut();
        if let Some(counter) = &mut self.framegen.counter
            && now.saturating_duration_since(counter.numbers.1) >= Duration::from_millis(500)
        {
            let made = session.map_or(0, |session| session.made.rate(now));
            counter.numbers = ((counter.real.rate(now), made), now);
        }
    }

    fn framegen_failed(&mut self, reason: &str) {
        if self.framegen.session.take().is_some() {
            // The shortcut tries again.
            self.framegen.active = None;
            self.tell_framegen(reason);
            wake::wake();
        }
    }

    fn tell_framegen(&self, reason: &str) {
        eprintln!("frame generation: {reason}");
        self.services.notifications.poster().post(
            "warning",
            i18n::tr("Frame generation is off"),
            i18n::tr(reason),
        );
    }

    fn start_framegen(
        &self,
        wanted: Wanted,
        card: Option<u64>,
    ) -> Result<Session, Box<dyn std::error::Error>> {
        let program = program().ok_or("lume-framegen is not installed")?;
        let socket = launch(&program, card)?;
        let watched = socket.try_clone()?;
        let source = self.handle.insert_source(
            Generic::new(watched, Interest::READ, Polling::Level),
            |_, _, state| {
                state.framegen_messages();
                Ok(PostAction::Continue)
            },
        )?;
        let now = Instant::now();
        let Tuning {
            rates,
            limit,
            queue,
            ..
        } = wanted.tuning;
        Ok(Session {
            phase: Phase::Starting,
            started: now,
            socket,
            source,
            handle: self.handle.clone(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            timeline: Timeline::new(rates, queue, now),
            shown: None,
            copied: Vec::new(),
            arrived: None,
            used: Gate::new(rates.real, now),
            callbacks: Gate::new(limit, now),
            hold: wanted.tuning.hold(now),
            made: Meter::default(),
            stats: Stats::new(wanted.told(), card, now),
            tuning: None,
            wanted,
        })
    }

    fn framegen_messages(&mut self) {
        while let Some(session) = &mut self.framegen.session {
            match receive(&session.socket, RecvFlags::DONTWAIT) {
                Ok(Some((Message::Hello { modifiers }, _)))
                    if matches!(session.phase, Phase::Starting) =>
                {
                    session.phase = Phase::Hello(modifiers);
                    wake::wake();
                }
                Ok(Some((Message::Accepted, _))) if matches!(session.phase, Phase::Offered) => {
                    let now = Instant::now();
                    session.phase = Phase::Working;
                    session.arrived = Some(now);
                    session.stats.restart(now);
                    wake::wake();
                }
                Ok(Some((Message::Tuned, _))) => {
                    session.tuning = None;
                    session.timeline.resume();
                }
                Ok(Some((Message::Done { id, time }, _))) => {
                    let work = Duration::from_micros(time);
                    session.timeline.made(id, work, Instant::now());
                    session.stats.made(work);
                    wake::poke();
                }
                Ok(Some(_)) => return self.framegen_failed("it sent something unexpected"),
                Ok(None) => return self.framegen_failed("its program ended"),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return,
                Err(error) => return self.framegen_failed(&error.to_string()),
            }
        }
    }

    /// The window drew. Called for every window, so it leaves early.
    pub fn framegen_committed(&mut self, window: &Window) {
        if let Some(counter) = &mut self.framegen.counter
            && &counter.window == window
        {
            let look = look_of(window);
            if look != counter.look {
                counter.look = look;
                counter.real.add(Instant::now());
            }
        }
        if !self.framegen.is_on(window) {
            return;
        }
        if let Some(session) = &mut self.framegen.session
            && look_of(window) != session.copied
        {
            let now = Instant::now();
            session.stats.drawn();
            session.arrived.get_or_insert(now);
            if let Some(hold) = &mut session.hold
                && let Some(buffer) = buffer_of(window)
            {
                hold.shown(buffer.id().protocol_id().into(), buffer, now);
            }
            if let Some(ping) = &self.framegen.arrival {
                ping.ping();
            }
        }
    }

    /// Makes the memory for the frames, or copies the frame that arrived.
    pub fn framegen_capture(&mut self, renderer: &mut GlesRenderer, gbm: &GbmDevice<DrmDeviceFd>) {
        let Some(session) = &mut self.framegen.session else {
            return;
        };
        let result = match &session.phase {
            Phase::Hello(modifiers) => offer(session, &modifiers.clone(), renderer, gbm),
            Phase::Working => copy(session, renderer),
            _ => Ok(()),
        };
        if let Err(error) = result {
            self.framegen_failed(&error.to_string());
        }
    }

    /// Picks the frame for what the monitor at `place` shows next.
    pub fn framegen_choose(&mut self, place: Place, refresh: Duration) {
        let pace = self.framegen.pace(place, refresh);
        let Some(session) = self
            .framegen
            .session
            .as_mut()
            .filter(|session| session.working() && session.wanted.place == place)
        else {
            return;
        };
        let now = Instant::now();
        let (picture, changed) = session.timeline.choose(now, now + pace.ahead, pace.period);
        if let Some(picture) = picture.filter(|_| changed) {
            session.shown = Some((picture, Id::new()));
            session.made.add(now);
            session.stats.shown();
        }
    }

    pub fn framegen_element(
        &self,
        renderer: &GlesRenderer,
        scale: f64,
        shift: Place,
        window: &Window,
    ) -> Option<Element> {
        let session = self.framegen.session.as_ref()?;
        if &session.wanted.window != window || !session.working() {
            return None;
        }
        let (picture, id) = session.shown.as_ref()?;
        let frame = session.frame(*picture)?;
        let size = session.wanted.size;
        let zoom = self.scale();
        let logical: Size<i32, Logical> = size.to_f64().to_logical(zoom).to_i32_ceil();
        let place = (session.wanted.place - shift).to_f64().to_physical(scale);
        let element = TextureRenderElement::from_static_texture(
            id.clone(),
            renderer.context_id(),
            place,
            frame.texture.clone(),
            1,
            Transform::Normal,
            None,
            None,
            Some(logical),
            Some(vec![Rectangle::from_size((size.w, size.h).into())]),
            Kind::Unspecified,
        );
        Some(Element::Picture(RescaleRenderElement::from_element(
            element,
            place.to_i32_round(),
            1.0,
        )))
    }

    /// The frames per second, over the game.
    pub fn framegen_rates(&mut self, place: Place) -> Option<(theme::Sprite, Place, f32)> {
        if let Some((on, since)) = self.framegen.told {
            if since.elapsed() < NOTICE {
                if self
                    .active_screen()
                    .is_none_or(|screen| screen.loc != place)
                {
                    return None;
                }
                let label = if on {
                    "Frame generation on"
                } else {
                    "Frame generation off"
                };
                return Some(self.framegen_label(i18n::tr(label)));
            }
            self.framegen.told = None;
        }
        if settings::FRAMEGEN_FPS.get() == 0 {
            return None;
        }
        let counter = self
            .framegen
            .counter
            .as_ref()
            .filter(|counter| counter.place == place)?;
        let (real, made) = counter.numbers.0;
        let making = self.framegen.is_on(&counter.window);
        let label = match settings::FRAMEGEN_FPS_KIND.get() {
            0 if making => format!("{real} | {made}"),
            2 if making => made.to_string(),
            _ => real.to_string(),
        };
        Some(self.framegen_label(&label))
    }

    fn framegen_label(&mut self, label: &str) -> (theme::Sprite, Place, f32) {
        let width = theme::text_width(self.shell.art.font.as_ref(), label) + 20;
        let sprite =
            self.shell
                .art
                .cached(format!("fps-{label}"), (width, 28), |canvas, font, _| {
                    canvas.rounded((0, 0, width, 28), 8, [0, 0, 0, 150]);
                    if let Some(font) = font {
                        canvas.text(font, label, (10, 19), width, [255; 4]);
                    }
                });
        (sprite, Point::from((12, 12)), 1.0)
    }
}

/// What the game drew last. Whoever keeps it keeps the game from using it again.
fn buffer_of(window: &Window) -> Option<GameBuffer> {
    let surface = surface_of(window)?;
    with_renderer_surface_state(&surface, |state| state.buffer().cloned())?
}

/// Changes with every new picture of the window.
fn look_of(window: &Window) -> Vec<CommitCounter> {
    let mut look = Vec::new();
    window.with_surfaces(|_, states| {
        if let Some(state) = states.data_map.get::<RendererSurfaceStateUserData>()
            && let Ok(state) = state.lock()
        {
            look.push(state.current_commit());
        }
    });
    look
}

type Failure = Box<dyn std::error::Error>;

fn offer(
    session: &mut Session,
    modifiers: &[u64],
    renderer: &mut GlesRenderer,
    gbm: &GbmDevice<DrmDeviceFd>,
) -> Result<(), Failure> {
    let Wanted { size, tuning, .. } = session.wanted;
    let real = inputs(tuning.queue);
    let count = real + outputs(tuning.queue);
    let mut frames = frames(count, size, modifiers, renderer, gbm)?;
    setup(&session.socket, &frames, real, size, tuning.search())?;
    session.outputs = frames.split_off(real);
    session.inputs = frames;
    session.phase = Phase::Offered;
    Ok(())
}

/// Memory of the card that both processes can use.
fn frames(
    count: usize,
    size: Size<i32, Physical>,
    modifiers: &[u64],
    renderer: &mut GlesRenderer,
    gbm: &GbmDevice<DrmDeviceFd>,
) -> Result<Vec<Frame>, Failure> {
    let format = Fourcc::Abgr8888;
    let shared: Vec<Modifier> = renderer
        .egl_context()
        .dmabuf_render_formats()
        .iter()
        .filter(|found| found.code == format)
        .map(|found| found.modifier)
        .filter(|&modifier| modifiers.contains(&u64::from(modifier)))
        .collect();
    let mut allocator = GbmAllocator::new(gbm.clone(), GbmBufferFlags::RENDERING);
    (0..count)
        .map(|_| {
            let buffer = allocator.create_buffer(size.w as u32, size.h as u32, format, &shared)?;
            let memory = buffer.export()?;
            if memory.num_planes() != 1 {
                return Err("this card cannot share frames".into());
            }
            let texture = renderer.import_dmabuf(&memory, None)?;
            Ok(Frame { memory, texture })
        })
        .collect()
}

fn setup(
    socket: &OwnedFd,
    frames: &[Frame],
    inputs: usize,
    size: Size<i32, Physical>,
    Search { scale, light }: Search,
) -> std::io::Result<()> {
    let memory = || frames.iter().map(|frame| &frame.memory);
    let planes = memory()
        .filter_map(|memory| {
            Some(Plane {
                offset: u64::from(memory.offsets().next()?),
                stride: u64::from(memory.strides().next()?),
            })
        })
        .collect();
    let files: Vec<BorrowedFd<'_>> = memory()
        .filter_map(|memory| memory.handles().next())
        .collect();
    let modifier = memory()
        .next()
        .map_or(0, |memory| u64::from(memory.format().modifier));
    let message = Message::Setup {
        size: (size.w as u32, size.h as u32),
        scale,
        light,
        modifier,
        inputs,
        planes,
    };
    send(socket, &message, &files)
}

fn copy(session: &mut Session, renderer: &mut GlesRenderer) -> Result<(), Failure> {
    let Some(arrived) = session.arrived.take() else {
        return Ok(());
    };
    let look = look_of(&session.wanted.window);
    if look == session.copied {
        return Ok(());
    }
    session.copied = look;
    if !session.used.pass(arrived) {
        return Ok(());
    }
    // Every place is in use: the card is behind, and this frame is left out.
    let places = session.inputs.len();
    let Some(slot) = session.timeline.free_input(places) else {
        return Ok(());
    };
    let size = session.wanted.size;
    let window = &session.wanted.window;
    let scale = f64::from(size.w) / f64::from(window.geometry().size.w.max(1));
    let origin = window
        .geometry()
        .loc
        .to_f64()
        .to_physical(scale)
        .to_i32_round();
    let elements = window.render_elements::<WaylandSurfaceRenderElement<GlesRenderer>>(
        renderer,
        Point::<i32, Physical>::default() - origin,
        scale.into(),
        1.0,
    );
    let mut tracker = OutputDamageTracker::new(size, scale, Transform::Normal);
    let frame = &mut session.inputs[slot];
    let mut target = renderer.bind(&mut frame.memory)?;
    let drawn = tracker.render_output(renderer, &mut target, 0, &elements, [0.0, 0.0, 0.0, 1.0])?;
    let ready = drawn.sync.export();
    if ready.is_none() {
        drawn.sync.wait()?;
    }
    drop(target);
    let orders = session.timeline.arrive(slot, arrived);
    session.stats.used(session.timeline.delay());
    for (index, order) in orders.iter().enumerate() {
        let message = Message::Generate {
            id: order.id,
            previous: order.previous,
            next: order.next,
            output: order.output,
            at: order.at,
            again: order.again,
        };
        // Those after the first one come after it anyway.
        let files: Vec<_> = ready
            .iter()
            .filter(|_| index == 0)
            .map(AsFd::as_fd)
            .collect();
        send(&session.socket, &message, &files)?;
    }
    wake::poke();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::{
        backend::{
            drm::DrmNode,
            egl::{EGLContext, EGLDisplay},
            renderer::{Color32F, ExportMem, Frame as _},
        },
        utils::DeviceFd,
    };

    const SIZE: (i32, i32) = (640, 384);

    /// A light, patterned square that moves over a dark, striped background.
    fn draw(renderer: &mut GlesRenderer, frame: &mut Frame, x: i32) -> Option<OwnedFd> {
        let size: Size<i32, Physical> = SIZE.into();
        let mut target = renderer.bind(&mut frame.memory).unwrap();
        let mut pass = renderer
            .render(&mut target, size, Transform::Normal)
            .unwrap();
        let mut fill = |x: i32, y: i32, w: i32, h: i32, shade: f32| {
            let area = Rectangle::new((x, y).into(), (w, h).into());
            let color = Color32F::new(shade, shade, shade, 1.0);
            pass.clear(color, &[area]).unwrap();
        };
        for stripe in 0..SIZE.0 / 32 {
            fill(stripe * 32, 0, 32, SIZE.1, 0.05 + (stripe % 2) as f32 * 0.1);
        }
        // Plain areas give no hint of their motion.
        for cell in 0..144 {
            let shade = 0.6 + (cell * 7919 % 13) as f32 / 40.0;
            fill(x + cell % 12 * 8, 100 + cell / 12 * 8, 8, 8, shade);
        }
        pass.finish().unwrap().export()
    }

    #[test]
    fn a_picture_is_put_together_late_or_shown_at_once() {
        let hz = Duration::from_micros(16_667);
        let synced = pace_of(hz, None);
        assert_eq!((synced.period, synced.ahead), (hz, READY));
        let free = pace_of(hz, Some(hz / 2));
        assert!(free.tearing && free.ahead.is_zero() && free.period < hz);
        // A fast monitor leaves no time to wait.
        let fast = Duration::from_millis(5);
        assert_eq!(pace_of(fast, None).ahead, fast);
    }

    #[test]
    fn the_suggestion_leaves_room_for_the_game() {
        // Measured on an RX 550 at 1366x768.
        let costs = costs("50 1 2487 1330\n50 0 3518 1540\n100 0 8533 4049\n");
        assert_eq!(costs.len(), 3);
        let picked = |costs: &[Cost], refresh: f64, setting: &settings::Setting| {
            let values = suggest(costs, refresh).unwrap();
            let found = values
                .iter()
                .find(|(other, _)| std::ptr::eq(*other, setting));
            found.unwrap().1
        };
        assert_eq!(picked(&costs, 60.0, &settings::FRAMEGEN_VSYNC), 0);
        assert_eq!(picked(&costs, 60.0, &settings::FRAMEGEN_MODE), 0);
        assert_eq!(picked(&costs, 60.0, &settings::FRAMEGEN_LIMIT), 60);
        assert_eq!(picked(&costs, 60.0, &settings::FRAMEGEN_QUALITY), 1);
        assert_eq!(picked(&costs, 144.0, &settings::FRAMEGEN_TARGET), 140);
        assert_eq!(picked(&costs, 144.0, &settings::FRAMEGEN_VSYNC), 1);
        // Four times slower: the game is held to less.
        let slow: Vec<_> = costs
            .iter()
            .map(|cost| Cost {
                first: cost.first * 4.0,
                next: cost.next * 4.0,
                ..*cost
            })
            .collect();
        assert_eq!(picked(&slow, 60.0, &settings::FRAMEGEN_LIMIT), 30);
        assert_eq!(picked(&slow, 60.0, &settings::FRAMEGEN_QUALITY), 0);
        assert!(suggest(&[], 60.0).is_none());
        for (setting, value) in suggest(&costs, 239.76).unwrap() {
            assert!(
                (setting.min..=setting.max).contains(&value),
                "{} {value}",
                setting.key
            );
        }
    }

    fn answer(socket: &OwnedFd) -> Message {
        receive(socket, RecvFlags::empty()).unwrap().unwrap().0
    }

    /// Needs a graphics card, which the test VM does not have, and the program
    /// named by `LUME_FRAMEGEN`.
    #[test]
    #[ignore = "needs a graphics card"]
    fn a_frame_goes_to_the_generator_and_comes_back() {
        let program = std::env::var_os("LUME_FRAMEGEN").expect("LUME_FRAMEGEN");
        let node = "/dev/dri/renderD128";
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(node)
            .unwrap();
        let fd = DrmDeviceFd::new(DeviceFd::from(OwnedFd::from(file)));
        let card = DrmNode::from_file(&fd).unwrap().dev_id();
        let gbm = GbmDevice::new(fd).unwrap();
        // SAFETY: the device outlives the display, and the context is used by one thread.
        let mut renderer = unsafe {
            let display = EGLDisplay::new(gbm.clone()).unwrap();
            GlesRenderer::new(EGLContext::new(&display).unwrap()).unwrap()
        };

        let socket = launch(Path::new(&program), Some(card)).unwrap();
        let Message::Hello { modifiers } = answer(&socket) else {
            panic!("no greeting");
        };
        let size = SIZE.into();
        let mut frames = frames(inputs(0) + 1, size, &modifiers, &mut renderer, &gbm).unwrap();
        setup(&socket, &frames, inputs(0), size, QUALITIES[1]).unwrap();
        assert_eq!(answer(&socket), Message::Accepted);

        draw(&mut renderer, &mut frames[0], 200);
        let ready = draw(&mut renderer, &mut frames[1], 224);
        assert!(ready.is_some(), "no fence");
        let order = Message::Generate {
            id: 1,
            previous: 0,
            next: 1,
            output: 0,
            at: 128,
            again: false,
        };
        let files: Vec<_> = ready.iter().map(AsFd::as_fd).collect();
        send(&socket, &order, &files).unwrap();
        assert!(matches!(answer(&socket), Message::Done { id: 1, .. }));

        let target = renderer.bind(&mut frames[inputs(0)].memory).unwrap();
        let area = Rectangle::from_size(SIZE.into());
        let copy = renderer
            .copy_framebuffer(&target, area, Fourcc::Abgr8888)
            .unwrap();
        let pixels = renderer.map_texture(&copy).unwrap();
        let shade = |x: i32, y: i32| pixels[((y * SIZE.0 + x) * 4) as usize];
        // Half way, at 212, and as high as it was drawn.
        assert!(shade(205, 150) < 60, "{}", shade(205, 150));
        assert!(shade(218, 150) > 130, "{}", shade(218, 150));
        assert!(shade(302, 150) > 130, "{}", shade(302, 150));
        assert!(shade(315, 150) < 60, "{}", shade(315, 150));
        assert!(shade(260, 90) < 60 && shade(300, 190) > 130);
    }
}
