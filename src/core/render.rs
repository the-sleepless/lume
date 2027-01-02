use std::time::Instant;

use crate::core::xwayland::surface_of;
use crate::shell::panels;
use crate::shell::popups::POPUPS;
use crate::shell::shadow::{self, Depth};
use crate::shell::theme::{self, Art, Sprite};
use std::sync::atomic::{AtomicBool, Ordering};

use smithay::{
    backend::{
        allocator::Fourcc,
        egl::EGLDevice,
        renderer::{
            Bind, Blit, ExportMem, Frame, Offscreen, Renderer, TextureFilter,
            damage::OutputDamageTracker,
            element::{
                AsRenderElements, Id, Kind,
                memory::MemoryRenderBufferRenderElement,
                surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
                texture::TextureRenderElement,
                utils::RescaleRenderElement,
            },
            gles::{
                GlesError, GlesRenderer, GlesTarget, GlesTexProgram, GlesTexture, Uniform,
                UniformName, UniformType, element::TextureShaderElement,
            },
            utils::{DamageBag, DamageSnapshot},
        },
    },
    desktop::Window,
    render_elements,
    utils::{Logical, Physical, Point, Rectangle, Scale, Size, Transform},
};

use crate::core::layout::GAP;
use crate::services::appearance;
use crate::shell::overview::Piece;
use crate::{
    core::corners::Rounded,
    core::glass::Glass,
    services::{settings, system},
    state::Lume,
};

pub const BACKGROUND: [f32; 4] = [0.067, 0.071, 0.078, 1.0];
const SHRINK: i32 = 4;
const DURATION: f32 = 0.22;
const FADE: f32 = 0.6;
const SETTLE: f32 = 0.15;
const SHEETS: usize = 3 + POPUPS;

pub fn duration() -> f32 {
    DURATION * settings::motion().unwrap_or(0.0).max(0.01)
}

render_elements! {
    pub Element<=GlesRenderer>;
    Window=RescaleRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>,
    Decoration=RescaleRenderElement<MemoryRenderBufferRenderElement<GlesRenderer>>,
    Memory=MemoryRenderBufferRenderElement<GlesRenderer>,
    Glass=Glass,
    Rounded=Rounded,
    Picture=RescaleRenderElement<TextureRenderElement<GlesTexture>>,
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Effect {
    Open,
    Restore,
    Minimize(Point<i32, Logical>),
    Glide(Rectangle<i32, Logical>),
    Enter(i32),
    Leave(Point<i32, Logical>, i32),
}

type Layer = (Sprite, Point<i32, Logical>, f32);

/// Something painted on its own piece of glass.
#[derive(Clone)]
pub struct Sheet {
    layers: Vec<Layer>,
    glass: (Rectangle<i32, Logical>, f32),
    alpha: f32,
}

/// The renderer only deletes dropped textures when asked: without this, every
/// closed or resized window stays in memory.
pub fn release_textures(renderer: &mut GlesRenderer) {
    if let Err(error) = renderer.cleanup_texture_cache() {
        eprintln!("textures were not released: {error}");
    }
}

impl Sheet {
    /// A picture that covers its glass.
    fn whole(layer: Layer, radius: f32) -> Self {
        Self {
            glass: (Rectangle::new(layer.1, layer.0.size), radius),
            alpha: layer.2,
            layers: vec![layer],
        }
    }
}

/// Without blur what is behind stays sharp, so less of it is let through.
fn thicker(solid: f32) -> f32 {
    if software() {
        1.0 - (1.0 - solid) * 0.4
    } else {
        solid
    }
}

#[derive(Default)]
pub struct Sheets {
    shown: [Option<Sheet>; SHEETS],
    fading: [Option<(Sheet, Instant)>; SHEETS],
}

impl Sheets {
    /// Drops closed menus without the fade, so a capture does not include them.
    pub fn clear(&mut self) {
        self.shown = Default::default();
        self.fading = Default::default();
    }

    fn follow(&mut self, slot: usize, current: Option<Sheet>) {
        if current.is_some() {
            self.fading[slot] = None;
        } else if let Some(gone) = self.shown[slot].take() {
            self.fading[slot] = Some((gone, Instant::now()));
        }
        self.shown[slot] = current;
    }

    fn leaving(&mut self, slot: usize) -> Option<Sheet> {
        let (sheet, since) = self.fading[slot].as_ref()?;
        let progress = since.elapsed().as_secs_f32() / (duration() * FADE);
        if progress >= 1.0 || settings::motion().is_none() {
            self.fading[slot] = None;
            return None;
        }
        let mut sheet = sheet.clone();
        let left = 1.0 - ease(progress);
        sheet.alpha *= left;
        for layer in &mut sheet.layers {
            layer.2 *= left;
        }
        Some(sheet)
    }
}

pub fn approach(value: f32, target: f32, step: f32) -> f32 {
    if value < target {
        (value + step).min(target)
    } else {
        (value - step).max(target)
    }
}

fn blend(from: i32, to: i32, progress: f32) -> i32 {
    from + ((to - from) as f32 * progress).round() as i32
}

/// How far the blur reaches. With high contrast the glass is opaque.
fn spread() -> f32 {
    if settings::CONTRAST.get() == 1 {
        return 0.0;
    }
    2.8 * settings::BLUR.get() as f32 / 100.0
}

pub struct Backdrop {
    size: Size<i32, Physical>,
    scale: f64,
    texture: GlesTexture,
    across: GlesTexture,
    blurred: GlesTexture,
    tracker: OutputDamageTracker,
    spread: f32,
    drawn: bool,
    /// Where the picture behind the glass changed, in the texture's pixels.
    damage: DamageBag<i32, Physical>,
    /// Changes when the textures are made again, which voids `damage`.
    id: Id,
}

/// What a pane of glass needs to know about the picture behind it.
struct Behind {
    texture: GlesTexture,
    damage: DamageSnapshot<i32, Physical>,
    id: Id,
}

impl Backdrop {
    fn behind(&self, texture: &GlesTexture) -> Behind {
        Behind {
            texture: texture.clone(),
            damage: self.damage.snapshot(),
            id: self.id.clone(),
        }
    }
}

/// `areas` grown by `(x, y)` and cut to `size`.
fn grown(
    areas: &[Rectangle<i32, Physical>],
    (x, y): (i32, i32),
    size: Size<i32, Physical>,
) -> Vec<Rectangle<i32, Physical>> {
    let all = Rectangle::from_size(size);
    areas
        .iter()
        .filter_map(|area| {
            Rectangle::new(
                area.loc - Point::from((x, y)),
                area.size + (x * 2, y * 2).into(),
            )
            .intersection(all)
        })
        .collect()
}

pub struct Programs {
    glass: GlesTexProgram,
    blur: GlesTexProgram,
    pub corners: GlesTexProgram,
}

static SOFTWARE: AtomicBool = AtomicBool::new(false);

pub fn software() -> bool {
    SOFTWARE.load(Ordering::Relaxed)
}

fn blur_pass(
    renderer: &mut GlesRenderer,
    program: &GlesTexProgram,
    source: &GlesTexture,
    target: &mut GlesTexture,
    size: Size<i32, Physical>,
    step: (f32, f32),
    areas: &[Rectangle<i32, Physical>],
) -> Result<(), GlesError> {
    let mut bound = renderer.bind(target)?;
    let mut frame = renderer.render(&mut bound, size, Transform::Normal)?;
    let all = Rectangle::from_size(size);
    frame.render_texture_from_to(
        source,
        Rectangle::from_size((size.w, size.h).into()).to_f64(),
        all,
        areas,
        &[],
        Transform::Normal,
        1.0,
        Some(program),
        &[
            Uniform::new("u_step", [step.0, step.1]),
            Uniform::new("u_half", [0.5 / size.w as f32, 0.5 / size.h as f32]),
        ],
    )?;
    let _ = frame.finish()?;
    Ok(())
}

pub struct Transition {
    pub window: Window,
    pub effect: Effect,
    start: Option<Instant>,
    asked: Instant,
}

pub fn ease(progress: f32) -> f32 {
    if settings::motion().is_none() {
        return 1.0;
    }
    1.0 - (1.0 - progress.clamp(0.0, 1.0)).powi(3)
}

impl Lume {
    pub fn scale(&self) -> f64 {
        self.space
            .outputs()
            .next()
            .map_or(1.0, |output| output.current_scale().fractional_scale())
    }

    fn overlay_layers(&mut self, size: Size<i32, Physical>) -> Vec<Layer> {
        let mut veils = Vec::new();
        if self.blanked {
            veils.push([0, 0, 0, 255]);
        } else if !self.outputs.night_in_gamma {
            // Without gamma tables, both are drawn over the picture.
            if settings::night() {
                let strength = (6000 - settings::WARMTH.get()) as f32 / 4000.0;
                veils.push([255, 128, 24, (strength * 56.0) as u8]);
            }
            let dimmed = 100 - system::picture_brightness();
            if dimmed > 0 {
                veils.push([0, 0, 0, (dimmed * 255 / 100) as u8]);
            }
        }
        let mut layers = self.countdown_layer(size);
        for color in veils {
            let key = format!("veil-{}-{}-{color:?}", size.w, size.h);
            let buffer = self
                .shell
                .art
                .cached(key, (size.w, size.h), |canvas, _, _| {
                    canvas.rounded((0, 0, size.w, size.h), 0, color);
                });
            layers.push((buffer, Point::from((0, 0)), 1.0));
        }
        layers
    }

    fn countdown_layer(&mut self, size: Size<i32, Physical>) -> Vec<Layer> {
        let Some(seconds) = self.countdown() else {
            return Vec::new();
        };
        let text = seconds.to_string();
        let buffer =
            self.shell
                .art
                .cached(format!("countdown-{text}"), (56, 56), |canvas, font, _| {
                    canvas.rounded((0, 0, 56, 56), 28, theme::raised());
                    if let Some(font) = font {
                        let wide = theme::text_width(Some(font), &text);
                        canvas.text(font, &text, ((56 - wide) / 2, 33), 56, theme::text());
                    }
                });
        vec![(buffer, Point::from(((size.w - 56) / 2, 48)), 1.0)]
    }

    pub fn animate(&mut self, window: Window, effect: Effect) {
        self.windows.transitions.retain(|t| t.window != window);
        self.windows.transitions.push(Transition {
            window,
            effect,
            start: None,
            asked: Instant::now(),
        });
    }

    pub fn glide(&mut self, window: &Window) {
        let size = window.geometry().size;
        let opening = self
            .windows
            .transitions
            .iter()
            .any(|t| &t.window == window && matches!(t.effect, Effect::Open | Effect::Restore));
        if let Some(location) = self.space.element_location(window)
            && size.w > 0
            && !opening
        {
            self.animate(
                window.clone(),
                Effect::Glide(Rectangle::new(location, size)),
            );
        }
    }

    pub fn advance(&mut self) {
        let elapsed = self.last_frame.elapsed().as_secs_f32();
        self.last_frame = Instant::now();
        let travel = settings::motion().map_or(1.0, |_| elapsed.min(0.05) / duration());
        self.advance_panels(travel);
        // The panel comes first, then the menu that opens from it.
        if self.shell.menu.open
            && let Some(from) = self.shell.panels.menu_from
            && self.arriving(from)
        {
            self.shell.menu.wait();
        }
        self.advance_overview(travel);
        let step = settings::motion().map_or(1.0, |m| (elapsed * 18.0 / m).min(1.0));
        theme::set_density(self.scale());
        let look = (
            settings::light(),
            settings::night(),
            theme::density().to_bits(),
            settings::beacon(),
        );
        if look != self.look {
            self.look = look;
            self.refresh_look();
        }
        if self.environment_watcher.is_some() {
            appearance::sync(settings::beacon(), settings::light());
        }
        self.lock_timers();
        self.refresh_pointer();
        self.advance_clipboard();
        self.advance_screenshot();
        self.advance_drops();
        self.advance_notifications();
        self.advance_lock();
        self.advance_splash();
        self.advance_prefs();
        self.advance_settings();
        self.advance_confirm();
        self.advance_screencast();
        self.advance_development();
        self.advance_launcher();
        self.clamp_desktops();
        self.advance_windows();
        self.advance_farewells();
        self.advance_priority();
        self.advance_flyout();
        self.advance_preview();
        self.advance_tray();
        self.advance_installed();
        self.advance_desktop();
        self.sync_x11();

        let hover = self
            .shell
            .panels
            .hover
            .map(|spot| (spot.panel, spot.index, spot.window));
        if let Some(key) = hover {
            self.shell.panels.lifts.entry(key).or_insert(0.0);
        }
        self.shell.panels.lifts.retain(|key, lift| {
            let target = if hover == Some(*key) { 1.0 } else { 0.0 };
            *lift += (target - *lift) * step;
            target > 0.0 || *lift > 0.01
        });
        self.shell.menu.advance(step);
        if self.shell.art.slides.advance(step) {
            crate::core::wake::wake();
        }

        for (surface, button, lift) in &mut self.shell.button_lifts {
            let hovered = self
                .shell
                .button_hover
                .as_ref()
                .is_some_and(|(s, b)| s == surface && b == button);
            let target = if hovered { 1.0 } else { 0.0 };
            *lift += (target - *lift) * step;
        }
        let hover = self.shell.button_hover.clone();
        self.shell.button_lifts.retain(|(surface, button, lift)| {
            *lift > 0.01
                || hover
                    .as_ref()
                    .is_some_and(|(s, b)| s == surface && b == button)
        });
        if let Some((surface, button)) = hover
            && !self
                .shell
                .button_lifts
                .iter()
                .any(|(s, b, _)| s == &surface && *b == button)
        {
            self.shell.button_lifts.push((surface, button, 0.02));
        }

        // A client may start one, and its first step can change nothing yet.
        // One whose window never gets a size must not keep them coming for ever.
        if self
            .windows
            .transitions
            .iter()
            .any(|t| t.start.is_some() || t.asked.elapsed().as_secs() < 1)
        {
            crate::core::wake::wake();
        }
        for transition in &mut self.windows.transitions {
            let waiting = matches!(transition.effect, Effect::Glide(from)
                if from.size == transition.window.geometry().size
                    && transition.asked.elapsed().as_secs_f32() < SETTLE);
            if transition.start.is_none() && !waiting && transition.window.geometry().size.w > 0 {
                transition.start = Some(Instant::now());
            }
        }
        self.windows.transitions.retain(|t| {
            t.start
                .is_none_or(|start| start.elapsed().as_secs_f32() < duration())
        });
    }

    pub(crate) fn layer_elements(
        renderer: &mut GlesRenderer,
        scale: f64,
        origin: Point<i32, Logical>,
        (buffer, location, alpha): &Layer,
    ) -> Result<MemoryRenderBufferRenderElement<GlesRenderer>, GlesError> {
        MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            (*location - origin).to_f64().to_physical(scale),
            &buffer.buffer,
            Some(*alpha),
            Some(buffer.source()),
            Some(buffer.size),
            Kind::Unspecified,
        )
    }

    pub fn window_elements(
        &mut self,
        renderer: &mut GlesRenderer,
        scale: f64,
        shift: Point<i32, Logical>,
        window: &Window,
        location: Point<i32, Logical>,
        corners: &GlesTexProgram,
    ) -> Vec<Element> {
        if let Some(picture) = self.framegen_element(renderer, scale, shift, window) {
            return vec![picture];
        }
        let size = window.geometry().size;
        let width = self.screen().map_or(0, |screen| screen.size.w);
        let mut location = location;
        let mut origin = location + Point::from((size.w / 2, size.h / 2));
        let mut zoom: Scale<f64> = Scale::from(1.0);
        let mut alpha = 1.0;
        if let Some(transition) = self
            .windows
            .transitions
            .iter()
            .find(|t| &t.window == window)
        {
            let progress = transition.start.map_or(0.0, |start| {
                ease(start.elapsed().as_secs_f32() / duration())
            });
            let style = settings::ANIMATION.get();
            let slide = |amount: f32| Point::from((0, (amount * 36.0).round() as i32));
            match transition.effect {
                Effect::Open => {
                    match style {
                        0 => zoom = Scale::from(0.9 + 0.1 * progress as f64),
                        1 => origin += slide(1.0 - progress),
                        _ => {}
                    }
                    alpha = progress;
                }
                Effect::Restore => {
                    origin = self.task_target(window).unwrap_or(origin);
                    zoom = Scale::from(0.15 + 0.85 * progress as f64);
                    alpha = progress;
                }
                Effect::Minimize(_) => {
                    origin = self.task_target(window).unwrap_or(origin);
                    zoom = Scale::from(1.0 - 0.85 * progress as f64);
                    alpha = 1.0 - progress;
                }
                Effect::Glide(from) => {
                    let shown = (
                        blend(from.size.w, size.w, progress),
                        blend(from.size.h, size.h, progress),
                    );
                    zoom = Scale::from((
                        shown.0 as f64 / size.w.max(1) as f64,
                        shown.1 as f64 / size.h.max(1) as f64,
                    ));
                    location = Point::from((
                        blend(from.loc.x, location.x, progress),
                        blend(from.loc.y, location.y, progress),
                    ));
                    origin = location;
                }
                Effect::Enter(side) => {
                    let shift = Point::from((side * blend(width, 0, progress), 0));
                    location += shift;
                    origin += shift;
                }
                Effect::Leave(_, side) => {
                    let shift = Point::from((-side * blend(0, width, progress), 0));
                    location += shift;
                    origin += shift;
                }
            }
        }

        let physical = |point: Point<i32, Logical>| -> Point<i32, Physical> {
            (point - shift).to_f64().to_physical(scale).to_i32_round()
        };
        let rescale = |element| RescaleRenderElement::from_element(element, physical(origin), zoom);
        let position = physical(location - window.geometry().loc);
        let surfaces = window.render_elements::<WaylandSurfaceRenderElement<GlesRenderer>>(
            renderer,
            position,
            scale.into(),
            alpha,
        );
        let floating = self.floating(window);
        let bar = self.bar_height(window);
        let frame = Rectangle::new(
            location - Point::from((0, bar)),
            Size::from((size.w, size.h + bar)),
        );
        // Popups come first and are left whole: they may leave the window.
        let popups = match surface_of(window) {
            Some(surface) if floating => {
                let own = render_elements_from_surface_tree::<
                    _,
                    WaylandSurfaceRenderElement<GlesRenderer>,
                >(
                    renderer,
                    &surface,
                    position,
                    scale,
                    alpha,
                    Kind::Unspecified,
                );
                surfaces.len().saturating_sub(own.len())
            }
            _ => surfaces.len(),
        };
        let shown = {
            let anchor = physical(origin);
            let start = physical(frame.loc);
            let end = physical(frame.loc + Point::from((frame.size.w, frame.size.h)));
            let zoomed = |point: Point<i32, Physical>| {
                anchor + (point - anchor).to_f64().upscale(zoom).to_i32_round()
            };
            let (start, end) = (zoomed(start), zoomed(end));
            Rectangle::new(start, (end.x - start.x, end.y - start.y).into())
        };
        let radius = (theme::corner(crate::shell::decor::RADIUS) as f64 * scale * zoom.x) as f32;
        let mut elements: Vec<Element> = surfaces
            .into_iter()
            .enumerate()
            .map(|(index, element)| {
                if index < popups {
                    return Element::Window(rescale(element));
                }
                match Rounded::new(element, rescale, corners, shown, radius) {
                    Ok(rounded) => Element::Rounded(rounded),
                    Err(element) => Element::Window(*element),
                }
            })
            .collect();

        for (buffer, at, opacity) in self.decoration_layers(window, location) {
            match Self::layer_elements(renderer, scale, shift, &(buffer, at, opacity * alpha)) {
                Ok(element) => elements.push(Element::Decoration(
                    RescaleRenderElement::from_element(element, physical(origin), zoom),
                )),
                Err(error) => eprintln!("failed to draw the bar: {error}"),
            }
        }
        // Last, so it lies beneath the window.
        if floating {
            let front = self.focused_window().as_ref() == Some(window);
            let depth = if front { Depth::Front } else { Depth::Back };
            let picture = self.shell.art.shadow(depth, frame.size);
            let frame = Rectangle::new(frame.loc - shift, frame.size);
            match Self::shadow_elements(renderer, scale, &picture, frame, alpha) {
                Ok(pieces) => elements.extend(pieces.into_iter().map(|piece| {
                    let piece = RescaleRenderElement::from_element(piece, physical(origin), zoom);
                    Element::Decoration(piece)
                })),
                Err(error) => eprintln!("failed to draw a shadow: {error}"),
            }
        }
        elements
    }

    pub(crate) fn shadow_elements(
        renderer: &mut GlesRenderer,
        scale: f64,
        picture: &Sprite,
        area: Rectangle<i32, Logical>,
        alpha: f32,
    ) -> Result<Vec<MemoryRenderBufferRenderElement<GlesRenderer>>, GlesError> {
        let dense: Scale<f64> = Scale::from((
            picture.pixels.0 as f64 / picture.size.w as f64,
            picture.pixels.1 as f64 / picture.size.h as f64,
        ));
        if settings::SHADOWS.get() == 0 {
            return Ok(Vec::new());
        }
        shadow::pieces(area)
            .into_iter()
            .map(|(from, to)| {
                MemoryRenderBufferRenderElement::from_buffer(
                    renderer,
                    to.loc.to_f64().to_physical(scale),
                    &picture.buffer,
                    Some(alpha),
                    Some(from.to_f64().upscale(dense)),
                    Some(to.size),
                    Kind::Unspecified,
                )
            })
            .collect()
    }

    /// Windows with our bar that are neither maximized, snapped nor full
    /// screen. Others draw their own shadow or have none.
    pub(crate) fn floating(&self, window: &Window) -> bool {
        self.bar_height(window) > 0
            && surface_of(window).is_some_and(|surface| {
                !self.is_maximized(&surface) && !self.is_fullscreen(&surface)
            })
    }

    /// A window without its popups, `factor` times its size.
    fn thumbnail_elements(
        renderer: &mut GlesRenderer,
        scale: f64,
        window: &Window,
        location: Point<i32, Logical>,
        ((factor, radius), alpha): ((f64, i32), f32),
        corners: &GlesTexProgram,
    ) -> Vec<Element> {
        let Some(surface) = surface_of(window) else {
            return Vec::new();
        };
        let origin: Point<i32, Physical> = location.to_f64().to_physical(scale).to_i32_round();
        let offset: Point<i32, Physical> = window
            .geometry()
            .loc
            .to_f64()
            .to_physical(scale)
            .to_i32_round();
        let shown = window.geometry().size.to_f64().to_physical(factor * scale);
        let frame = Rectangle::new(origin, shown.to_i32_round());
        render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<GlesRenderer>>(
            renderer,
            &surface,
            origin - offset,
            scale,
            alpha,
            Kind::Unspecified,
        )
        .into_iter()
        .map(|element| {
            let rescale = |element| RescaleRenderElement::from_element(element, origin, factor);
            let radius = (theme::corner(radius) as f64 * scale) as f32;
            match Rounded::new(element, rescale, corners, frame, radius) {
                Ok(rounded) => Element::Rounded(rounded),
                Err(element) => Element::Window(*element),
            }
        })
        .collect()
    }

    fn piece_elements(
        renderer: &mut GlesRenderer,
        scale: f64,
        piece: Piece,
        origin: Point<i32, Logical>,
        corners: &GlesTexProgram,
    ) -> Result<Vec<Element>, GlesError> {
        Ok(match piece {
            Piece::Layer(layer) => vec![Element::Memory(Self::layer_elements(
                renderer,
                scale,
                Point::default(),
                &layer,
            )?)],
            Piece::Shadow(picture, area, alpha) => {
                Self::shadow_elements(renderer, scale, &picture, area, alpha)?
                    .into_iter()
                    .map(Element::Memory)
                    .collect()
            }
            Piece::Window(window, location, shape, alpha) => Self::thumbnail_elements(
                renderer,
                scale,
                &window,
                location - origin,
                (shape, alpha),
                corners,
            ),
        })
    }

    fn scene(
        &mut self,
        renderer: &mut GlesRenderer,
        scale: f64,
        wallpaper: Option<&Sprite>,
        underneath: &[Layer],
        origin: Point<i32, Logical>,
        corners: &GlesTexProgram,
    ) -> Result<Vec<Element>, GlesError> {
        let mut windows: Vec<(Window, Point<i32, Logical>)> = self
            .windows
            .transitions
            .iter()
            .filter_map(|t| match t.effect {
                Effect::Minimize(location) | Effect::Leave(location, _) => {
                    Some((t.window.clone(), location))
                }
                _ => None,
            })
            .collect();
        windows.extend(self.space.elements().rev().filter_map(|window| {
            let location = self.space.element_location(window)?;
            Some((window.clone(), location))
        }));

        let mut elements = self.farewell_elements(renderer, scale, origin);
        for (window, location) in windows {
            elements
                .extend(self.window_elements(renderer, scale, origin, &window, location, corners));
        }
        for layer in underneath {
            elements.push(Element::Memory(Self::layer_elements(
                renderer, scale, origin, layer,
            )?));
        }
        if let Some(buffer) = wallpaper {
            let layer = (buffer.clone(), Point::from((0, 0)), 1.0);
            elements.push(Element::Memory(Self::layer_elements(
                renderer,
                scale,
                Point::default(),
                &layer,
            )?));
        }
        Ok(elements)
    }

    fn backdrop(
        &mut self,
        renderer: &mut GlesRenderer,
        programs: &Programs,
        output: Size<i32, Physical>,
        wallpaper: Option<&Sprite>,
        underneath: &[Layer],
        origin: Point<i32, Logical>,
    ) -> Result<Behind, Box<dyn std::error::Error>> {
        let size: Size<i32, Physical> =
            ((output.w / SHRINK).max(1), (output.h / SHRINK).max(1)).into();
        let scale = self.scale() / SHRINK as f64;
        let elements = self.scene(
            renderer,
            scale,
            wallpaper,
            underneath,
            origin,
            &programs.corners,
        )?;
        let spread = spread();
        let buffer_size = (size.w, size.h).into();
        let mut backdrop = match self.shell.backdrops.remove(&(origin.x, origin.y)) {
            Some(backdrop) if backdrop.size == size && backdrop.scale == scale => backdrop,
            _ => Backdrop {
                size,
                scale,
                texture: renderer.create_buffer(Fourcc::Abgr8888, buffer_size)?,
                across: renderer.create_buffer(Fourcc::Abgr8888, buffer_size)?,
                blurred: renderer.create_buffer(Fourcc::Abgr8888, buffer_size)?,
                spread,
                tracker: OutputDamageTracker::new(size, scale, Transform::Normal),
                drawn: false,
                damage: DamageBag::default(),
                id: Id::new(),
            },
        };
        let changed = {
            let age = usize::from(backdrop.drawn);
            let mut target = renderer.bind(&mut backdrop.texture)?;
            let result = backdrop.tracker.render_output(
                renderer,
                &mut target,
                age,
                &elements,
                BACKGROUND,
            )?;
            result.damage.cloned().unwrap_or_default()
        };
        // A new picture or another strength of blur changes all of it.
        let all = !backdrop.drawn || backdrop.spread != spread;
        let changed = if all {
            vec![Rectangle::from_size(size)]
        } else {
            changed
        };
        backdrop.drawn = true;
        backdrop.spread = spread;
        // Nothing to blur: the passes would only copy the picture.
        if software() || spread == 0.0 {
            backdrop.damage.add(grown(&changed, (1, 1), size));
            let current = backdrop.behind(&backdrop.texture);
            self.shell.backdrops.insert((origin.x, origin.y), backdrop);
            return Ok(current);
        }
        if !changed.is_empty() {
            // How far `blur.frag` samples.
            let reach = (spread * 3.0).ceil() as i32 + 1;
            let (across, down) = (spread / size.w as f32, spread / size.h as f32);
            blur_pass(
                renderer,
                &programs.blur,
                &backdrop.texture,
                &mut backdrop.across,
                size,
                (across, 0.0),
                &grown(&changed, (reach, 0), size),
            )?;
            blur_pass(
                renderer,
                &programs.blur,
                &backdrop.across,
                &mut backdrop.blurred,
                size,
                (0.0, down),
                &grown(&changed, (reach, reach), size),
            )?;
            backdrop
                .damage
                .add(grown(&changed, (reach + 1, reach + 1), size));
        }
        let current = backdrop.behind(&backdrop.blurred);
        self.shell.backdrops.insert((origin.x, origin.y), backdrop);
        Ok(current)
    }

    pub fn elements(
        &mut self,
        renderer: &mut GlesRenderer,
        programs: &Programs,
        output: Size<i32, Physical>,
        origin: Point<i32, Logical>,
        primary: bool,
    ) -> Result<Vec<Element>, Box<dyn std::error::Error>> {
        self.take_farewells(renderer, programs);
        let mut elements = self.contents(renderer, programs, output, origin, primary)?;
        let zoom = self.scale();
        let logical = (
            (output.w as f64 / zoom).ceil() as i32,
            (output.h as f64 / zoom).ceil() as i32,
        );
        // Above everything, on each screen.
        if let Some(layer) = self.splash_layer(logical.into()) {
            let splash = Self::layer_elements(renderer, zoom, Point::default(), &layer)?;
            elements.insert(0, Element::Memory(splash));
        }
        Ok(elements)
    }

    fn contents(
        &mut self,
        renderer: &mut GlesRenderer,
        programs: &Programs,
        output: Size<i32, Physical>,
        origin: Point<i32, Logical>,
        primary: bool,
    ) -> Result<Vec<Element>, Box<dyn std::error::Error>> {
        let zoom = self.scale();
        let logical: Size<i32, Physical> = (
            (output.w as f64 / zoom).ceil() as i32,
            (output.h as f64 / zoom).ceil() as i32,
        )
            .into();
        let wallpaper = self
            .shell
            .wallpapers
            .get((output.w, output.h))
            .map(|painted| painted.sized((logical.w, logical.h)));
        if self.shell.lock.is_some() {
            let mut elements = Vec::new();
            let layers: Vec<Layer> = if primary {
                self.overlay_layers(logical)
                    .into_iter()
                    .chain(self.paste_layer())
                    .chain(self.lock_layers(logical))
                    .collect()
            } else {
                self.overlay_layers(logical)
            };
            for layer in &layers {
                elements.push(Element::Memory(Self::layer_elements(
                    renderer,
                    zoom,
                    Point::default(),
                    layer,
                )?));
            }
            if let Some(buffer) = &wallpaper {
                let layer = (buffer.clone(), Point::from((0, 0)), 1.0);
                elements.push(Element::Memory(Self::layer_elements(
                    renderer,
                    zoom,
                    Point::default(),
                    &layer,
                )?));
            }
            return Ok(elements);
        }
        if let Some(elements) = self.screenshot_elements(renderer, origin) {
            return Ok(elements);
        }
        if self.shell.overview.visible() && self.overview_screen().loc == origin {
            let mut elements = Vec::new();
            for layer in &self.overlay_layers(logical) {
                elements.push(Element::Memory(Self::layer_elements(
                    renderer,
                    zoom,
                    Point::default(),
                    layer,
                )?));
            }
            for piece in self.overview_pieces() {
                elements.extend(Self::piece_elements(
                    renderer,
                    zoom,
                    piece,
                    Point::default(),
                    &programs.corners,
                )?);
            }
            if let Some(buffer) = &wallpaper {
                let layer = (buffer.clone(), Point::from((0, 0)), 1.0);
                elements.push(Element::Memory(Self::layer_elements(
                    renderer,
                    zoom,
                    Point::default(),
                    &layer,
                )?));
            }
            return Ok(elements);
        }
        // The default look has no glass: flat surfaces ended by a line.
        let beacon = settings::beacon();
        let plain = beacon || settings::CONTRAST.get() == 1;
        let (top, bottom, mut sheen): ([f32; 3], [f32; 3], [f32; 4]) = if beacon {
            let flat = if settings::light() { 0.95 } else { 0.0 };
            ([flat; 3], [flat; 3], [0.0; 4])
        } else if settings::light() {
            (
                [0.973, 0.973, 0.976],
                [0.953, 0.953, 0.957],
                [1.0, 1.0, 1.0, 0.85],
            )
        } else {
            (
                [0.118, 0.122, 0.133],
                [0.09, 0.094, 0.106],
                [0.86, 0.87, 0.89, 0.16],
            )
        };
        let solid = if plain {
            sheen[3] = 0.0;
            1.0
        } else {
            thicker(settings::GLASS.get() as f32 / 100.0)
        };
        let edge = theme::edge().map(|value| value as f32 / 255.0);
        let zoom = self.scale();
        let surface = |mode: usize, area: Option<Rectangle<i32, Logical>>| {
            let near = |area: Rectangle<i32, Logical>| {
                let reach = Point::from((GAP + 2, GAP + 2));
                Rectangle::new(
                    area.loc - reach,
                    area.size + (reach.x * 2, reach.y * 2).into(),
                )
            };
            match mode {
                0 if area.is_some_and(|area| self.touched(near(area))) => 1.0,
                2 => 1.0,
                _ => solid,
            }
        };
        let panels: Vec<_> = self
            .sliding_panels()
            .into_iter()
            .filter(|(spec, ..)| {
                self.output_area(&spec.monitor)
                    .is_none_or(|screen| screen.loc == origin)
            })
            .map(|(spec, rest, area)| {
                let solid = surface(spec.surface, Some(rest));
                (spec, area, solid)
            })
            .collect();
        // Under the windows; built once for the screen and the backdrop.
        let underneath: Vec<Layer> = self
            .band_layer()
            .into_iter()
            .chain(self.widget_layers())
            .chain(self.desktop_layers())
            .collect();
        // The backdrop is costly, so it is made only once something asks for glass.
        let mut panes = Vec::new();
        let mut push = |renderer: &mut GlesRenderer,
                        art: &mut Art,
                        elements: &mut Vec<Element>,
                        sheet: Sheet,
                        solid: f32|
         -> Result<(), GlesError> {
            for layer in &sheet.layers {
                elements.push(Element::Memory(Self::layer_elements(
                    renderer, zoom, origin, layer,
                )?));
            }
            let (area, radius) = sheet.glass;
            panes.push((elements.len(), area, radius, sheet.alpha, solid));
            if radius > 0.0 {
                let picture = art.shadow(Depth::Sheet, area.size);
                let area = Rectangle::new(area.loc - origin, area.size);
                elements.extend(
                    Self::shadow_elements(renderer, zoom, &picture, area, sheet.alpha)?
                        .into_iter()
                        .map(Element::Memory),
                );
            }
            Ok(())
        };
        // What asks for an answer or has pictures behind it is a little thicker.
        let firm = solid.max(0.9);

        let mut elements = Vec::new();
        if let Some(layer) = self.confirm_layer() {
            for piece in self.share_pictures() {
                if let Piece::Layer(layer) = &piece {
                    elements.push(Element::Memory(Self::layer_elements(
                        renderer, zoom, origin, layer,
                    )?));
                } else {
                    let piece =
                        Self::piece_elements(renderer, zoom, piece, origin, &programs.corners)?;
                    elements.extend(piece);
                }
            }
            let sheet = Sheet::whole(layer, 16.0);
            push(renderer, &mut self.shell.art, &mut elements, sheet, firm)?;
        }
        if let Some((layer, windows)) = self.switcher_layer() {
            for piece in windows {
                elements.extend(Self::piece_elements(
                    renderer,
                    zoom,
                    piece,
                    origin,
                    &programs.corners,
                )?);
            }
            let sheet = Sheet::whole(layer, 18.0);
            push(renderer, &mut self.shell.art, &mut elements, sheet, solid)?;
        }
        if let Some(icon) = self.shell.drops.icon.clone()
            && let Some(pointer) = self.seat.get_pointer()
        {
            elements.extend(
                render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<GlesRenderer>>(
                    renderer,
                    &icon,
                    (pointer.current_location() - origin.to_f64())
                        .to_physical(zoom)
                        .to_i32_round(),
                    zoom,
                    1.0,
                    Kind::Unspecified,
                )
                .into_iter()
                .map(Element::Surface),
            );
        }
        if let Some(layer) = self.drag_icon_layer() {
            elements.push(Element::Memory(Self::layer_elements(
                renderer, zoom, origin, &layer,
            )?));
        }
        // What the pointer brought up is no part of a window's picture.
        let bare = self.shell.panels.still == Some(panels::Still::Bare);
        for piece in self.preview_pieces().into_iter().filter(|_| !bare) {
            elements.extend(Self::piece_elements(
                renderer,
                zoom,
                piece,
                origin,
                &programs.corners,
            )?);
        }
        if let Some(area) = self.preview_area().filter(|_| !bare) {
            let sheet = Sheet {
                layers: Vec::new(),
                glass: (area, 14.0),
                alpha: 1.0,
            };
            push(renderer, &mut self.shell.art, &mut elements, sheet, firm)?;
        }
        if let Some(layer) = self.tooltip_layer().filter(|_| !bare) {
            let sheet = Sheet::whole(layer, 8.0);
            push(renderer, &mut self.shell.art, &mut elements, sheet, firm)?;
        }
        for layer in &self.overlay_layers(logical) {
            elements.push(Element::Memory(Self::layer_elements(
                renderer,
                zoom,
                Point::default(),
                layer,
            )?));
        }
        if let Some(layer) = self.framegen_rates(origin) {
            elements.push(Element::Memory(Self::layer_elements(
                renderer,
                zoom,
                Point::default(),
                &layer,
            )?));
        }
        let sheet = |layers: Vec<Layer>, area: Rectangle<i32, Logical>, radius: f32| {
            let alpha = layers.first().map_or(1.0, |layer| layer.2);
            Sheet {
                layers,
                glass: (area, radius),
                alpha,
            }
        };
        let context = self
            .context_area()
            .map(|area| sheet(self.context_layers(), area, 12.0));
        self.shell.sheets.follow(0, context);
        let menu = self.menu_frame().map(|(area, alpha)| {
            let mut menu = sheet(self.shell.menu.layers(area.loc, alpha), area, 16.0);
            menu.alpha = alpha;
            menu
        });
        self.shell.sheets.follow(1, menu);
        let flyout = self
            .flyout_layer()
            .zip(self.flyout_area())
            .map(|(layer, area)| {
                let glass_area = Rectangle::new(layer.1, area.size);
                sheet(vec![layer], glass_area, 16.0)
            });
        self.shell.sheets.follow(2, flyout);
        let mut cards = self.popup_layers().into_iter().zip(self.popup_areas());
        for slot in 0..POPUPS {
            let card = cards
                .next()
                .map(|(layer, area)| sheet(vec![layer], area, 14.0));
            self.shell.sheets.follow(3 + slot, card);
        }

        let [context, menu, flyout, popups @ ..]: [Option<Sheet>; SHEETS] =
            std::array::from_fn(|slot| {
                self.shell.sheets.shown[slot]
                    .clone()
                    .or_else(|| self.shell.sheets.leaving(slot))
            });
        for sheet in [flyout, context].into_iter().flatten() {
            push(renderer, &mut self.shell.art, &mut elements, sheet, solid)?;
        }
        for (buffer, location, area, radius) in self.edit_layers() {
            let layer = (buffer, location, 1.0);
            if radius > 0.0 {
                let sheet = Sheet {
                    layers: vec![layer],
                    glass: (area, radius),
                    alpha: 1.0,
                };
                push(renderer, &mut self.shell.art, &mut elements, sheet, solid)?;
            } else {
                elements.push(Element::Memory(Self::layer_elements(
                    renderer, zoom, origin, &layer,
                )?));
            }
        }
        for sheet in [menu].into_iter().chain(popups).flatten() {
            push(renderer, &mut self.shell.art, &mut elements, sheet, solid)?;
        }
        for (spec, area, surface) in &panels {
            let sheet = Sheet {
                layers: self.panel_layers(spec, *area),
                glass: (
                    panels::backing(spec, *area),
                    Self::panel_radius(spec) as f32,
                ),
                alpha: 1.0,
            };
            push(
                renderer,
                &mut self.shell.art,
                &mut elements,
                sheet,
                *surface,
            )?;
        }
        for layer in &self.glow_layers(origin) {
            elements.push(Element::Memory(Self::layer_elements(
                renderer, zoom, origin, layer,
            )?));
        }
        if !panes.is_empty() {
            let behind = self.backdrop(
                renderer,
                programs,
                output,
                wallpaper.as_ref(),
                &underneath,
                origin,
            )?;
            let mut ids = std::mem::take(&mut self.shell.glass_ids);
            if ids.len() > 128 {
                ids.clear();
            }
            let mut glass = |renderer: &GlesRenderer,
                             area: Rectangle<i32, Logical>,
                             radius: f32,
                             alpha: f32,
                             solid: f32| {
                let shrink = SHRINK as f64 / zoom;
                let width = (output.w / SHRINK).max(1) as f32;
                let height = (output.h / SHRINK).max(1) as f32;
                let area = Rectangle::new(area.loc - origin, area.size);
                let pixels = area.to_f64().to_physical(zoom).to_i32_round::<i32>();
                let source: Rectangle<f64, Logical> = Rectangle::new(
                    (area.loc.x as f64 / shrink, area.loc.y as f64 / shrink).into(),
                    (area.size.w as f64 / shrink, area.size.h as f64 / shrink).into(),
                );
                let id = ids
                    .entry(format!(
                        "{area:?} {origin:?} {output:?} {zoom} {radius} {alpha} {edge:?} {solid} {:?}",
                        behind.id
                    ))
                    .or_insert_with(Id::new)
                    .clone();
                let inner = TextureRenderElement::from_static_texture(
                    Id::new(),
                    renderer.context_id(),
                    area.loc.to_f64().to_physical(zoom),
                    behind.texture.clone(),
                    1,
                    Transform::Normal,
                    Some(alpha),
                    Some(source),
                    Some(area.size),
                    None,
                    Kind::Unspecified,
                );
                Element::Glass(Glass::new(
                    TextureShaderElement::new(
                        inner,
                        programs.glass.clone(),
                        vec![
                            Uniform::new(
                                "u_src",
                                [
                                    source.loc.x as f32 / width,
                                    source.loc.y as f32 / height,
                                    source.size.w as f32 / width,
                                    source.size.h as f32 / height,
                                ],
                            ),
                            Uniform::new("u_size", [pixels.size.w as f32, pixels.size.h as f32]),
                            Uniform::new("u_half", [0.5 / width, 0.5 / height]),
                            Uniform::new(
                                "u_radius",
                                if beacon { 0.0 } else { radius * zoom as f32 },
                            ),
                            Uniform::new("u_line", (zoom as f32).round().max(1.0)),
                            Uniform::new("u_top", top),
                            Uniform::new("u_bottom", bottom),
                            Uniform::new("u_solid", solid),
                            Uniform::new("u_edge", edge),
                            Uniform::new("u_sheen", sheen),
                        ],
                    ),
                    id,
                    behind.damage.clone(),
                    Rectangle::new(
                        (source.loc.x, source.loc.y).into(),
                        (source.size.w, source.size.h).into(),
                    ),
                ))
            };
            // From the back, so that the places recorded before stay right.
            for (at, area, radius, alpha, solid) in panes.into_iter().rev() {
                elements.insert(at, glass(renderer, area, radius, alpha, solid));
            }
            self.shell.glass_ids = ids;
        }
        elements.extend(self.scene(
            renderer,
            zoom,
            wallpaper.as_ref(),
            &underneath,
            origin,
            &programs.corners,
        )?);
        Ok(elements)
    }
}

pub fn capture(
    renderer: &mut GlesRenderer,
    elements: &[Element],
    size: Size<i32, Physical>,
    scale: f64,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut texture: GlesTexture =
        renderer.create_buffer(Fourcc::Abgr8888, (size.w, size.h).into())?;
    let mut target = renderer.bind(&mut texture)?;
    OutputDamageTracker::new(size, scale, Transform::Normal).render_output(
        renderer,
        &mut target,
        0,
        elements,
        BACKGROUND,
    )?;
    let area = Rectangle::from_size((size.w, size.h).into());
    let mapping = renderer.copy_framebuffer(&target, area, Fourcc::Abgr8888)?;
    let pixels = renderer.map_texture(&mapping)?.to_vec();
    Ok(pixels)
}

/// Pixels, width and height.
pub type Picture = (Vec<u8>, usize, usize);

/// A part of a scene, shrunk by the card to `widest` pixels if it is wider.
pub fn capture_part(
    renderer: &mut GlesRenderer,
    elements: &[Element],
    size: Size<i32, Physical>,
    scale: f64,
    part: Rectangle<i32, Physical>,
    widest: i32,
) -> Result<Picture, Box<dyn std::error::Error>> {
    let mut whole: GlesTexture =
        renderer.create_buffer(Fourcc::Abgr8888, (size.w, size.h).into())?;
    let mut target = renderer.bind(&mut whole)?;
    OutputDamageTracker::new(size, scale, Transform::Normal).render_output(
        renderer,
        &mut target,
        0,
        elements,
        BACKGROUND,
    )?;
    let read = |renderer: &mut GlesRenderer, from: &GlesTarget<'_>, area: Rectangle<i32, _>| {
        let mapping = renderer.copy_framebuffer(from, area, Fourcc::Abgr8888)?;
        let pixels = renderer.map_texture(&mapping)?.to_vec();
        Ok::<Picture, GlesError>((pixels, area.size.w as usize, area.size.h as usize))
    };
    if part.size.w > widest {
        let height = (i64::from(part.size.h) * i64::from(widest) / i64::from(part.size.w)).max(1);
        let small: Size<i32, Physical> = (widest, height as i32).into();
        let mut texture: GlesTexture =
            renderer.create_buffer(Fourcc::Abgr8888, (small.w, small.h).into())?;
        let mut shrunk = renderer.bind(&mut texture)?;
        let to = Rectangle::from_size(small);
        // An old card cannot, and gives the whole.
        if renderer
            .blit(&target, &mut shrunk, part, to, TextureFilter::Linear)
            .is_ok()
        {
            let area = Rectangle::from_size((small.w, small.h).into());
            return Ok(read(renderer, &shrunk, area)?);
        }
    }
    let area = Rectangle::new(
        (part.loc.x, part.loc.y).into(),
        (part.size.w, part.size.h).into(),
    );
    Ok(read(renderer, &target, area)?)
}

pub fn programs(renderer: &mut GlesRenderer) -> Result<Programs, GlesError> {
    let glass = renderer.compile_custom_texture_shader(
        include_str!("glass.frag"),
        &[
            UniformName::new("u_src", UniformType::_4f),
            UniformName::new("u_size", UniformType::_2f),
            UniformName::new("u_radius", UniformType::_1f),
            UniformName::new("u_line", UniformType::_1f),
            UniformName::new("u_top", UniformType::_3f),
            UniformName::new("u_bottom", UniformType::_3f),
            UniformName::new("u_solid", UniformType::_1f),
            UniformName::new("u_edge", UniformType::_4f),
            UniformName::new("u_sheen", UniformType::_4f),
            UniformName::new("u_half", UniformType::_2f),
        ],
    )?;
    let blur = renderer.compile_custom_texture_shader(
        include_str!("blur.frag"),
        &[
            UniformName::new("u_step", UniformType::_2f),
            UniformName::new("u_half", UniformType::_2f),
        ],
    )?;
    let corners = renderer.compile_custom_texture_shader(
        include_str!("corners.frag"),
        &[
            UniformName::new("u_src", UniformType::_4f),
            UniformName::new("u_dst", UniformType::_4f),
            UniformName::new("u_frame", UniformType::_2f),
            UniformName::new("u_radius", UniformType::_1f),
            UniformName::new("u_flipped", UniformType::_1f),
            UniformName::new("u_step", UniformType::_2f),
        ],
    )?;
    let software = EGLDevice::device_for_display(renderer.egl_context().display())
        .is_ok_and(|device| device.is_software());
    SOFTWARE.store(software, Ordering::Relaxed);
    Ok(Programs {
        glass,
        blur,
        corners,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slide_advances_without_passing_its_target() {
        assert_eq!(approach(0.0, 1.0, 0.4), 0.4);
        assert_eq!(approach(0.8, 1.0, 0.4), 1.0);
        assert_eq!(approach(0.2, 0.0, 0.4), 0.0);
        assert_eq!(blend(100, 200, 0.5), 150);
    }
}
