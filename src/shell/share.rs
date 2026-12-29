//! Screen sharing as the user sees it: the request, the frames sent while it
//! runs and the indicator that stops it.

use crate::shell::pointer::clickable;
use smithay::input::pointer::CursorIcon;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use smithay::{
    backend::renderer::{
        damage::OutputDamageTracker,
        element::AsRenderElements,
        element::surface::WaylandSurfaceRenderElement,
        element::{Kind, memory::MemoryRenderBufferRenderElement, utils::RescaleRenderElement},
        gles::GlesRenderer,
    },
    desktop::Window,
    output::Output,
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{IsAlive, Logical, Physical, Point, Rectangle, Size, Transform},
};

use crate::{
    core::{
        render::{self, Element},
        wake::wake,
    },
    services::{cast_stream, screencast::Event},
    shell::prefs::page,
    shell::{
        screenshot,
        theme::{self, Canvas},
    },
    state::Lume,
};

const WIDTH: i32 = 270;
const HEIGHT: i32 = 36;
const STOP: (i32, i32, i32, i32) = (196, 5, 68, 26);
const INTERVAL: Duration = Duration::from_millis(33);

enum Target {
    Monitor(Output),
    Window(Window),
}

pub struct Cast {
    session: String,
    target: Target,
    screen: Rectangle<i32, Logical>,
    pixels: Size<i32, Physical>,
    full: Size<i32, Physical>,
    crop: Option<Rectangle<i32, Physical>>,
    cursor: bool,
    stream: cast_stream::Stream,
    changes: OutputDamageTracker,
    sent: Option<Instant>,
    retry: bool,
}

impl Cast {
    fn send(&mut self, renderer: &mut GlesRenderer, elements: &[Element], zoom: f64) -> bool {
        if self.sent.is_some_and(|sent| sent.elapsed() < INTERVAL) {
            return !std::mem::replace(&mut self.retry, true);
        }
        self.retry = false;
        match self.changes.damage_output(1, elements) {
            Ok((None, _)) => return false,
            Ok((Some(damage), _))
                if self
                    .crop
                    .is_some_and(|crop| !damage.iter().any(|area| area.overlaps(crop))) =>
            {
                return false;
            }
            _ => {}
        }
        let captured =
            render::capture(renderer, elements, self.full, zoom).map(|pixels| match self.crop {
                Some(area) => {
                    let area = [area.loc.x, area.loc.y, area.size.w, area.size.h];
                    screenshot::crop(&pixels, (self.full.w, self.full.h), area)
                        .map(|image| image.into_raw())
                }
                None => Some(pixels),
            });
        match captured {
            Ok(Some(pixels)) => self.stream.frame(Arc::from(pixels)),
            Ok(None) => {}
            Err(error) => eprintln!("failed to capture for sharing: {error}"),
        }
        self.sent = Some(Instant::now());
        false
    }
}

fn fit(window: &Window, pixels: Size<i32, Physical>, zoom: f64) -> f64 {
    let now = window.geometry().size.to_f64().to_physical(zoom);
    (pixels.w as f64 / now.w.max(1.0))
        .min(pixels.h as f64 / now.h.max(1.0))
        .min(1.0)
}

/// The window with its menus. `from` is the corner of the picture in it.
pub fn window_elements(
    renderer: &mut GlesRenderer,
    window: &Window,
    pixels: Size<i32, Physical>,
    zoom: f64,
    from: Point<i32, Logical>,
) -> Vec<Element> {
    let geometry = window.geometry();
    let factor = fit(window, pixels, zoom);
    let offset: Point<i32, Physical> = (geometry.loc + from)
        .to_f64()
        .to_physical(zoom)
        .to_i32_round();
    window
        .render_elements::<WaylandSurfaceRenderElement<GlesRenderer>>(
            renderer,
            Point::default() - offset,
            zoom.into(),
            1.0,
        )
        .into_iter()
        .map(|element| {
            Element::Window(RescaleRenderElement::from_element(
                element,
                Point::default(),
                factor,
            ))
        })
        .collect()
}

impl Lume {
    pub fn advance_screencast(&mut self) {
        if self.services.global_shortcuts.sync()
            && let Some(prefs) = self.prefs()
        {
            prefs.revision += 1;
        }
        if self.services.global_shortcuts.take_configure() {
            self.open_page(page::SHORTCUTS);
        }
        while let Some(event) = self.services.screencast.next() {
            match event {
                Event::Ask { app, types, reply } => {
                    if self.outputs.castable && self.shell.lock.is_none() {
                        self.ask_to_share(app, types, reply);
                    }
                }
                Event::Started {
                    session,
                    source,
                    cursor,
                    stream,
                } => {
                    let pixels = Size::from((source.pixels.0 as i32, source.pixels.1 as i32));
                    let mut screen = Rectangle::new(source.at.into(), source.logical.into());
                    let mut full = pixels;
                    let crop = source
                        .region
                        .map(|[x, y, w, h]| Rectangle::new((x, y).into(), (w, h).into()));
                    if crop.is_some()
                        && let Some(monitor) = self.output_at(source.at.into())
                        && let Some(mode) = self
                            .space
                            .outputs()
                            .find(|output| self.space.output_geometry(output) == Some(monitor))
                            .and_then(|output| {
                                Some(
                                    output
                                        .current_transform()
                                        .transform_size(output.current_mode()?.size),
                                )
                            })
                    {
                        (screen, full) = (monitor, mode);
                    }
                    let target = match source.window {
                        Some(window) => Some(Target::Window(window)),
                        None => self
                            .space
                            .outputs()
                            .find(|output| self.shows(output, screen, full))
                            .cloned()
                            .map(Target::Monitor),
                    };
                    let Some(target) = target else {
                        self.services.screencast.close(session);
                        continue;
                    };
                    let screen = match target {
                        Target::Monitor(_) => screen,
                        Target::Window(_) => self.output_at(source.at.into()).unwrap_or(screen),
                    };
                    let zoom = self.scale();
                    self.shell.casts.push(Cast {
                        session,
                        target,
                        screen,
                        pixels,
                        full,
                        crop,
                        cursor,
                        stream,
                        changes: OutputDamageTracker::new(full, zoom, Transform::Normal),
                        sent: None,
                        retry: false,
                    });
                    wake();
                }
                Event::Withdrawn { session } => self.withdraw_share(&session),
                Event::Ended { session } => {
                    self.withdraw_share(&session);
                    self.shell.casts.retain(|cast| cast.session != session);
                }
            }
        }
        let mut casts = std::mem::take(&mut self.shell.casts);
        casts.retain(|cast| {
            let same = match &cast.target {
                Target::Monitor(output) => self.shows(output, cast.screen, cast.full),
                Target::Window(window) => window.alive(),
            };
            if !same {
                self.services.screencast.close(cast.session.clone());
            }
            same
        });
        self.shell.casts = casts;
    }

    fn shows(
        &self,
        output: &Output,
        area: Rectangle<i32, Logical>,
        pixels: Size<i32, Physical>,
    ) -> bool {
        let now = output
            .current_mode()
            .map(|mode| output.current_transform().transform_size(mode.size));
        self.space.output_geometry(output) == Some(area) && now == Some(pixels)
    }

    pub fn stop_sharing(&mut self) {
        for cast in std::mem::take(&mut self.shell.casts) {
            self.services.screencast.close(cast.session);
        }
    }

    pub fn shared_windows(&self) -> Vec<Window> {
        self.shell
            .casts
            .iter()
            .filter_map(|cast| match &cast.target {
                Target::Window(window) => Some(window.clone()),
                Target::Monitor(_) => None,
            })
            .collect()
    }

    pub fn pointed_shared_windows(&self) -> Vec<(Window, Point<i32, Logical>)> {
        let Some(position) = self
            .seat
            .get_pointer()
            .map(|pointer| pointer.current_location())
        else {
            return Vec::new();
        };
        let Some((under, _)) = self.space.element_under(position) else {
            return Vec::new();
        };
        let Some(location) = self.space.element_location(under) else {
            return Vec::new();
        };
        self.shell
            .casts
            .iter()
            .filter(|cast| cast.cursor)
            .filter_map(|cast| match &cast.target {
                Target::Window(window) if window == under => {
                    let inside = position - location.to_f64();
                    let factor = fit(window, cast.pixels, self.scale());
                    let origin = position - Point::from((inside.x * factor, inside.y * factor));
                    Some((window.clone(), origin.to_i32_round()))
                }
                _ => None,
            })
            .collect()
    }

    /// Sends the frame being drawn to whoever shares this monitor. The pointer
    /// is the first `pointer` elements. Nothing is sent while locked.
    pub fn feed_casts(
        &mut self,
        renderer: &mut GlesRenderer,
        elements: &[Element],
        pointer: usize,
        size: Size<i32, Physical>,
        origin: Point<i32, Logical>,
    ) {
        if self.shell.lock.is_some() {
            return;
        }
        let zoom = self.scale();
        let mut later = false;
        for cast in &mut self.shell.casts {
            if !matches!(cast.target, Target::Monitor(_))
                || cast.screen.loc != origin
                || cast.full != size
            {
                continue;
            }
            let shown = if cast.cursor {
                elements
            } else {
                &elements[pointer..]
            };
            later |= cast.send(renderer, shown, zoom);
        }
        self.feed_later(later);
    }

    pub fn feed_window_casts(
        &mut self,
        renderer: &mut GlesRenderer,
        mut pointers: Vec<(Window, Vec<Element>)>,
    ) {
        if self.shell.lock.is_some() {
            return;
        }
        let zoom = self.scale();
        let mut later = false;
        for cast in &mut self.shell.casts {
            let Target::Window(window) = &cast.target else {
                continue;
            };
            let mut elements = pointers
                .iter()
                .position(|(pointed, _)| pointed == window)
                .map(|index| pointers.swap_remove(index).1)
                .unwrap_or_default();
            elements.extend(window_elements(
                renderer,
                window,
                cast.pixels,
                zoom,
                Point::default(),
            ));
            later |= cast.send(renderer, &elements, zoom);
        }
        self.feed_later(later);
    }

    fn feed_later(&self, later: bool) {
        if !later {
            return;
        }
        let timer = Timer::from_duration(INTERVAL);
        let inserted = self.handle.insert_source(timer, |_, _, _| {
            wake();
            TimeoutAction::Drop
        });
        if let Err(error) = inserted {
            eprintln!("screen sharing: {}", error.error);
        }
    }

    fn indicator_area(&self, screen: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
        let (top, ..) = self.reserved_on(screen);
        // Under the buttons of whoever picks a region.
        let down = if self.shell.screenshot.open() { 72 } else { 8 };
        Rectangle::new(
            screen.loc + Point::from(((screen.size.w - WIDTH) / 2, top + down)),
            (WIDTH, HEIGHT).into(),
        )
    }

    /// Drawn above the frame after it was captured, so it is never shared.
    pub fn share_indicator(
        &mut self,
        renderer: &mut GlesRenderer,
        origin: Point<i32, Logical>,
    ) -> Option<Element> {
        if self.shell.lock.is_some() {
            return None;
        }
        let cast = self
            .shell
            .casts
            .iter()
            .find(|cast| cast.screen.loc == origin)?;
        let label = match (&cast.target, cast.crop) {
            (Target::Window(_), _) => "Sharing a window",
            (_, Some(_)) => "Sharing part of screen",
            _ => "Sharing this screen",
        };
        let screen = self.output_at(origin)?;
        let area = self.indicator_area(screen);
        let key = format!(
            "sharing-{label}-{}-{:?}",
            crate::services::settings::light(),
            theme::accent()
        );
        let sprite = self
            .shell
            .art
            .cached(key, (WIDTH, HEIGHT), |canvas: &mut Canvas, font, _| {
                canvas.card((0, 0, WIDTH, HEIGHT), 12);
                canvas.rounded((14, 13, 10, 10), 5, theme::alarm());
                canvas.button(STOP, 8, false);
                if let Some(font) = font {
                    canvas.text(font, label, (34, 23), STOP.0 - 4, theme::text());
                    canvas.text(
                        font,
                        "Stop",
                        (STOP.0 + 20, 23),
                        STOP.0 + STOP.2,
                        theme::text(),
                    );
                }
            });
        let location = (area.loc - origin).to_f64().to_physical(self.scale());
        MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            location,
            &sprite.buffer,
            None,
            Some(sprite.source()),
            Some(sprite.size),
            Kind::Unspecified,
        )
        .ok()
        .map(Element::Memory)
    }

    pub fn indicator_cursor(&self, position: Point<f64, Logical>) -> Option<CursorIcon> {
        let point = position.to_i32_floor::<i32>();
        let local = self.shell.casts.iter().find_map(|cast| {
            let area = self.indicator_area(cast.screen);
            area.contains(point).then(|| point - area.loc)
        })?;
        let (x, y, w, h) = STOP;
        Some(clickable(
            Rectangle::new((x, y).into(), (w, h).into()).contains(local),
        ))
    }

    /// Returns whether the press was on an indicator.
    pub fn click_indicator(&mut self, position: Point<f64, Logical>) -> bool {
        let point = position.to_i32_floor::<i32>();
        let hit = self.shell.casts.iter().find_map(|cast| {
            let area = self.indicator_area(cast.screen);
            area.contains(point).then(|| point - area.loc)
        });
        let Some(local) = hit else {
            return false;
        };
        let (x, y, w, h) = STOP;
        if Rectangle::new((x, y).into(), (w, h).into()).contains(local) {
            self.stop_sharing();
        }
        true
    }
}
