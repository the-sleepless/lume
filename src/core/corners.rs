//! Rounds the corners of a window's own surface while it is drawn, and smooths
//! it when it is shown small, without another pass. Popups are drawn apart, so they are never cut.

use smithay::{
    backend::renderer::{
        Texture,
        element::{
            Element, Id, Kind, RenderElement, surface::WaylandSurfaceRenderElement,
            surface::WaylandSurfaceTexture, utils::RescaleRenderElement,
        },
        gles::{GlesError, GlesFrame, GlesRenderer, GlesTexProgram, Uniform},
        utils::{CommitCounter, DamageSet, OpaqueRegions},
    },
    utils::{Buffer, Physical, Point, Rectangle, Scale, Transform},
};

type Inner = RescaleRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>;

pub struct Rounded {
    inner: Inner,
    program: GlesTexProgram,
    /// The window with its bar, as shown on screen.
    frame: Rectangle<i32, Physical>,
    radius: f32,
    texture: (f64, f64),
    flipped: bool,
}

impl Rounded {
    /// Gives the element back when it has nothing to round: a flat color, or a
    /// turned buffer, whose coordinates the shader does not follow.
    pub fn new(
        element: WaylandSurfaceRenderElement<GlesRenderer>,
        rescale: impl FnOnce(WaylandSurfaceRenderElement<GlesRenderer>) -> Inner,
        program: &GlesTexProgram,
        frame: Rectangle<i32, Physical>,
        radius: f32,
    ) -> Result<Self, Box<Inner>> {
        let texture = match element.texture() {
            WaylandSurfaceTexture::Texture(texture) if element.transform() == Transform::Normal => {
                Some((
                    (texture.width() as f64, texture.height() as f64),
                    texture.is_y_inverted(),
                ))
            }
            _ => None,
        };
        let inner = rescale(element);
        match texture {
            Some((texture, flipped)) => Ok(Self {
                inner,
                program: program.clone(),
                frame,
                radius,
                texture,
                flipped,
            }),
            None => Err(Box::new(inner)),
        }
    }
}

impl Element for Rounded {
    fn id(&self) -> &Id {
        self.inner.id()
    }

    fn current_commit(&self) -> CommitCounter {
        self.inner.current_commit()
    }

    fn location(&self, scale: Scale<f64>) -> Point<i32, Physical> {
        self.inner.location(scale)
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        self.inner.src()
    }

    fn transform(&self) -> Transform {
        self.inner.transform()
    }

    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.inner.geometry(scale)
    }

    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.inner.damage_since(scale, commit)
    }

    /// Without the corners, or what is behind them would not be drawn.
    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        let origin = self.geometry(scale).loc;
        let side = self.radius.ceil() as i32;
        let (far_x, far_y) = (self.frame.size.w - side, self.frame.size.h - side);
        let corners = [(0, 0), (far_x, 0), (0, far_y), (far_x, far_y)].map(|at| {
            Rectangle::new(
                self.frame.loc - origin + Point::from(at),
                (side, side).into(),
            )
        });
        self.inner
            .opaque_regions(scale)
            .iter()
            .flat_map(|region| region.subtract_rects(corners))
            .collect()
    }

    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }

    fn kind(&self) -> Kind {
        self.inner.kind()
    }
}

impl RenderElement<GlesRenderer> for Rounded {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
    ) -> Result<(), GlesError> {
        let (width, height) = self.texture;
        let at = dst.loc - self.frame.loc;
        let step = if src.size.w > dst.size.w as f64 * 1.2 {
            [
                (src.size.w / width / dst.size.w.max(1) as f64) as f32,
                (src.size.h / height / dst.size.h.max(1) as f64) as f32,
            ]
        } else {
            [0.0, 0.0]
        };
        frame.override_default_tex_program(
            self.program.clone(),
            vec![
                Uniform::new(
                    "u_src",
                    [
                        (src.loc.x / width) as f32,
                        (src.loc.y / height) as f32,
                        (src.size.w / width) as f32,
                        (src.size.h / height) as f32,
                    ],
                ),
                Uniform::new(
                    "u_dst",
                    [
                        at.x as f32,
                        at.y as f32,
                        dst.size.w as f32,
                        dst.size.h as f32,
                    ],
                ),
                Uniform::new(
                    "u_frame",
                    [self.frame.size.w as f32, self.frame.size.h as f32],
                ),
                Uniform::new("u_radius", self.radius),
                Uniform::new("u_flipped", f32::from(u8::from(self.flipped))),
                Uniform::new("u_step", step),
            ],
        );
        let drawn = RenderElement::<GlesRenderer>::draw(
            &self.inner,
            frame,
            src,
            dst,
            damage,
            opaque_regions,
        );
        frame.clear_tex_program_override();
        drawn
    }
}
