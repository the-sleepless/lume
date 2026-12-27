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
        settings, userdirs,
    },
    shell::prefs::page,
    shell::theme::{self, Canvas, Sprite, accent},
    state::Lume,
};

const BUTTONS: [(Mode, &str); 5] = [
    (Mode::Area, "Area"),
    (Mode::Window, "Window"),
    (Mode::Screen, "Screen"),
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
    Options,
    Cancel,
}

pub struct Shot {
    pixels: Vec<u8>,
    size: (i32, i32),
    zoom: f64,
    screen: Rectangle<i32, Logical>,
    frozen: Sprite,
    shade: Sprite,
    windows: Vec<Rectangle<i32, Logical>>,
    mode: Mode,
    anchor: Option<Point<i32, Logical>>,
    selection: Option<Rectangle<i32, Logical>>,
    share: Option<Reply>,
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
}

fn buttons(sharing: bool) -> &'static [(Mode, &'static str)] {
    if sharing { &SHARE_BUTTONS } else { &BUTTONS }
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

fn element(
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
        let captured = self
            .elements(renderer, programs, size, screen.loc, true)
            .and_then(|elements| render::capture(renderer, &elements, size, zoom));
        let pixels = match captured {
            Ok(pixels) => pixels,
            Err(error) => {
                eprintln!("failed to capture the screen: {error}");
                return;
            }
        };
        let frozen = MemoryRenderBuffer::from_slice(
            &pixels,
            smithay::backend::allocator::Fourcc::Abgr8888,
            (size.w, size.h),
            1,
            smithay::utils::Transform::Normal,
            None,
        );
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
        self.cursor = CursorImageStatus::default_named();
        self.shell.screenshot = Screenshot::Open(Box::new(Shot {
            pixels,
            size: (size.w, size.h),
            zoom,
            screen,
            frozen: Sprite {
                buffer: frozen,
                size: screen.size,
                pixels: (size.w, size.h),
            },
            shade: shade.into_buffer(),
            windows,
            mode: Mode::Area,
            anchor: None,
            selection: None,
            share,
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
                Mode::Options => "sliders",
                Mode::Cancel => "close",
            };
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
            elements.extend(element(
                renderer,
                zoom,
                &shot.frozen,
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

    pub fn screenshot_key(&mut self, key: Keysym) {
        match key {
            Keysym::Escape => self.shell.screenshot = Screenshot::Idle,
            Keysym::Return | Keysym::KP_Enter => {
                if let Screenshot::Open(shot) = &self.shell.screenshot {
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
        let Some(image) = crop(&shot.pixels, shot.size, physical) else {
            return;
        };
        let keep = settings::SHOT_SAVE.get() == 1;
        let copy = !keep || settings::SHOT_COPY.get() == 1;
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
