//! The fade of a closing window. Its last picture is kept, because the window
//! itself can go at once, much later or, if its program refuses, never.

use std::time::{Duration, Instant};

use smithay::{
    backend::renderer::{ContextId, utils::RendererSurfaceStateUserData},
    wayland::compositor::SurfaceData,
};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, Offscreen, Renderer,
            damage::OutputDamageTracker,
            element::{Id, Kind, texture::TextureRenderElement, utils::RescaleRenderElement},
            gles::{GlesRenderer, GlesTexture},
        },
    },
    desktop::Window,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Physical, Point, Rectangle, Size, Transform},
    wayland::compositor::{TraversalAction, with_surface_tree_downward},
};

use crate::{
    core::{
        render::{Element, Programs, duration, ease},
        wake,
        xwayland::{is_overlay, surface_of, unmanaged},
    },
    services::settings,
    shell::{shadow::Depth, theme::Sprite},
    state::Lume,
};

/// Room for the shadow around the window.
const AROUND: i32 = 48;
/// A window still open after this was not closed by the request, and its
/// picture is out of date.
const PATIENCE: Duration = Duration::from_secs(5);

pub struct Farewell {
    window: Window,
    location: Point<i32, Logical>,
    size: Size<i32, Logical>,
    asked: Instant,
    picture: Option<(Id, GlesTexture)>,
    /// When the window left the screen.
    left: Option<Instant>,
    /// What was on screen when it closed by itself, to draw its picture from.
    parts: Option<Parts>,
}

/// The pieces of a window that is going away at this very moment. They are kept
/// apart until the next frame, which has the renderer to put them together.
struct Parts {
    surfaces: Vec<Part>,
    bar: Vec<(Sprite, Point<i32, Logical>, f32)>,
    floating: bool,
}

struct Part {
    texture: GlesTexture,
    /// From the corner of the window.
    at: Point<i32, Logical>,
    source: Rectangle<f64, Logical>,
    size: Size<i32, Logical>,
    scale: i32,
    transform: Transform,
}

/// The textures of a window and its subsurfaces, the front one first.
fn parts_of(
    surface: &WlSurface,
    origin: Point<i32, Logical>,
    context: &ContextId<GlesTexture>,
) -> Vec<Part> {
    let view = |states: &SurfaceData| {
        let data = states.data_map.get::<RendererSurfaceStateUserData>()?;
        let data = data
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Some((data.view()?, data)).map(|(view, data)| {
            let texture = data.texture::<GlesTexture>(context.clone()).cloned();
            (view, texture, data.buffer_scale(), data.buffer_transform())
        })
    };
    let mut parts = Vec::new();
    with_surface_tree_downward(
        surface,
        origin,
        |_, states, &location| match view(states) {
            Some((view, ..)) => TraversalAction::DoChildren(location + view.offset),
            None => TraversalAction::SkipChildren,
        },
        |_, states, &location| {
            if let Some((view, Some(texture), scale, transform)) = view(states) {
                parts.push(Part {
                    texture,
                    at: location + view.offset,
                    source: view.src,
                    size: view.dst,
                    scale,
                    transform,
                });
            }
        },
        |_, _, _| true,
    );
    parts
}

impl Farewell {
    fn finished(&self) -> bool {
        match self.left {
            // Its pieces still wait for a frame to become the picture.
            Some(left) => match self.picture {
                Some(_) => left.elapsed().as_secs_f32() >= duration(),
                None => self.parts.is_none(),
            },
            None => self.asked.elapsed() >= PATIENCE,
        }
    }
}

fn ask_to_close(window: &Window) {
    if let Some(toplevel) = window.toplevel() {
        toplevel.send_close();
    } else if let Some(surface) = window.x11_surface()
        && let Err(error) = surface.close()
    {
        eprintln!("xwayland: {error}");
    }
}

impl Lume {
    pub fn begin_close(&mut self, window: Window) {
        self.windows.farewells.retain(|f| f.window != window);
        let location = self.space.element_location(&window);
        let size = window.geometry().size;
        if let Some(location) = location
            && size.w > 0
            && size.h > 0
            && settings::motion().is_some()
            && !self.shell.overview.open
        {
            self.windows.farewells.push(Farewell {
                window,
                location,
                size,
                asked: Instant::now(),
                picture: None,
                left: None,
                parts: None,
            });
            wake::wake();
        } else {
            ask_to_close(&window);
        }
    }

    /// A window is closing without Lume having asked: what it shows is taken
    /// now, while it still has it.
    pub fn bid_farewell(&mut self, window: &Window) {
        let known = self.windows.farewells.iter().any(|f| &f.window == window);
        if known
            || settings::motion().is_none()
            || self.shell.overview.open
            || self.shell.lock.is_some()
            || unmanaged(window)
            || is_overlay(window)
        {
            return;
        }
        let (Some(location), Some(surface), Some(context)) = (
            self.space.element_location(window),
            surface_of(window),
            self.windows.context.clone(),
        ) else {
            return;
        };
        let size = window.geometry().size;
        let surfaces = parts_of(&surface, location - window.geometry().loc, &context);
        if size.w <= 0 || size.h <= 0 || surfaces.is_empty() {
            return;
        }
        let parts = Parts {
            surfaces,
            bar: self.decoration_layers(window, location),
            floating: self.floating(window),
        };
        self.windows.farewells.push(Farewell {
            window: window.clone(),
            location,
            size,
            asked: Instant::now(),
            picture: None,
            left: Some(Instant::now()),
            parts: Some(parts),
        });
        wake::wake();
    }

    /// The window is gone: its picture starts to fade.
    pub fn window_left(&mut self, window: &Window) {
        for farewell in &mut self.windows.farewells {
            if &farewell.window == window && farewell.left.is_none() {
                farewell.left = Some(Instant::now());
                wake::wake();
            }
        }
    }

    pub fn advance_farewells(&mut self) {
        for farewell in &mut self.windows.farewells {
            if farewell.left.is_some() {
                wake::wake();
            } else if farewell.window.geometry().size.w == 0 {
                // Some programs take the picture away before the window.
                farewell.left = Some(Instant::now());
                wake::wake();
            } else if let Some(location) = self.space.element_location(&farewell.window) {
                farewell.location = location;
            }
        }
        self.windows.farewells.retain(|f| !f.finished());
    }

    /// Takes the pictures still missing, then asks those windows to close.
    pub fn take_farewells(&mut self, renderer: &mut GlesRenderer, programs: &Programs) {
        self.windows.context = Some(renderer.context_id());
        let mut farewells = std::mem::take(&mut self.windows.farewells);
        for farewell in &mut farewells {
            if farewell.picture.is_some() {
                continue;
            }
            let parts = farewell.parts.take();
            // Gone without a trace: there is nothing to draw it from.
            if parts.is_none() && farewell.left.is_some() {
                continue;
            }
            let closing = parts.is_none();
            match self.picture_of(renderer, programs, farewell, parts) {
                Ok(texture) => farewell.picture = Some((Id::new(), texture)),
                Err(error) => eprintln!("no picture of the closing window: {error}"),
            }
            if closing {
                ask_to_close(&farewell.window);
            }
        }
        // Without a picture there is nothing to fade.
        farewells.retain(|f| f.picture.is_some());
        self.windows.farewells = farewells;
    }

    /// The window with its bar and shadow, and where all of it is.
    fn whole(&self, farewell: &Farewell) -> Rectangle<i32, Logical> {
        let bar = crate::shell::decor::BAR;
        Rectangle::new(
            farewell.location - Point::from((AROUND, AROUND + bar)),
            farewell.size + Size::from((AROUND * 2, AROUND * 2 + bar)),
        )
    }

    fn picture_of(
        &mut self,
        renderer: &mut GlesRenderer,
        programs: &Programs,
        farewell: &Farewell,
        parts: Option<Parts>,
    ) -> Result<GlesTexture, Box<dyn std::error::Error>> {
        let scale = self.scale();
        let area = self.whole(farewell);
        let elements = match parts {
            Some(parts) => self.part_elements(renderer, scale, area.loc, farewell, parts)?,
            None => self.window_elements(
                renderer,
                scale,
                area.loc,
                &farewell.window,
                farewell.location,
                &programs.corners,
            ),
        };
        let size: Size<i32, Physical> = area.size.to_f64().to_physical(scale).to_i32_round();
        let mut texture: GlesTexture =
            renderer.create_buffer(Fourcc::Abgr8888, (size.w, size.h).into())?;
        let mut target = renderer.bind(&mut texture)?;
        OutputDamageTracker::new(size, scale, Transform::Normal).render_output(
            renderer,
            &mut target,
            0,
            &elements,
            [0.0; 4],
        )?;
        drop(target);
        Ok(texture)
    }

    /// `window_elements` for a window that only left its pieces.
    fn part_elements(
        &mut self,
        renderer: &mut GlesRenderer,
        scale: f64,
        shift: Point<i32, Logical>,
        farewell: &Farewell,
        parts: Parts,
    ) -> Result<Vec<Element>, Box<dyn std::error::Error>> {
        let mut elements = Vec::new();
        let unscaled = |element| {
            Element::Picture(RescaleRenderElement::from_element(
                element,
                Point::default(),
                1.0,
            ))
        };
        for part in parts.surfaces {
            elements.push(unscaled(TextureRenderElement::from_static_texture(
                Id::new(),
                renderer.context_id(),
                (part.at - shift).to_f64().to_physical(scale),
                part.texture,
                part.scale,
                part.transform,
                None,
                Some(part.source),
                Some(part.size),
                None,
                Kind::Unspecified,
            )));
        }
        for layer in &parts.bar {
            elements.push(Element::Memory(Self::layer_elements(
                renderer, scale, shift, layer,
            )?));
        }
        if parts.floating {
            let bar = crate::shell::decor::BAR;
            let frame = Rectangle::new(
                farewell.location - shift - Point::from((0, bar)),
                farewell.size + Size::from((0, bar)),
            );
            let picture = self.shell.art.shadow(Depth::Front, frame.size);
            let shadow = Self::shadow_elements(renderer, scale, &picture, frame, 1.0)?;
            elements.extend(shadow.into_iter().map(Element::Memory));
        }
        Ok(elements)
    }

    pub fn farewell_elements(
        &self,
        renderer: &GlesRenderer,
        scale: f64,
        shift: Point<i32, Logical>,
    ) -> Vec<Element> {
        self.windows
            .farewells
            .iter()
            .filter_map(|farewell| {
                let progress = ease(farewell.left?.elapsed().as_secs_f32() / duration());
                let (id, texture) = farewell.picture.as_ref()?;
                let area = self.whole(farewell);
                let (zoom, slide) = match settings::ANIMATION.get() {
                    0 => (1.0 - 0.1 * f64::from(progress), 0.0),
                    1 => (1.0, f64::from(progress) * 36.0),
                    _ => (1.0, 0.0),
                };
                let corner = (area.loc - shift).to_f64() + Point::from((0.0, slide));
                let middle = corner + area.size.to_f64().downscale(2.0).to_point();
                let element = TextureRenderElement::from_static_texture(
                    id.clone(),
                    renderer.context_id(),
                    corner.to_physical(scale),
                    texture.clone(),
                    1,
                    Transform::Normal,
                    Some(1.0 - progress),
                    None,
                    Some(area.size),
                    None,
                    Kind::Unspecified,
                );
                Some(Element::Picture(RescaleRenderElement::from_element(
                    element,
                    middle.to_physical(scale).to_i32_round(),
                    zoom,
                )))
            })
            .collect()
    }
}
