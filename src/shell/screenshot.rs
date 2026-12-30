use crate::i18n;
use crate::shell::pointer::clickable;
use smithay::input::pointer::CursorIcon;
use std::{
    fs,
    io::Cursor,
    path::PathBuf,
    process::Command,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

use crate::core::wake::wake;
use smithay::{
    backend::{
        input::{
            AbsolutePositionEvent, ButtonState, Event, InputBackend, InputEvent,
            PointerButtonEvent, PointerMotionEvent,
        },
        renderer::{
            element::{
                Kind,
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
            },
            gles::GlesRenderer,
        },
    },
    input::{
        keyboard::Keysym,
        pointer::{CursorImageStatus, MotionEvent},
    },
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER, Size},
};

use crate::{
    core::render::{self, Element, Programs},
    services::{
        screencast::{Reply, Source},
        settings, shortcuts, userdirs,
    },
    shell::theme::{self, Canvas, Sprite, accent},
    shell::{
        annotate::{self, Editor, Tool},
        decor::title_and_app,
        font::Font,
        panels::Still,
        prefs::page,
        shot_filter::{self, Choice},
    },
    state::Lume,
};

const BUTTONS: [(Mode, &str); 6] = [
    (Mode::Area, "Area"),
    (Mode::Window, "Window"),
    (Mode::Screen, "Screen"),
    (Mode::Edit, "Edit"),
    (Mode::Options, "Options"),
    (Mode::Cancel, "Cancel"),
];
/// With assistants, a selection can also become a filter of their pictures.
const FILTERING: [(Mode, &str); 7] = [
    (Mode::Area, "Area"),
    (Mode::Window, "Window"),
    (Mode::Screen, "Screen"),
    (Mode::Edit, "Edit"),
    (Mode::Filter, "Filter"),
    (Mode::Options, "Options"),
    (Mode::Cancel, "Cancel"),
];
const SHARE_BUTTONS: [(Mode, &str); 2] = [(Mode::Area, "Area"), (Mode::Cancel, "Cancel")];
const BUTTON: i32 = 116;
const BAR_HEIGHT: i32 = 44;
const BAR_TOP: i32 = 24;
const LEFT_BUTTON: u32 = 0x110;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Area,
    Window,
    Screen,
    /// Turns marking the picture before it is delivered on and off.
    Edit,
    /// Makes a filter for assistants out of the selection.
    Filter,
    Options,
    Cancel,
}

pub struct Shot {
    pixels: Vec<u8>,
    size: (i32, i32),
    zoom: f64,
    screen: Rectangle<i32, Logical>,
    frozen: Sprite,
    /// The same moment without panels, which pictures of windows are taken from.
    bare: Vec<u8>,
    bare_frozen: Sprite,
    shade: Sprite,
    windows: Vec<Rectangle<i32, Logical>>,
    mode: Mode,
    anchor: Option<Point<i32, Logical>>,
    selection: Option<Rectangle<i32, Logical>>,
    share: Option<Reply>,
    editor: Option<Marking>,
    /// The inside of each window and its application, the top one first.
    apps: Vec<(String, Rectangle<i32, Logical>)>,
    /// What the selection will filter, while that is asked.
    choice: Option<Choice>,
}

/// A selection being marked, and where it is shown on the screen.
struct Marking {
    editor: Editor,
    area: Rectangle<i32, Logical>,
    shown: Sprite,
    pressed: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Button {
    Tool(Tool),
    Color(usize),
    Undo,
    Copy,
    Save,
    Cancel,
}

const MARKING: [(Button, &str); 13] = [
    (Button::Tool(Tool::Pen), "Pen"),
    (Button::Tool(Tool::Arrow), "Arrow"),
    (Button::Tool(Tool::Box), "Box"),
    (Button::Tool(Tool::Text), "Text"),
    (Button::Tool(Tool::Blur), "Blur"),
    (Button::Color(0), ""),
    (Button::Color(1), ""),
    (Button::Color(2), ""),
    (Button::Color(3), ""),
    (Button::Undo, "Undo"),
    (Button::Copy, "Copy"),
    (Button::Save, "Save"),
    (Button::Cancel, "Cancel"),
];
const SWATCH: i32 = 30;
const WORD: i32 = 82;

/// A button of the marking's toolbar: where it is, what it does and its label.
type Placed = (Rectangle<i32, Logical>, Button, &'static str);

/// The toolbar of the marking and its buttons, in screen units.
fn marking_bar(width: i32) -> (Rectangle<i32, Logical>, Vec<Placed>) {
    let wide = |button| match button {
        Button::Color(_) => SWATCH,
        _ => WORD,
    };
    let total: i32 = MARKING.iter().map(|(button, _)| wide(*button)).sum::<i32>() + 8;
    let bar = Rectangle::new(
        ((width - total) / 2, BAR_TOP).into(),
        (total, BAR_HEIGHT).into(),
    );
    let mut x = bar.loc.x + 4;
    let buttons = MARKING
        .iter()
        .map(|&(button, label)| {
            let area = Rectangle::new(
                (x, BAR_TOP + 4).into(),
                (wide(button), BAR_HEIGHT - 8).into(),
            );
            x += wide(button);
            (area, button, label)
        })
        .collect();
    (bar, buttons)
}

/// A picture of `size` pixels, as large as fits under the toolbar without
/// growing past its real size.
fn placed(size: (u32, u32), zoom: f64, screen: Size<i32, Logical>) -> Rectangle<i32, Logical> {
    let real = (f64::from(size.0) / zoom, f64::from(size.1) / zoom);
    let top = BAR_TOP * 2 + BAR_HEIGHT;
    let room = (f64::from(screen.w - 48), f64::from(screen.h - top - 24));
    let factor = (room.0 / real.0).min(room.1 / real.1).min(1.0);
    let shown: Size<i32, Logical> = (
        ((real.0 * factor) as i32).max(1),
        ((real.1 * factor) as i32).max(1),
    )
        .into();
    let loc = (
        (screen.w - shown.w) / 2,
        top + (screen.h - top - shown.h) / 2,
    );
    Rectangle::new(loc.into(), shown)
}

fn sprite(picture: image::RgbaImage, size: Size<i32, Logical>) -> Sprite {
    let pixels = (picture.width() as i32, picture.height() as i32);
    Sprite {
        buffer: MemoryRenderBuffer::from_slice(
            &picture.into_raw(),
            smithay::backend::allocator::Fourcc::Abgr8888,
            pixels,
            1,
            smithay::utils::Transform::Normal,
            None,
        ),
        size,
        pixels,
    }
}

#[derive(Default)]
pub enum Screenshot {
    #[default]
    Idle,
    /// Waiting for the delay to pass, then for the next frame.
    Requested(Point<i32, Logical>, Option<Reply>, Instant),
    Open(Box<Shot>),
}

impl Screenshot {
    pub fn open(&self) -> bool {
        matches!(self, Screenshot::Open(_))
    }

    /// The question a region is being picked for.
    pub fn share(&self) -> Option<&Reply> {
        match self {
            Screenshot::Idle => None,
            Screenshot::Requested(_, share, _) => share.as_ref(),
            Screenshot::Open(shot) => shot.share.as_ref(),
        }
    }
}

fn buttons(sharing: bool) -> &'static [(Mode, &'static str)] {
    if sharing {
        &SHARE_BUTTONS
    } else if shot_filter::offered() {
        &FILTERING
    } else {
        &BUTTONS
    }
}

fn bar_area(width: i32, sharing: bool) -> Rectangle<i32, Logical> {
    let wide = BUTTON * buttons(sharing).len() as i32 + 8;
    Rectangle::new(
        ((width - wide) / 2, BAR_TOP).into(),
        (wide, BAR_HEIGHT).into(),
    )
}

fn button_at(width: i32, sharing: bool, point: Point<i32, Logical>) -> Option<Mode> {
    let bar = bar_area(width, sharing);
    if !bar.contains(point) {
        return None;
    }
    let index = (point.x - bar.loc.x - 4) / BUTTON;
    let buttons = buttons(sharing);
    buttons
        .get(index.clamp(0, buttons.len() as i32 - 1) as usize)
        .map(|(mode, _)| *mode)
}

fn spanned(from: Point<i32, Logical>, to: Point<i32, Logical>) -> Rectangle<i32, Logical> {
    Rectangle::new(
        (from.x.min(to.x), from.y.min(to.y)).into(),
        ((from.x - to.x).abs(), (from.y - to.y).abs()).into(),
    )
}

pub(crate) fn crop(
    pixels: &[u8],
    (width, height): (i32, i32),
    area: [i32; 4],
) -> Option<image::RgbaImage> {
    let [x, y, w, h] = area;
    let (x, y) = (x.clamp(0, width), y.clamp(0, height));
    let (w, h) = (w.min(width - x), h.min(height - y));
    if w <= 0 || h <= 0 || pixels.len() < (width * height * 4) as usize {
        return None;
    }
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for row in y..y + h {
        let start = ((row * width + x) * 4) as usize;
        data.extend_from_slice(&pixels[start..start + (w * 4) as usize]);
    }
    data.as_chunks_mut::<4>()
        .0
        .iter_mut()
        .for_each(|pixel| pixel[3] = 255);
    image::RgbaImage::from_raw(w as u32, h as u32, data)
}

fn file_name() -> String {
    let stamp = Command::new("date")
        .arg("+%Y-%m-%d %H-%M-%S")
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|text| text.trim().to_string())
        .unwrap_or_default();
    format!("{} {stamp}", i18n::tr("Screenshot"))
        .trim_end()
        .to_string()
}

fn save(png: &[u8]) -> std::io::Result<PathBuf> {
    use std::io::Write;

    let folder = userdirs::path("PICTURES", "Pictures").join(i18n::tr("Screenshots"));
    fs::create_dir_all(&folder)?;
    let name = file_name();
    for attempt in 1..100 {
        let suffix = if attempt > 1 {
            format!(" ({attempt})")
        } else {
            String::new()
        };
        let path = folder.join(format!("{name}{suffix}.png"));
        match fs::File::create_new(&path) {
            Ok(mut file) => {
                file.write_all(png)?;
                return Ok(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

fn solid(
    renderer: &mut GlesRenderer,
    zoom: f64,
    area: Rectangle<i32, Logical>,
    color: [u8; 4],
) -> Option<Element> {
    let mut canvas = Canvas::new(area.size.w, area.size.h);
    canvas.rounded((0, 0, area.size.w, area.size.h), 0, color);
    element(renderer, zoom, &canvas.into_buffer(), area.loc, None, None)
}

pub(crate) fn element(
    renderer: &mut GlesRenderer,
    zoom: f64,
    buffer: &Sprite,
    location: Point<i32, Logical>,
    source: Option<Rectangle<f64, Logical>>,
    size: Option<Size<i32, Logical>>,
) -> Option<Element> {
    MemoryRenderBufferRenderElement::from_buffer(
        renderer,
        location.to_f64().to_physical(zoom),
        &buffer.buffer,
        None,
        Some(source.unwrap_or_else(|| buffer.source())),
        Some(size.unwrap_or(buffer.size)),
        Kind::Unspecified,
    )
    .ok()
    .map(Element::Memory)
}

/// The frozen screen with only the selection lit, under the choices.
fn choice_elements(
    renderer: &mut GlesRenderer,
    shot: &Shot,
    choice: &Choice,
    bar: Option<Element>,
) -> Vec<Element> {
    let zoom = shot.zoom;
    let area = choice.shown;
    let source = Rectangle::<f64, Logical>::new(
        (f64::from(area.loc.x) * zoom, f64::from(area.loc.y) * zoom).into(),
        (f64::from(area.size.w) * zoom, f64::from(area.size.h) * zoom).into(),
    );
    let whole =
        Rectangle::<f64, Logical>::from_size((shot.size.0 as f64, shot.size.1 as f64).into());
    let mut elements: Vec<Element> = bar.into_iter().collect();
    elements.extend(element(
        renderer,
        zoom,
        &shot.frozen,
        area.loc,
        Some(source),
        Some(area.size),
    ));
    elements.extend(element(
        renderer,
        zoom,
        &shot.shade,
        (0, 0).into(),
        None,
        None,
    ));
    elements.extend(element(
        renderer,
        zoom,
        &shot.frozen,
        (0, 0).into(),
        Some(whole),
        Some(shot.screen.size),
    ));
    elements
}

fn marking_elements(
    renderer: &mut GlesRenderer,
    shot: &Shot,
    marking: &Marking,
    font: Option<&Font>,
) -> Vec<Element> {
    let zoom = shot.zoom;
    let (bar, buttons) = marking_bar(shot.screen.size.w);
    let mut canvas = Canvas::new(bar.size.w, bar.size.h);
    canvas.rounded((0, 0, bar.size.w, bar.size.h), 14, theme::raised());
    for (area, button, label) in buttons {
        let x = area.loc.x - bar.loc.x;
        let (width, height) = (area.size.w, area.size.h);
        let chosen = button == Button::Tool(marking.editor.tool);
        if chosen {
            canvas.rounded((x, 4, width - 4, height), 10, accent());
        }
        if let Button::Color(color) = button {
            if color == marking.editor.color {
                canvas.rounded((x + 3, 10, 24, 24), 12, theme::text());
            }
            canvas.rounded((x + 6, 13, 18, 18), 9, annotate::COLORS[color]);
        } else if let Some(font) = font {
            let label = i18n::tr(label);
            let left = x + (width - 4 - theme::text_width(Some(font), label)) / 2;
            let color = if chosen {
                theme::on_accent()
            } else {
                theme::text()
            };
            canvas.text(font, label, (left, 27), bar.size.w, color);
        }
    }
    let mut elements = Vec::new();
    elements.extend(element(
        renderer,
        zoom,
        &canvas.into_buffer(),
        bar.loc,
        None,
        None,
    ));
    let (width, height) = marking.editor.size();
    let whole = Rectangle::<f64, Logical>::from_size((f64::from(width), f64::from(height)).into());
    elements.extend(element(
        renderer,
        zoom,
        &marking.shown,
        marking.area.loc,
        Some(whole),
        Some(marking.area.size),
    ));
    elements.extend(element(
        renderer,
        zoom,
        &shot.shade,
        (0, 0).into(),
        None,
        None,
    ));
    let whole =
        Rectangle::<f64, Logical>::from_size((shot.size.0 as f64, shot.size.1 as f64).into());
    elements.extend(element(
        renderer,
        zoom,
        &shot.frozen,
        (0, 0).into(),
        Some(whole),
        Some(shot.screen.size),
    ));
    elements
}

impl Marking {
    /// The pixel of the picture under a point of the screen.
    fn at(&self, point: Point<i32, Logical>) -> annotate::At {
        let factor = f64::from(self.editor.size().0) / f64::from(self.area.size.w);
        (
            f64::from(point.x - self.area.loc.x) * factor,
            f64::from(point.y - self.area.loc.y) * factor,
        )
    }

    fn redraw(&mut self, font: Option<&Font>) {
        self.shown = sprite(self.editor.picture(font), self.area.size);
    }
}

/// Where a finished picture goes.
#[derive(Clone, Copy, PartialEq)]
enum Finish {
    /// As the settings say.
    Configured,
    Copy,
    Save,
}

impl Lume {
    pub fn request_screenshot(&mut self) {
        self.open_selection(None);
    }

    pub fn request_region(&mut self, reply: Reply) {
        self.open_selection(Some(reply));
    }

    fn open_selection(&mut self, share: Option<Reply>) {
        if self.shell.lock.is_none() && !self.shell.screenshot.open() {
            self.close_flyout();
            self.shell.menu.open = false;
            self.shell.context = None;
            self.shell.sheets.clear();
            // A region to share is picked at once.
            let delay = if share.is_some() {
                Duration::ZERO
            } else {
                Duration::from_secs(settings::SHOT_DELAY_SECONDS[settings::SHOT_DELAY.get()])
            };
            let at = self
                .active_screen()
                .map_or_else(Point::default, |screen| screen.loc);
            self.shell.screenshot = Screenshot::Requested(at, share, Instant::now() + delay);
            // One frame per second to count down, the last one to capture.
            for second in 1..=delay.as_secs() {
                let timer = Timer::from_duration(Duration::from_secs(second));
                let inserted = self.handle.insert_source(timer, |_, _, _| {
                    wake();
                    TimeoutAction::Drop
                });
                if let Err(error) = inserted {
                    eprintln!("screenshot delay: {error}");
                }
            }
        }
    }

    pub fn capture_screenshot(
        &mut self,
        renderer: &mut GlesRenderer,
        programs: &Programs,
        size: smithay::utils::Size<i32, smithay::utils::Physical>,
        origin: Point<i32, Logical>,
    ) {
        let Screenshot::Requested(at, _, due) = self.shell.screenshot else {
            return;
        };
        if self.shell.lock.is_some() {
            self.shell.screenshot = Screenshot::Idle;
            return;
        }
        if Instant::now() < due {
            return;
        }
        let Some(screen) = self.output_at(at) else {
            return;
        };
        if screen.loc != origin {
            return;
        }
        let share = match std::mem::take(&mut self.shell.screenshot) {
            Screenshot::Requested(_, share, _) => share,
            _ => None,
        };
        let zoom = self.scale();
        let mut picture = |lume: &mut Lume, still| {
            lume.shell.panels.still = Some(still);
            let captured = lume
                .elements(renderer, programs, size, screen.loc, true)
                .and_then(|elements| render::capture(renderer, &elements, size, zoom));
            lume.shell.panels.still = None;
            captured
        };
        let captured = picture(self, Still::Resting)
            .and_then(|pixels| Ok((pixels, picture(self, Still::Bare)?)));
        let (pixels, bare) = match captured {
            Ok(pictures) => pictures,
            Err(error) => {
                eprintln!("failed to capture the screen: {error}");
                return;
            }
        };
        let frozen = |pixels: &[u8]| Sprite {
            buffer: MemoryRenderBuffer::from_slice(
                pixels,
                smithay::backend::allocator::Fourcc::Abgr8888,
                (size.w, size.h),
                1,
                smithay::utils::Transform::Normal,
                None,
            ),
            size: screen.size,
            pixels: (size.w, size.h),
        };
        let mut shade = Canvas::new(screen.size.w, screen.size.h);
        shade.rounded((0, 0, screen.size.w, screen.size.h), 0, [0, 0, 0, 120]);
        let windows = self
            .space
            .elements()
            .rev()
            .filter_map(|window| {
                let location = self.space.element_location(window)?;
                let bar = self.bar_height(window);
                let area = Rectangle::new(
                    location - screen.loc - Point::from((0, bar)),
                    (window.geometry().size.w, window.geometry().size.h + bar).into(),
                );
                area.intersection(Rectangle::from_size(screen.size))
            })
            .collect();
        let apps = self
            .space
            .elements()
            .rev()
            .filter_map(|window| {
                let location = self.space.element_location(window)?;
                let area = Rectangle::new(location - screen.loc, window.geometry().size);
                Some((title_and_app(window).1, area))
            })
            .collect();
        self.cursor = CursorImageStatus::default_named();
        self.shell.screenshot = Screenshot::Open(Box::new(Shot {
            frozen: frozen(&pixels),
            bare_frozen: frozen(&bare),
            pixels,
            bare,
            size: (size.w, size.h),
            zoom,
            screen,
            shade: shade.into_buffer(),
            windows,
            mode: Mode::Area,
            anchor: None,
            selection: None,
            share,
            editor: None,
            apps,
            choice: None,
        }));
    }

    /// Seconds left before a delayed capture. The capture takes the request
    /// first, so the number is never in the picture.
    pub fn countdown(&self) -> Option<u64> {
        let Screenshot::Requested(_, _, due) = &self.shell.screenshot else {
            return None;
        };
        let left = due.saturating_duration_since(Instant::now());
        (!left.is_zero()).then(|| left.as_secs_f32().ceil() as u64)
    }

    pub fn screenshot_elements(
        &mut self,
        renderer: &mut GlesRenderer,
        origin: Point<i32, Logical>,
    ) -> Option<Vec<Element>> {
        let Screenshot::Open(shot) = &self.shell.screenshot else {
            return None;
        };
        if shot.screen.loc != origin {
            return None;
        }
        let zoom = shot.zoom;
        let logical: Size<i32, Logical> = shot.screen.size;
        if let Some(marking) = &shot.editor {
            let font = self.shell.art.font.as_ref();
            return Some(marking_elements(renderer, shot, marking, font));
        }
        if let Some(choice) = &shot.choice {
            let bar = self.filter_elements(renderer, zoom, logical.w);
            return Some(choice_elements(renderer, shot, choice, bar));
        }
        let bar = bar_area(logical.w, shot.share.is_some());
        let mut canvas = Canvas::new(bar.size.w, bar.size.h);
        canvas.rounded((0, 0, bar.size.w, bar.size.h), 14, theme::raised());
        let buttons = buttons(shot.share.is_some());
        let active = buttons.iter().position(|(mode, _)| *mode == shot.mode);
        if let Some(index) = active {
            let at = (4 + index as i32 * BUTTON) as f32;
            let x = self.shell.art.slides.at("shot-mode", at) as i32;
            canvas.rounded((x, 4, BUTTON - 4, BAR_HEIGHT - 8), 10, accent());
        }
        let font = self.shell.art.font.as_ref();
        for (index, (mode, label)) in buttons.iter().enumerate() {
            let x = 4 + index as i32 * BUTTON;
            let chosen = Some(index) == active;
            // No divider beside the highlight, which separates by itself.
            let beside = active.is_some_and(|active| index == active || index == active + 1);
            if index > 0 && !beside {
                canvas.rounded((x - 2, 12, 1, BAR_HEIGHT - 24), 0, theme::edge());
            }
            let color = if chosen {
                theme::on_accent()
            } else {
                theme::text()
            };
            let icon = match mode {
                Mode::Area => "crop",
                Mode::Window => "window",
                Mode::Screen => "display",
                Mode::Edit => "pencil",
                Mode::Filter => "search",
                Mode::Options => "sliders",
                Mode::Cancel => "close",
            };
            if *mode == Mode::Edit && settings::SHOT_EDIT.get() == 1 {
                canvas.rounded((x, 4, BUTTON - 4, BAR_HEIGHT - 8), 10, theme::soft());
            }
            let label = i18n::tr(label);
            if let Some(font) = font {
                let width = theme::text_width(Some(font), label);
                let left = x + (BUTTON - 4 - width - 22) / 2;
                canvas.glyph(icon, (left, 13), 17, color);
                canvas.text(font, label, (left + 22, 27), bar.size.w, color);
            }
        }
        let mut elements = Vec::new();
        elements.extend(element(
            renderer,
            zoom,
            &canvas.into_buffer(),
            bar.loc,
            None,
            None,
        ));
        if let Some(area) = shot.selection.filter(|area| !area.size.is_empty()) {
            let (w, h) = (area.size.w, area.size.h);
            for (offset, size) in [
                ((0, 0), (w, 2)),
                ((0, h - 2), (w, 2)),
                ((0, 0), (2, h)),
                ((w - 2, 0), (2, h)),
            ] {
                let edge = Rectangle::new(area.loc + Point::from(offset), size.into());
                elements.extend(solid(renderer, zoom, edge, accent()));
            }
            let source = Rectangle::<f64, Logical>::new(
                (area.loc.x as f64 * zoom, area.loc.y as f64 * zoom).into(),
                (w as f64 * zoom, h as f64 * zoom).into(),
            );
            let lit = match shot.mode {
                Mode::Window => &shot.bare_frozen,
                _ => &shot.frozen,
            };
            elements.extend(element(
                renderer,
                zoom,
                lit,
                area.loc,
                Some(source),
                Some(area.size),
            ));
        }
        elements.extend(element(
            renderer,
            zoom,
            &shot.shade,
            (0, 0).into(),
            None,
            None,
        ));
        let whole =
            Rectangle::<f64, Logical>::from_size((shot.size.0 as f64, shot.size.1 as f64).into());
        elements.extend(element(
            renderer,
            zoom,
            &shot.frozen,
            (0, 0).into(),
            Some(whole),
            Some(logical),
        ));
        Some(elements)
    }

    fn marking_pointer(&mut self, button: Option<(u32, ButtonState)>, point: Point<i32, Logical>) {
        let Screenshot::Open(shot) = &mut self.shell.screenshot else {
            return;
        };
        let width = shot.screen.size.w;
        let Some(marking) = &mut shot.editor else {
            return;
        };
        let font = self.shell.art.font.as_ref();
        let at = marking.at(point);
        let mut finish = None;
        match button {
            None if marking.pressed => marking.editor.drag(at),
            Some((LEFT_BUTTON, ButtonState::Pressed)) => {
                let pressed = marking_bar(width)
                    .1
                    .into_iter()
                    .find(|(area, ..)| area.contains(point));
                match pressed.map(|(_, button, _)| button) {
                    Some(Button::Tool(tool)) => {
                        marking.editor.commit(font);
                        marking.editor.tool = tool;
                    }
                    Some(Button::Color(color)) => marking.editor.color = color,
                    Some(Button::Undo) => marking.editor.undo(font),
                    Some(Button::Copy) => finish = Some(Finish::Copy),
                    Some(Button::Save) => finish = Some(Finish::Save),
                    Some(Button::Cancel) => {
                        self.shell.screenshot = Screenshot::Idle;
                        return;
                    }
                    None if marking.area.contains(point) => {
                        marking.editor.press(at, font);
                        marking.pressed = true;
                    }
                    None => return,
                }
            }
            Some((LEFT_BUTTON, ButtonState::Released)) if marking.pressed => {
                marking.editor.release(font);
                marking.pressed = false;
            }
            // Other buttons do not throw the marks away.
            _ => return,
        }
        marking.redraw(font);
        if let Some(finish) = finish {
            self.finish_marking(finish);
        }
    }

    fn marking_key(&mut self, key: Keysym, mods: u32) {
        let Screenshot::Open(shot) = &mut self.shell.screenshot else {
            return;
        };
        let Some(marking) = &mut shot.editor else {
            return;
        };
        let font = self.shell.art.font.as_ref();
        let control = mods & shortcuts::CTRL != 0;
        let mut finish = None;
        match key {
            Keysym::Escape if !marking.editor.typing() => {
                self.shell.screenshot = Screenshot::Idle;
                return;
            }
            Keysym::Escape => marking.editor.commit(font),
            Keysym::Return | Keysym::KP_Enter if marking.editor.typing() => {
                marking.editor.commit(font);
            }
            Keysym::Return | Keysym::KP_Enter => finish = Some(Finish::Configured),
            Keysym::BackSpace => marking.editor.erase(),
            Keysym::z | Keysym::Z if control => marking.editor.undo(font),
            Keysym::c | Keysym::C if control => finish = Some(Finish::Copy),
            Keysym::s | Keysym::S if control => finish = Some(Finish::Save),
            _ => match key.key_char() {
                Some(character) if !control => marking.editor.typed(character),
                _ => return,
            },
        }
        marking.redraw(font);
        if let Some(finish) = finish {
            self.finish_marking(finish);
        }
    }

    fn finish_marking(&mut self, finish: Finish) {
        let Screenshot::Open(shot) = std::mem::take(&mut self.shell.screenshot) else {
            return;
        };
        if let Some(mut marking) = shot.editor {
            let font = self.shell.art.font.as_ref();
            marking.editor.commit(font);
            let picture = marking.editor.picture(font);
            self.deliver_screenshot(picture, finish);
        }
    }

    pub fn screenshot_key(&mut self, key: Keysym, mods: u32) {
        if let Screenshot::Open(shot) = &self.shell.screenshot
            && shot.editor.is_some()
        {
            return self.marking_key(key, mods);
        }
        match key {
            Keysym::Escape => self.shell.screenshot = Screenshot::Idle,
            Keysym::Return | Keysym::KP_Enter => {
                if let Screenshot::Open(shot) = &self.shell.screenshot
                    && shot.choice.is_none()
                {
                    let whole = Rectangle::from_size(shot.screen.size);
                    self.finish_screenshot(shot.selection.unwrap_or(whole));
                }
            }
            _ => {}
        }
    }

    pub fn screenshot_cursor(&self, position: Point<f64, Logical>) -> CursorIcon {
        let Screenshot::Open(shot) = &self.shell.screenshot else {
            return CursorIcon::Default;
        };
        let local = position.to_i32_round::<i32>() - shot.screen.loc;
        if let Some(marking) = &shot.editor {
            let buttons = marking_bar(shot.screen.size.w).1;
            return if buttons.iter().any(|(area, ..)| area.contains(local)) {
                CursorIcon::Pointer
            } else if !marking.area.contains(local) {
                CursorIcon::Default
            } else if marking.editor.tool == Tool::Text {
                CursorIcon::Text
            } else {
                CursorIcon::Crosshair
            };
        }
        if shot.choice.is_some() {
            return clickable(shot_filter::choice_at(shot.screen.size.w, local).is_some());
        }
        let sharing = shot.share.is_some();
        clickable(button_at(shot.screen.size.w, sharing, local).is_some())
    }

    pub fn screenshot_pointer<I: InputBackend>(&mut self, event: InputEvent<I>) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let Screenshot::Open(shot) = &self.shell.screenshot else {
            return;
        };
        let screen = shot.screen;
        let Some(primary) = self.screen() else {
            return;
        };
        let (location, button, time) = match event {
            InputEvent::PointerMotion { event } => {
                let previous = pointer.current_location();
                (
                    self.clamp_pointer(previous, previous + event.delta()),
                    None,
                    event.time_msec(),
                )
            }
            InputEvent::PointerMotionAbsolute { event } => (
                event.position_transformed(primary.size) + primary.loc.to_f64(),
                None,
                event.time_msec(),
            ),
            InputEvent::PointerButton { event } => (
                pointer.current_location(),
                Some((event.button_code(), event.state())),
                event.time_msec(),
            ),
            _ => return,
        };
        pointer.motion(
            self,
            None,
            &MotionEvent {
                location,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
        pointer.frame(self);
        let local = location.to_i32_round::<i32>() - screen.loc;
        let Screenshot::Open(shot) = &mut self.shell.screenshot else {
            return;
        };
        let size = shot.screen.size;
        let point = Point::from((local.x.clamp(0, size.w), local.y.clamp(0, size.h)));
        if shot.editor.is_some() {
            self.marking_pointer(button, point);
            return;
        }
        if shot.choice.is_some() {
            match button {
                Some((LEFT_BUTTON, ButtonState::Pressed)) => {
                    if let Some(kind) = shot_filter::choice_at(size.w, point) {
                        let zoom = shot.zoom;
                        let choice = shot.choice.take();
                        self.shell.screenshot = Screenshot::Idle;
                        if let Some(choice) = choice {
                            self.keep_filter(kind, choice, zoom);
                        }
                    }
                }
                Some((_, ButtonState::Pressed)) => self.shell.screenshot = Screenshot::Idle,
                _ => {}
            }
            return;
        }
        let under = shot
            .windows
            .iter()
            .find(|area| area.contains(point))
            .copied();
        match button {
            None => match shot.mode {
                Mode::Window => shot.selection = under,
                _ => {
                    if let Some(anchor) = shot.anchor {
                        shot.selection = Some(spanned(anchor, point));
                    }
                }
            },
            Some((LEFT_BUTTON, ButtonState::Pressed)) => {
                match button_at(size.w, shot.share.is_some(), point) {
                    Some(Mode::Cancel) => self.shell.screenshot = Screenshot::Idle,
                    Some(Mode::Options) => {
                        self.shell.screenshot = Screenshot::Idle;
                        self.open_page(page::SCREENSHOT);
                    }
                    Some(Mode::Screen) => self.finish_screenshot(Rectangle::from_size(size)),
                    Some(Mode::Edit) => {
                        settings::SHOT_EDIT.set(1 - settings::SHOT_EDIT.get());
                        if let Err(error) = settings::save() {
                            eprintln!("screenshot: could not save: {error}");
                        }
                    }
                    Some(mode) => {
                        shot.mode = mode;
                        shot.selection = None;
                    }
                    None if shot.mode == Mode::Window => {
                        if let Some(area) = under {
                            self.finish_screenshot(area);
                        }
                    }
                    None => {
                        shot.anchor = Some(point);
                        shot.selection = None;
                    }
                }
            }
            Some((LEFT_BUTTON, ButtonState::Released)) => {
                if shot.anchor.take().is_some() {
                    match shot
                        .selection
                        .filter(|area| area.size.w > 4 && area.size.h > 4)
                    {
                        Some(area) => self.finish_screenshot(area),
                        None => shot.selection = None,
                    }
                }
            }
            Some((_, ButtonState::Pressed)) => self.shell.screenshot = Screenshot::Idle,
            Some(_) => {}
        }
    }

    fn finish_screenshot(&mut self, area: Rectangle<i32, Logical>) {
        let Screenshot::Open(mut shot) = std::mem::take(&mut self.shell.screenshot) else {
            return;
        };
        if shot.mode == Mode::Window {
            std::mem::swap(&mut shot.pixels, &mut shot.bare);
        }
        let physical = [
            (area.loc.x as f64 * shot.zoom).round() as i32,
            (area.loc.y as f64 * shot.zoom).round() as i32,
            (area.size.w as f64 * shot.zoom).round() as i32,
            (area.size.h as f64 * shot.zoom).round() as i32,
        ];
        if let Some(reply) = shot.share.take() {
            let [x, y, w, h] = physical;
            let (w, h) = (w.min(shot.size.0 - x), h.min(shot.size.1 - y));
            if w > 0 && h > 0 {
                reply.allow(Source {
                    window: None,
                    at: (shot.screen.loc + area.loc).into(),
                    logical: area.size.into(),
                    pixels: (w as u32, h as u32),
                    region: Some([x, y, w, h]),
                });
            }
            return;
        }
        if shot.mode == Mode::Filter {
            let center = area.loc + Point::from((area.size.w / 2, area.size.h / 2));
            let window = shot.apps.iter().find(|(_, window)| window.contains(center));
            let found = window.and_then(|(app, window)| {
                let shown = area.intersection(*window)?;
                Some((app.clone(), *window, shown))
            });
            let Some((app, window, shown)) = found else {
                self.services.notifications.poster().post(
                    "capture",
                    i18n::tr("Filter not added"),
                    i18n::tr("Select inside a window"),
                );
                return;
            };
            let physical = [shown.loc.x, shown.loc.y, shown.size.w, shown.size.h]
                .map(|side| (f64::from(side) * shot.zoom).round() as i32);
            let Some(picture) = crop(&shot.pixels, shot.size, physical) else {
                return;
            };
            shot.choice = Some(Choice {
                app,
                area: Rectangle::new(shown.loc - window.loc, shown.size),
                shown,
                picture,
            });
            (shot.anchor, shot.selection) = (None, None);
            self.shell.screenshot = Screenshot::Open(shot);
            return;
        }
        let Some(image) = crop(&shot.pixels, shot.size, physical) else {
            return;
        };
        if settings::SHOT_EDIT.get() == 1 {
            let area = placed(image.dimensions(), shot.zoom, shot.screen.size);
            shot.editor = Some(Marking {
                shown: sprite(image.clone(), area.size),
                editor: Editor::new(image, shot.zoom),
                area,
                pressed: false,
            });
            (shot.anchor, shot.selection) = (None, None);
            self.shell.screenshot = Screenshot::Open(shot);
            return;
        }
        self.deliver_screenshot(image, Finish::Configured);
    }

    fn deliver_screenshot(&mut self, image: image::RgbaImage, finish: Finish) {
        let keep = match finish {
            Finish::Configured => settings::SHOT_SAVE.get() == 1,
            Finish::Copy => false,
            Finish::Save => true,
        };
        let copy = !keep || finish == Finish::Configured && settings::SHOT_COPY.get() == 1;
        let (sender, receiver) = mpsc::channel();
        if copy {
            self.shell.screenshot_png = Some(receiver);
        }
        let notifications = self.services.notifications.poster();
        thread::spawn(move || {
            let failed = |error: &dyn std::fmt::Display| {
                let title = i18n::tr("Screenshot not saved");
                notifications.post("warning", title, &error.to_string());
            };
            let mut png = Cursor::new(Vec::new());
            if let Err(error) = image.write_to(&mut png, image::ImageFormat::Png) {
                return failed(&error);
            }
            let png: Arc<[u8]> = png.into_inner().into();
            if copy {
                let _ = sender.send(png.clone());
                wake();
            }
            if !keep {
                let title = i18n::tr("Screenshot copied");
                return notifications.post("capture", title, "");
            }
            match save(&png) {
                Ok(path) => {
                    let file = path.file_name().unwrap_or_default().to_string_lossy();
                    let detail = if copy {
                        i18n::fill("{}, also copied", &[&file])
                    } else {
                        file.into_owned()
                    };
                    notifications.post("capture", i18n::tr("Screenshot saved"), &detail);
                }
                Err(error) => failed(&error),
            }
        });
    }

    pub fn advance_screenshot(&mut self) {
        let Some(result) = self
            .shell
            .screenshot_png
            .as_ref()
            .map(mpsc::Receiver::try_recv)
        else {
            return;
        };
        if matches!(result, Err(mpsc::TryRecvError::Empty)) {
            return;
        }
        self.shell.screenshot_png = None;
        if let Ok(png) = result {
            self.set_clipboard_image(png);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_stays_inside_the_screen() {
        let pixels = vec![7; 4 * 3 * 4];
        let image = crop(&pixels, (4, 3), [2, 1, 10, 10]).unwrap();
        assert_eq!(image.dimensions(), (2, 2));
        assert_eq!(image.get_pixel(0, 0).0, [7, 7, 7, 255]);
        assert!(crop(&pixels, (4, 3), [4, 0, 2, 2]).is_none());
    }

    #[test]
    fn a_selection_dragged_backwards_is_normalized() {
        let area = spanned((10, 8).into(), (4, 2).into());
        assert_eq!(area, Rectangle::new((4, 2).into(), (6, 6).into()));
    }
}
