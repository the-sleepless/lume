//! Pictures for assistants. The first of a window or monitor comes at once, and
//! the next ones when something really changed (`core::changes`), so that nobody
//! has to ask again and again.

use crate::services::sync::lock;
use std::{
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use image::{RgbaImage, imageops};
use serde_json::{Value, json};
use smithay::{
    backend::renderer::{damage::OutputDamageTracker, gles::GlesRenderer},
    desktop::{PopupManager, Window},
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{Logical, Physical, Point, Rectangle, Size, Transform},
};

use crate::{
    core::{
        changes::{Area, Gray, Sensitivity, TOLD, View},
        filtering::Sieve,
        render::{self, Element, Programs},
        tools::area_in,
        wake::{poke, wake},
        xwayland::surface_of,
    },
    services::{
        development::Request,
        elements,
        filters::{self, Filter, Rule},
    },
    shell::{decor::title_and_app, share},
    state::Lume,
};

const WIDTH: u32 = 1000;
const WIDEST: u32 = 2000;
/// Changes are looked for in a picture of this width at most.
const LOOKED: i32 = 1280;
/// Time between two looks.
const PACE: Duration = Duration::from_millis(125);
const SECONDS: u64 = 10;
/// No limit in practice, and still a time that a clock can add.
const MOST_SECONDS: u64 = 365 * 24 * 3600;
/// For a window without a picture from before an action to draw.
const FIRST_DRAW: Duration = Duration::from_millis(300);
/// The least of a picture of only what changed, and the room around that.
const LEAST_WIDE: u32 = 320;
const LEAST_HIGH: u32 = 200;
const AROUND_CHANGE: u32 = 40;
/// More than this many pictures that an assistant had are forgotten.
const VIEWS: usize = 12;
/// Numbers of the filters of assistants, above those of the user.
const OWN: u32 = 1_000_000;
/// The most filters that one assistant has at a time.
const MOST_FILTERS: usize = 32;

#[derive(Clone)]
enum Subject {
    Monitor(Rectangle<i32, Logical>),
    Window(Window),
}

/// What a picture shows, to find the one that the assistant had before.
#[derive(Clone, PartialEq)]
struct Key {
    client: u32,
    window: Option<u32>,
    monitor: Option<(i32, i32)>,
    area: Option<Rectangle<i32, Logical>>,
    /// Those around an action are apart from those that the assistant asks for.
    around: bool,
}

struct Known {
    key: Key,
    view: Arc<Mutex<View>>,
    tracker: Option<(OutputDamageTracker, Size<i32, Physical>)>,
}

#[derive(Default)]
pub struct Shots {
    waiting: Vec<Shot>,
    /// The latest last.
    known: Vec<Known>,
    /// A timer looks again, because nothing else may make a frame.
    timer: bool,
    /// Filters that assistants made, with the one that each belongs to.
    own: Vec<(u32, Filter)>,
    made: u32,
}

/// A picture to take when a frame is drawn, where the renderer is.
struct Shot {
    request: Request,
    subject: Subject,
    key: Key,
    area: Option<Rectangle<i32, Logical>>,
    width: u32,
    /// The window in front, when it is what was asked for.
    front: Option<u32>,
    sensitivity: Sensitivity,
    fresh: bool,
    /// Only what there is now, without waiting.
    hurry: bool,
    seconds: u64,
    until: Instant,
    looked: Option<Instant>,
    /// What a thread is finding out about the last look.
    found: Option<mpsc::Receiver<Option<Vec<Area>>>>,
    /// The filters of the application in the picture.
    filters: Vec<Filter>,
    /// The corner of its window inside what was asked for.
    window_at: Point<i32, Logical>,
    /// Makes a filter of the area instead of answering with a picture.
    cut: Option<(String, bool)>,
    /// Keeps how it is before an action, and answers without a picture.
    baseline: bool,
    /// A window without a picture from before gets this long to draw.
    hold: Instant,
}

/// Something to draw: the whole of it, the part that is wanted, and its place on
/// the desktop. Parts are inside the whole.
struct Scene {
    elements: Vec<Element>,
    size: Size<i32, Physical>,
    part: Rectangle<i32, Physical>,
    /// The part as the assistant counts it, from the corner of what it asked for.
    told: Rectangle<i32, Logical>,
    corner: Point<i32, Logical>,
}

/// The window with its menus, which may go out of it.
fn span(window: &Window) -> Rectangle<i32, Logical> {
    let mut span = Rectangle::from_size(window.geometry().size);
    if let Some(surface) = window.toplevel().map(|toplevel| toplevel.wl_surface()) {
        for (popup, at) in PopupManager::popups_for_surface(surface) {
            span = span.merge(Rectangle::new(at, popup.geometry().size));
        }
    }
    span
}

impl Shots {
    pub fn drop_cancelled(&mut self) {
        self.waiting.retain(|shot| !shot.request.ticket.cancelled());
    }

    /// The windows whose pictures are waited for.
    pub fn windows(&self) -> impl Iterator<Item = &Window> {
        self.waiting.iter().filter_map(|shot| match &shot.subject {
            Subject::Window(window) => Some(window),
            Subject::Monitor(_) => None,
        })
    }

    pub fn forget(&mut self, client: u32) {
        self.known.retain(|known| known.key.client != client);
        self.own.retain(|(owner, _)| *owner != client);
    }

    /// Those of the user, and then those of this assistant.
    fn filters(&self, client: u32) -> Vec<Filter> {
        let mine = self.own.iter().filter(|(owner, _)| *owner == client);
        let mut all = filters::load();
        all.extend(mine.map(|(_, filter)| filter.clone()));
        all
    }

    fn keep(&mut self, client: u32, app: String, watch: bool, rule: Rule) -> Result<u32, String> {
        let count = self
            .own
            .iter()
            .filter(|(owner, _)| *owner == client)
            .count();
        if count >= MOST_FILTERS {
            return Err("too many filters: remove some".into());
        }
        self.made += 1;
        let id = OWN + self.made;
        let filter = Filter {
            id,
            app,
            watch,
            rule,
        };
        self.own.push((client, filter));
        Ok(id)
    }

    /// What is known of a view, as the latest one.
    fn known(&mut self, key: &Key) -> &mut Known {
        let known = match self.known.iter().position(|known| known.key == *key) {
            Some(at) => self.known.remove(at),
            None => {
                let mine = |known: &Known| known.key.client == key.client;
                if self.known.iter().filter(|known| mine(known)).count() >= VIEWS
                    && let Some(oldest) = self.known.iter().position(mine)
                {
                    self.known.remove(oldest);
                }
                Known {
                    key: key.clone(),
                    view: Arc::default(),
                    tracker: None,
                }
            }
        };
        self.known.push(known);
        let last = self.known.len() - 1;
        &mut self.known[last]
    }
}

impl Lume {
    pub fn queue_shot(&mut self, request: Request) {
        let arguments = &request.arguments;
        let (mut front, mut within) = (None, None);
        let element = elements::number(&arguments["element"])
            .and_then(|number| self.services.elements.known(number))
            .map(|element| u64::from(element.window));
        let subject = if let Some(id) = arguments["window"].as_u64().or(element) {
            self.assistants.known.window(id).map(Subject::Window)
        } else if arguments["front"] == true
            && !self.shell_has_keys()
            && let Some(window) = self.front_window()
            && window.toplevel().is_some()
        {
            Some(Subject::Window(window))
        } else if arguments["front"] == true
            && !self.shell_has_keys()
            && let Some(window) = self.focused_window()
            && let (Some(corner), Some(screen)) = (
                self.space.element_location(&window),
                self.output_of(&window),
            )
        {
            // From the monitor, because the menus of X11 are other windows.
            front = Some(self.assistants.known.id(&window));
            within = Some(Rectangle::new(corner - screen.loc, window.geometry().size));
            Some(Subject::Monitor(screen))
        } else {
            let wanted = arguments["monitor"].as_str();
            let area = match wanted {
                Some(name) => self.output_area(name),
                None => self.active_screen(),
            };
            area.map(Subject::Monitor)
        };
        let Some(subject) = subject else {
            return request.refuse("there is no such window or monitor: call windows or state");
        };
        let area = match &arguments["area"] {
            Value::Null => None,
            value => match area_in(value) {
                Some(area) => Some(area),
                None => return request.refuse("area is [x, y, width, height]"),
            },
        };
        let asked = area;
        let window_at = within.map_or_else(Point::default, |within| within.loc);
        let area = match (within, area) {
            (Some(window), Some(area)) => {
                let area = Rectangle::new(window.loc + area.loc, area.size);
                match area.intersection(window) {
                    Some(area) => Some(area),
                    None => return request.refuse("the area is outside"),
                }
            }
            (within, area) => area.or(within),
        };
        let width = arguments["width"]
            .as_u64()
            .map_or(WIDTH, |width| width.clamp(100, u64::from(WIDEST)) as u32);
        let Some(sensitivity) = Sensitivity::named(arguments["sensitivity"].as_str()) else {
            return request.refuse("sensitivity is low, normal or high");
        };
        let seconds = arguments["seconds"].as_u64().unwrap_or(SECONDS);
        let seconds = seconds.min(MOST_SECONDS);
        let window = match &subject {
            Subject::Window(window) => Some(self.assistants.known.id(window)),
            Subject::Monitor(_) => front,
        };
        let key = Key {
            client: request.client,
            window,
            monitor: match &subject {
                Subject::Monitor(screen) if window.is_none() => Some((screen.loc.x, screen.loc.y)),
                _ => None,
            },
            area: asked,
            around: arguments["baseline"] == true || arguments["after"] == true,
        };
        let baseline = arguments["baseline"] == true;
        let fresh = arguments["fresh"] == true;
        let app = window.and_then(|id| self.assistants.known.window(u64::from(id)));
        let app = app.map(|window| title_and_app(&window).1);
        let filters = app.map_or_else(Vec::new, |app| {
            let mut filters = self.assistants.shots.filters(request.client);
            filters.retain(|filter| filter.app == app);
            filters
        });
        self.assistants.shots.waiting.push(Shot {
            request,
            subject,
            key,
            area,
            width,
            front,
            sensitivity,
            fresh,
            hurry: seconds == 0,
            seconds,
            until: Instant::now() + Duration::from_secs(seconds.max(1)),
            looked: None,
            found: None,
            filters,
            window_at,
            cut: None,
            baseline,
            hold: Instant::now() + FIRST_DRAW,
        });
        self.look_again();
        wake();
    }

    fn look_again(&mut self) {
        if self.assistants.shots.timer {
            return;
        }
        let timer = Timer::from_duration(PACE);
        let added = self.handle.insert_source(timer, |_, (), state| {
            if state.assistants.shots.waiting.is_empty() {
                state.assistants.shots.timer = false;
                return TimeoutAction::Drop;
            }
            poke();
            TimeoutAction::ToDuration(PACE)
        });
        match added {
            Ok(_) => self.assistants.shots.timer = true,
            Err(error) => eprintln!("pictures wait for the next frame: {error}"),
        }
    }

    /// Ends the waits that are over, also while no monitor draws.
    pub fn advance_shots(&mut self) {
        if self.assistants.shots.waiting.is_empty() {
            return;
        }
        let now = Instant::now();
        let hidden = self.shell.lock.is_some() || self.blanked;
        self.assistants.shots.waiting.retain(|shot| {
            if hidden {
                shot.request.refuse("the session is locked");
            } else if now >= shot.until && shot.looked.is_some() {
                shot.request.answer(json!({ "text": shot.nothing() }));
            } else {
                return true;
            }
            false
        });
    }

    /// Takes the pictures that were asked for of the monitor being drawn, or
    /// of windows. Something private may have appeared since.
    pub fn take_shots(
        &mut self,
        renderer: &mut GlesRenderer,
        programs: &Programs,
        size: Size<i32, Physical>,
        origin: Point<i32, Logical>,
        first: bool,
    ) {
        if self.assistants.shots.waiting.is_empty() {
            return;
        }
        let (now, mut later): (Vec<Shot>, Vec<Shot>) =
            std::mem::take(&mut self.assistants.shots.waiting)
                .into_iter()
                .partition(|shot| match &shot.subject {
                    Subject::Monitor(area) => area.loc == origin,
                    Subject::Window(_) => first,
                });
        for shot in now {
            later.extend(self.take_shot(renderer, programs, size, first, shot));
        }
        self.assistants.shots.waiting.extend(later);
    }

    /// Answers a request with its picture, or gives it back to wait more.
    fn take_shot(
        &mut self,
        renderer: &mut GlesRenderer,
        programs: &Programs,
        size: Size<i32, Physical>,
        first: bool,
        mut shot: Shot,
    ) -> Option<Shot> {
        let now = Instant::now();
        let view = self.assistants.shots.known(&shot.key).view.clone();
        let mut news = None;
        // A thread may hold it for a moment, and nothing waits here for that.
        let known = view.try_lock().map_or(true, |view| view.known());
        if !known && shot.key.around && !shot.baseline && now < shot.hold {
            return Some(shot);
        }
        let at_once = shot.fresh || !known || shot.cut.is_some() || shot.baseline;
        if !at_once {
            match shot.found.as_ref().map(mpsc::Receiver::try_recv) {
                Some(Err(mpsc::TryRecvError::Empty)) => return Some(shot),
                Some(Ok(Some(found))) => news = Some(found),
                Some(Ok(None)) if shot.hurry => {
                    shot.request.answer(json!({ "text": shot.nothing() }));
                    return None;
                }
                _ => {}
            }
            shot.found = None;
            if news.is_none() && shot.looked.is_some_and(|looked| now < looked + PACE) {
                return Some(shot);
            }
        }
        if let Some(reason) = self.private_in_sight() {
            shot.request.refuse(reason);
            return None;
        }
        let scene = match self.scene_of(renderer, programs, size, first, &shot) {
            Ok(scene) => scene,
            // One that just opened still has no size.
            Err(_) if shot.key.around && now < shot.until => {
                shot.looked = Some(now);
                return Some(shot);
            }
            Err(error) => {
                shot.request.refuse(&error);
                return None;
            }
        };
        let zoom = self.scale();
        if let Some((app, watch)) = shot.cut.take() {
            self.cut_filter(renderer, &scene, shot, app, watch);
            return None;
        }
        let looked = (LOOKED.min(scene.part.size.w), WIDEST as i32);
        if shot.baseline {
            // What is drawn from now on is what changes.
            self.drew(&shot, &scene);
            let small = render::capture_part(
                renderer,
                &scene.elements,
                scene.size,
                zoom,
                scene.part,
                looked.0,
            );
            match small {
                Ok(small) => {
                    thread::spawn(move || {
                        lock(&view).tell(Gray::from_rgba(&small.0, small.1, small.2));
                        shot.request.answer(json!({ "text": "" }));
                    });
                }
                Err(error) => shot.request.refuse(&format!("the picture failed: {error}")),
            }
            return None;
        }
        if at_once || news.is_some() {
            // The one to compare with is made as those that will come.
            let small = render::capture_part(
                renderer,
                &scene.elements,
                scene.size,
                zoom,
                scene.part,
                looked.0,
            );
            let whole = render::capture_part(
                renderer,
                &scene.elements,
                scene.size,
                zoom,
                scene.part,
                looked.1.max(scene.part.size.w),
            );
            match small.and_then(|small| Ok((small, whole?))) {
                Ok((small, whole)) => {
                    let told = (scene.told, scene.corner + scene.told.loc);
                    thread::spawn(move || {
                        lock(&view).tell(Gray::from_rgba(&small.0, small.1, small.2));
                        finish_shot(&shot, whole, told, small.1, news.as_deref());
                    });
                }
                Err(error) => shot.request.refuse(&format!("the picture failed: {error}")),
            }
            return None;
        }
        let small = if self.drew(&shot, &scene) {
            match render::capture_part(
                renderer,
                &scene.elements,
                scene.size,
                zoom,
                scene.part,
                looked.0,
            ) {
                Ok(small) => Some(small),
                Err(error) => {
                    shot.request.refuse(&format!("the picture failed: {error}"));
                    return None;
                }
            }
        } else {
            None
        };
        shot.looked = Some(now);
        let (send, found) = mpsc::channel();
        shot.found = Some(found);
        let (sensitivity, hurry) = (shot.sensitivity, shot.hurry);
        let filters = shot.filters.clone();
        let from = scene.told.loc - shot.window_at;
        let wide = scene.told.size.w;
        thread::spawn(move || {
            let mut view = lock(&view);
            let mut appeared = None;
            let watches = filters.iter().any(|filter| filter.watch);
            if let Some((pixels, width, height)) = small {
                let mut seen = Gray::from_rgba(&pixels, width, height);
                let scale = width as f64 / f64::from(wide.max(1));
                let sieve = Sieve::new(filters.iter(), scale, (from.x, from.y));
                if let Some(told) = view.told() {
                    sieve.cover(told, &mut seen);
                    if sieve.watches() {
                        appeared = sieve.appeared(told, &seen);
                    }
                }
                view.see(seen, now);
            }
            // With something to wait for, other changes are not news.
            let news = if watches {
                appeared
            } else {
                view.news(sensitivity, hurry, now)
            };
            drop(view);
            let there = news.is_some() || hurry;
            let _ = send.send(news);
            if there {
                poke();
            }
        });
        Some(shot)
    }

    /// Whether anything was drawn in a scene since the last look at it.
    fn drew(&mut self, shot: &Shot, scene: &Scene) -> bool {
        let zoom = self.scale();
        let known = self.assistants.shots.known(&shot.key);
        let (tracker, _) = match &mut known.tracker {
            Some(tracker) if tracker.1 == scene.size => tracker,
            tracker => tracker.insert((
                OutputDamageTracker::new(scene.size, zoom, Transform::Normal),
                scene.size,
            )),
        };
        match tracker.damage_output(1, &scene.elements) {
            Ok((None, _)) => false,
            Ok((Some(damage), _)) => damage.iter().any(|area| area.overlaps(scene.part)),
            Err(_) => true,
        }
    }

    fn scene_of(
        &mut self,
        renderer: &mut GlesRenderer,
        programs: &Programs,
        size: Size<i32, Physical>,
        first: bool,
        shot: &Shot,
    ) -> Result<Scene, String> {
        let zoom = self.scale();
        let (elements, whole, size, corner) = match &shot.subject {
            Subject::Monitor(screen) => {
                let elements = self
                    .elements(renderer, programs, size, screen.loc, first)
                    .map_err(|error| format!("the picture failed: {error}"))?;
                let whole = Rectangle::from_size(size.to_f64().to_logical(zoom).to_i32_round());
                (elements, whole, size, screen.loc)
            }
            Subject::Window(window) => {
                let whole = span(window);
                let size: Size<i32, Physical> =
                    whole.size.to_f64().to_physical(zoom).to_i32_round();
                if surface_of(window).is_none() || size.w <= 0 || size.h <= 0 {
                    return Err("the window has no size yet".into());
                }
                let elements = share::window_elements(renderer, window, size, zoom, whole.loc);
                let corner = self.space.element_location(window).unwrap_or_default();
                (elements, whole, size, corner)
            }
        };
        let told = match shot.area {
            Some(area) => area.intersection(whole).ok_or("the area is outside")?,
            None => whole,
        };
        let part = Rectangle::new(told.loc - whole.loc, told.size)
            .to_f64()
            .to_physical(zoom)
            .to_i32_round()
            .intersection(Rectangle::from_size(size))
            .ok_or("the area is outside")?;
        Ok(Scene {
            elements,
            size,
            part,
            told,
            corner,
        })
    }
}

impl Shot {
    fn nothing(&self) -> String {
        if self.filters.iter().any(|filter| filter.watch) {
            return "what is watched for did not appear, so no picture".into();
        }
        if self.key.around {
            return format!("no visible change in {} s", self.seconds);
        }
        if self.hurry {
            return "nothing changed since the last picture".into();
        }
        format!("nothing changed in {} s, so no picture", self.seconds)
    }
}

impl Lume {
    /// The `filters` tool: lists, makes and removes those of an assistant.
    pub fn filter_tool(&mut self, request: Request) {
        match self.filter_answer(&request) {
            Ok(Some(answer)) => request.answer(answer),
            // A cut waits for the picture of its window.
            Ok(None) => self.queue_cut(request),
            Err(error) => request.refuse(&error),
        }
    }

    fn filter_answer(&mut self, request: &Request) -> Result<Option<Value>, String> {
        let arguments = &request.arguments;
        let client = request.client;
        let shots = &mut self.assistants.shots;
        match arguments["action"].as_str().unwrap_or("list") {
            "list" => {
                let all: Vec<Value> = shots.filters(client).iter().map(Filter::describe).collect();
                Ok(Some(json!({ "filters": all })))
            }
            "remove" => {
                let id = arguments["id"].as_u64().ok_or("remove needs the id")?;
                let before = shots.own.len();
                shots
                    .own
                    .retain(|(owner, filter)| *owner != client || u64::from(filter.id) != id);
                if shots.own.len() == before {
                    return Err(
                        "you made no filter with that id: those of the user stay".to_string()
                    );
                }
                Ok(Some(json!({ "text": "removed" })))
            }
            "add" => {
                let watch = match arguments["mode"].as_str() {
                    None | Some("ignore") => false,
                    Some("watch") => true,
                    _ => return Err("mode is ignore or watch".into()),
                };
                let window = arguments["window"]
                    .as_u64()
                    .and_then(|id| self.assistants.known.window(id))
                    .ok_or("add needs the window")?;
                let app = title_and_app(&window).1;
                let rule = match (&arguments["area"], &arguments["cut"]) {
                    (area, Value::Null) if !watch && !area.is_null() => {
                        let area = area_in(area).ok_or("area is [x, y, width, height]")?;
                        Rule::Area([area.loc.x, area.loc.y, area.size.w, area.size.h])
                    }
                    (Value::Null, cut) if !cut.is_null() => return Ok(None),
                    _ => return Err("add takes cut, or area (only to ignore)".into()),
                };
                let id = self.assistants.shots.keep(client, app, watch, rule)?;
                Ok(Some(json!({ "id": id })))
            }
            _ => Err("action is list, add or remove".into()),
        }
    }

    fn queue_cut(&mut self, request: Request) {
        let arguments = &request.arguments;
        let Some(window) = arguments["window"]
            .as_u64()
            .and_then(|id| self.assistants.known.window(id))
        else {
            return request.refuse("there is no such window");
        };
        let Some(area) = area_in(&arguments["cut"]) else {
            return request.refuse("cut is [x, y, width, height]");
        };
        let watch = arguments["mode"] == "watch";
        let id = self.assistants.known.id(&window);
        let key = Key {
            client: request.client,
            window: Some(id),
            monitor: None,
            area: Some(area),
            around: false,
        };
        let app = title_and_app(&window).1;
        self.assistants.shots.waiting.push(Shot {
            request,
            subject: Subject::Window(window),
            key,
            area: Some(area),
            width: WIDTH,
            front: None,
            sensitivity: Sensitivity::Normal,
            fresh: true,
            hurry: true,
            seconds: 0,
            until: Instant::now() + Duration::from_secs(5),
            looked: None,
            found: None,
            filters: Vec::new(),
            window_at: Point::default(),
            cut: Some((app, watch)),
            baseline: false,
            hold: Instant::now(),
        });
        self.look_again();
        wake();
    }

    fn cut_filter(
        &mut self,
        renderer: &mut GlesRenderer,
        scene: &Scene,
        shot: Shot,
        app: String,
        watch: bool,
    ) {
        // One pixel for each logical one, so it fits pictures of any size.
        let captured = render::capture_part(
            renderer,
            &scene.elements,
            scene.size,
            self.scale(),
            scene.part,
            scene.told.size.w,
        );
        let picture = captured.and_then(|(pixels, width, height)| {
            let gray = Gray::from_rgba(&pixels, width, height);
            image::GrayImage::from_raw(width as u32, height as u32, gray.pixels)
                .ok_or_else(|| "the picture came out wrong".into())
        });
        let picture = match picture {
            Ok(picture) => picture,
            Err(error) => return shot.request.refuse(&format!("the cut failed: {error}")),
        };
        if let Some(reason) = filters::refused(&picture) {
            return shot.request.refuse(reason);
        }
        let rule = Rule::Picture(Arc::new(picture));
        match self
            .assistants
            .shots
            .keep(shot.request.client, app, watch, rule)
        {
            Ok(id) => shot.request.answer(json!({ "id": id })),
            Err(error) => shot.request.refuse(&error),
        }
    }
}

/// Shrinks and sends a picture. `told` is its place as the assistant counts, and
/// `at` its corner on the desktop. News are in pixels of a picture `looked` wide.
fn finish_shot(
    shot: &Shot,
    (pixels, width, height): render::Picture,
    (told, at): (Rectangle<i32, Logical>, Point<i32, Logical>),
    looked: usize,
    news: Option<&[Area]>,
) {
    let Some(mut picture) = RgbaImage::from_raw(width as u32, height as u32, pixels) else {
        return shot.request.refuse("the picture came out wrong");
    };
    if picture.width() > shot.width {
        let height = u64::from(picture.height()) * u64::from(shot.width);
        let height = (height / u64::from(picture.width())).max(1) as u32;
        picture = imageops::resize(&picture, shot.width, height, imageops::FilterType::Triangle);
    }
    let scale = f64::from(told.size.w) / f64::from(picture.width().max(1));
    // After an action, only the part that changed, unless that is most of it.
    let grown = picture.width() as f64 / looked.max(1) as f64;
    let part = news
        .filter(|_| shot.key.around)
        .and_then(|news| changed_part(news, grown, picture.dimensions()));
    let (mut told, mut at, mut corner) = (told, at, (0, 0));
    if let Some([x, y, wide, high]) = part {
        picture = imageops::crop_imm(&picture, x, y, wide, high).to_image();
        corner = (x, y);
        let shift: Point<i32, Logical> = (
            (f64::from(x) * scale).round() as i32,
            (f64::from(y) * scale).round() as i32,
        )
            .into();
        told.loc += shift;
        at += shift;
    }
    let mut png = std::io::Cursor::new(Vec::new());
    if let Err(error) = picture.write_to(&mut png, image::ImageFormat::Png) {
        return shot.request.refuse(&format!("the picture failed: {error}"));
    }
    let place = format!("+ picture position x {scale:.3}");
    let mut text = match (shot.key.window, shot.front) {
        (Some(id), None) => format!(
            "window {id}: position inside it = [{}, {}] {place}; on the desktop, [{}, {}] {place}",
            told.loc.x, told.loc.y, at.x, at.y
        ),
        (Some(id), _) => format!("window {id}: position = [{}, {}] {place}", at.x, at.y),
        _ => format!("position = [{}, {}] {place}", at.x, at.y),
    };
    if let Some(news) = news {
        if part.is_some() {
            text.push_str(". This is only the part that changed");
        } else {
            let grown = f64::from(told.size.w) / looked.max(1) as f64;
            let shift = (f64::from(corner.0) * scale, f64::from(corner.1) * scale);
            let places: Vec<String> = news
                .iter()
                .map(|area| {
                    let mut area = area.map(|side| (side as f64 * grown).round() as i32);
                    area[0] -= shift.0 as i32;
                    area[1] -= shift.1 as i32;
                    format!("{area:?}")
                })
                .collect();
            text.push_str(&format!(
                ". Changed, inside this picture x scale: {}",
                places.join(", ")
            ));
        }
    }
    shot.request
        .answer(json!({ "png": base64(png.get_ref()), "text": text }));
}

/// The part of a picture with everything that changed, with room around it to
/// tell what it is. Nothing where that is most of the picture, or where there
/// may be changes that were not told.
fn changed_part(news: &[Area], grown: f64, (width, height): (u32, u32)) -> Option<[u32; 4]> {
    if news.is_empty() || news.len() >= TOLD {
        return None;
    }
    let from = news.iter().map(|[x, y, ..]| (*x, *y));
    let to = news.iter().map(|[x, y, w, h]| (x + w, y + h));
    let (left, top) = (from.clone().map(|p| p.0).min()?, from.map(|p| p.1).min()?);
    let (right, bottom) = (to.clone().map(|p| p.0).max()?, to.map(|p| p.1).max()?);
    let side = |from: usize, to: usize, least: u32, whole: u32| {
        let from = (from as f64 * grown) as u32;
        let to = (to as f64 * grown).ceil() as u32;
        let size = (to.saturating_sub(from) + 2 * AROUND_CHANGE)
            .max(least)
            .min(whole);
        let middle = from + to.saturating_sub(from) / 2;
        (middle.saturating_sub(size / 2).min(whole - size), size)
    };
    let (x, wide) = side(left, right, LEAST_WIDE, width);
    let (y, high) = side(top, bottom, LEAST_HIGH, height);
    let most = u64::from(width) * u64::from(height) / 2;
    (u64::from(wide) * u64::from(high) <= most).then_some([x, y, wide, high])
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for part in bytes.chunks(3) {
        let byte = |index: usize| u32::from(part.get(index).copied().unwrap_or(0));
        let value = byte(0) << 16 | byte(1) << 8 | byte(2);
        for index in 0..4 {
            if index <= part.len() {
                let letter = value >> (18 - 6 * index) & 63;
                text.push(char::from(LETTERS[letter as usize]));
            } else {
                text.push('=');
            }
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_small_change_is_cut_out() {
        let size = (1000, 800);
        let [x, y, w, h] = changed_part(&[[500, 400, 16, 16]], 1.0, size).unwrap();
        assert_eq!((w, h), (LEAST_WIDE, LEAST_HIGH));
        assert!(x <= 500 && y <= 400 && x + w >= 516 && y + h >= 416);
        let [x, y, ..] = changed_part(&[[0, 0, 16, 16]], 1.0, size).unwrap();
        assert_eq!((x, y), (0, 0));
        assert!(changed_part(&[[0, 0, 900, 700]], 1.0, size).is_none());
        assert!(changed_part(&[[0, 0, 16, 16]; TOLD], 1.0, size).is_none());
        assert!(changed_part(&[], 1.0, size).is_none());
        assert!(changed_part(&[[0, 0, 16, 16]], 1.0, (100, 80)).is_none());
    }

    #[test]
    fn bytes_become_text() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(&[255, 239, 190, 0]), "/+++AA==");
    }

    #[test]
    fn an_assistant_keeps_only_its_latest_views() {
        let mut shots = Shots::default();
        let key = |client, window| Key {
            client,
            window: Some(window),
            monitor: None,
            area: None,
            around: false,
        };
        shots.known(&key(2, 1));
        for window in 0..VIEWS as u32 + 3 {
            shots.known(&key(1, window));
            shots.known(&key(1, 0));
        }
        let has = |shots: &Shots, key: Key| shots.known.iter().any(|known| known.key == key);
        assert_eq!(shots.known.len(), VIEWS + 1);
        assert!(has(&shots, key(2, 1)) && has(&shots, key(1, 0)) && !has(&shots, key(1, 1)));
        shots.forget(1);
        assert_eq!(shots.known.len(), 1);
    }
}
