//! The fade of a closing window. Its last picture is kept, because the window
//! itself can go at once, much later or, if its program refuses, never.

use std::time::{Duration, Instant};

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
    utils::{Logical, Physical, Point, Rectangle, Size, Transform},
};

use crate::{
    core::{
        render::{Element, Programs, duration, ease},
        wake,
    },
    services::settings,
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
}

impl Farewell {
    fn finished(&self) -> bool {
        match self.left {
            Some(left) => self.picture.is_none() || left.elapsed().as_secs_f32() >= duration(),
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
            });
            wake::wake();
        } else {
            ask_to_close(&window);
        }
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
        let mut farewells = std::mem::take(&mut self.windows.farewells);
        for farewell in &mut farewells {
            if farewell.picture.is_some() || farewell.left.is_some() {
                continue;
            }
            match self.picture_of(renderer, programs, farewell) {
                Ok(texture) => farewell.picture = Some((Id::new(), texture)),
                Err(error) => eprintln!("no picture of the closing window: {error}"),
            }
            ask_to_close(&farewell.window);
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
    ) -> Result<GlesTexture, Box<dyn std::error::Error>> {
        let scale = self.scale();
        let area = self.whole(farewell);
        let elements = self.window_elements(
            renderer,
            scale,
            area.loc,
            &farewell.window,
            farewell.location,
            &programs.corners,
        );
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
