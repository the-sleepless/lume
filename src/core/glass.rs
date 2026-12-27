use smithay::{
    backend::renderer::{
        element::{Element, Id, Kind, RenderElement},
        gles::{GlesError, GlesFrame, GlesRenderer, element::TextureShaderElement},
        utils::{CommitCounter, DamageSet, DamageSnapshot, OpaqueRegions},
    },
    utils::{Buffer, Physical, Point, Rectangle, Scale, Transform},
};

pub struct Glass {
    inner: TextureShaderElement,
    id: Id,
    damage: DamageSnapshot<i32, Physical>,
    /// The part of the backdrop seen through this pane, in its pixels.
    seen: Rectangle<f64, Physical>,
}

impl Glass {
    pub fn new(
        inner: TextureShaderElement,
        id: Id,
        damage: DamageSnapshot<i32, Physical>,
        seen: Rectangle<f64, Physical>,
    ) -> Self {
        Self {
            inner,
            id,
            damage,
            seen,
        }
    }
}

impl Element for Glass {
    fn id(&self) -> &Id {
        &self.id
    }

    fn current_commit(&self) -> CommitCounter {
        self.damage.current_commit()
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
        let size = self.geometry(scale).size;
        let whole = Rectangle::from_size(size);
        let Some(changed) = self.damage.damage_since(commit) else {
            return DamageSet::from_slice(&[whole]);
        };
        let zoom = (
            f64::from(size.w) / self.seen.size.w.max(1.0),
            f64::from(size.h) / self.seen.size.h.max(1.0),
        );
        changed
            .into_iter()
            .filter_map(|area| {
                let area = area.to_f64().intersection(self.seen)?;
                let from = area.loc - self.seen.loc;
                let to = from + area.size.to_point();
                let start: Point<i32, Physical> =
                    Point::from((from.x * zoom.0, from.y * zoom.1)).to_i32_floor();
                let end: Point<i32, Physical> =
                    Point::from((to.x * zoom.0, to.y * zoom.1)).to_i32_ceil();
                Rectangle::new(start, (end.x - start.x, end.y - start.y).into()).intersection(whole)
            })
            .collect()
    }

    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        self.inner.opaque_regions(scale)
    }

    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }

    fn kind(&self) -> Kind {
        self.inner.kind()
    }
}

impl RenderElement<GlesRenderer> for Glass {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
    ) -> Result<(), GlesError> {
        RenderElement::<GlesRenderer>::draw(&self.inner, frame, src, dst, damage, opaque_regions)
    }
}
