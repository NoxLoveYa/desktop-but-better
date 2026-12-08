//! Private per-item state of the scene and the pure helpers that read items: the glass and quad
//! comparisons, the draw order and the planner input.

use crate::{
    arena::UniformSlot,
    blur::BlurChain,
    content::{BlitBinding, ContentImage, QuadBinding, QuadParams, ViewBinding},
    geom::{is_empty, Rect},
    params::GlassParams,
};

use super::{
    plan::{self, GlassGeom, ItemId, PlanItem, Source},
    types::{GlassItem, ImageId, ItemKind, Quad},
};

#[derive(Default)]
pub(super) struct Dirty {
    pub(super) plan: bool,
    pub(super) frame: bool,
}

/// Uniform buffer and bind group of one glass item for one destination.
pub(super) struct DestBinding {
    pub(super) uniforms: UniformSlot,
    pub(super) bind_group: wgpu::BindGroup,
}

/// What invalidates the textures of a glass item (see `Scene::build_glass`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct GlassKey {
    // `rect` is not part of what a blur chain is bound to: see `same_chain`.
    /// `Scene::epoch` when it was built: the source textures `B`, `T`, `W` are the same.
    pub(super) epoch: u64,
    pub(super) rect: Rect,
    pub(super) sigma_bits: u32,
    /// Blur decimation: 1, 2 or 4.
    pub(super) decimation: u32,
    pub(super) source: Source,
    /// Footprint of the snapshot texture (unblurred dependent glass only).
    pub(super) snapshot: Option<Rect>,
}

impl GlassKey {
    /// The two keys differ at most in `rect`, and the glass blurs: a blur chain built for one
    /// can be moved or resized to the other (`BlurChain::set_region`).
    pub(super) fn same_chain(&self, other: &Self) -> bool {
        Self {
            rect: other.rect,
            ..*self
        } == *other
            && self.snapshot.is_none()
            && self.sigma_bits != 0
    }
}

impl GlassGpu {
    /// The blur chain (if any) can hold a draw rect `rect` and a reserve `reserve` without a
    /// new texture.
    pub(super) fn fits(&self, rect: Rect, reserve: [u32; 2]) -> bool {
        self.blur
            .as_ref()
            .is_none_or(|chain| chain.fits(rect, reserve))
    }
}

pub(super) struct GlassGpu {
    pub(super) key: GlassKey,
    pub(super) blur: Option<BlurChain>,
    pub(super) snapshot: Option<wgpu::Texture>,
    /// What the glass samples: blur output, snapshot, or the backdrop.
    pub(super) source: wgpu::TextureView,
    /// Region of the canvas that `source` covers (the glass shader's `blur_region`).
    pub(super) blur_region: Rect,
    pub(super) target: DestBinding,
    /// Only when `W` and the target have different origins; otherwise `target` serves both.
    pub(super) work: Option<DestBinding>,
    /// `Scene::uniform_gen` at the last uniform write.
    pub(super) written_gen: u64,
}

/// GPU state of a quad. The uniform holds canvas coordinates only, so one binding serves
/// every destination.
pub(super) struct QuadGpu {
    pub(super) binding: QuadBinding,
    /// The image the bind group holds, with the version of its pixels.
    pub(super) image: Option<(ImageId, u64)>,
}

/// What the scene planned a custom item with.
pub(super) struct CustomGpu {
    pub(super) bounds: Rect,
}

pub(super) enum ItemGpu {
    None,
    Glass(Box<GlassGpu>),
    Quad(Box<QuadGpu>),
    Custom(CustomGpu),
}

/// An uploaded image. `version` changes whenever the pixels are replaced.
pub(super) struct ImageEntry {
    pub(super) id: ImageId,
    pub(super) version: u64,
    pub(super) image: ContentImage,
}

pub(super) struct Item {
    pub(super) id: ItemId,
    pub(super) z: i32,
    pub(super) seq: u64,
    pub(super) visible: bool,
    pub(super) kind: ItemKind,
    pub(super) gpu: ItemGpu,
    /// Look values changed: the next `prepare` rewrites the uniforms.
    pub(super) uniforms_dirty: bool,
    /// Glass only: the largest draw rect size the blur textures are allocated for
    /// (`Scene::reserve_glass`); `[0, 0]` reserves the draw rect's own size.
    pub(super) reserve: [u32; 2],
    /// Glass only: reads the plain backdrop whatever is drawn below it (`Scene::set_reads_backdrop`).
    pub(super) reads_backdrop: bool,
}

/// The work texture `W` (Layer mode): canvas-sized, holds the backdrop and the items below
/// the dependent glass over the work region.
pub(super) struct Work {
    pub(super) texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
    pub(super) binding: ViewBinding,
    pub(super) blit: BlitBinding,
    /// `Scene::epoch` the blit binding (it reads the backdrop) was built for.
    pub(super) blit_epoch: u64,
}

/// Which destination a pass draws into.
#[derive(Clone, Copy)]
pub(super) enum Dest {
    /// `W`, clipped to the work region.
    Work(Rect),
    /// `T` or `L`.
    Target,
}

/// What the scene reads from a glass item to plan and to build its blur chain: the draw
/// rect, the footprint, and the resolved blur settings.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct GlassSetup {
    pub(super) rect: Rect,
    pub(super) footprint: Rect,
    /// Blur sigma in pixels; 0 when the glass does not blur.
    pub(super) sigma: f32,
    /// Blur decimation: 1, 2 or 4.
    pub(super) decimation: u32,
}

impl GlassSetup {
    pub(super) fn new(glass: &GlassItem, canvas: [u32; 2]) -> Self {
        let rect = glass.draw_rect();
        let resolved = glass.params.resolve();
        Self {
            rect,
            footprint: plan::footprint(rect, &glass.params, canvas),
            sigma: resolved.chain_sigma_px(),
            decimation: resolved.decimation,
        }
    }

    pub(super) fn blurred(&self) -> bool {
        self.sigma > 0.0
    }
}

/// True when both glass items would be drawn alike: the centre, every field that reaches
/// the uniforms (the packed bits, which `GlassParams` has no `PartialEq` for) and the ones
/// that only shape the blur chain.
pub(super) fn same_glass(a: &GlassItem, b: &GlassItem) -> bool {
    let probe = Rect {
        x: 0,
        y: 0,
        w: 0,
        h: 0,
    };
    let pack = |p: &GlassParams| p.pack(probe, [0.0; 2], [0, 0], probe);
    let (ra, rb) = (a.params.resolve(), b.params.resolve());
    a.centre == b.centre
        && ra.margin == rb.margin
        && ra.chain_sigma_px().to_bits() == rb.chain_sigma_px().to_bits()
        && ra.decimation == rb.decimation
        && pack(&a.params)
            .iter()
            .zip(pack(&b.params))
            .all(|(x, y)| x.to_bits() == y.to_bits())
}

// ---- quads ----

pub(super) fn quad_params(quad: &Quad) -> QuadParams {
    QuadParams {
        rect: [quad.rect.x, quad.rect.y, quad.rect.w, quad.rect.h],
        corner_radius_px: quad.corner_radius_px,
        fill: quad.fill,
        opacity: quad.opacity,
    }
}

pub(super) fn quad_pixel_bounds(quad: &Quad) -> Rect {
    quad_params(quad).bounds()
}

/// True when both quads draw alike: the same image and the same packed uniform bits (so a
/// NaN does not read as a change every frame).
pub(super) fn same_quad(a: &Quad, b: &Quad) -> bool {
    let bits = |q: &Quad| quad_params(q).pack(false).map(f32::to_bits);
    a.image == b.image && bits(a) == bits(b)
}

/// A quad draws something: opacity above 0 and a rect with area.
pub(super) fn quad_draws(quad: &Quad) -> bool {
    quad.opacity > 0.0 && !is_empty(quad_pixel_bounds(quad))
}

// ---- the draw order ----

/// The draw order of an item: `(z, seq)`, ascending.
pub(super) type OrderKey = (i32, u64);

/// Where an item in `items` (ascending by id: ids are handed out in insertion order, and
/// removal keeps the order) is stored.
pub(super) fn find_item(items: &[Item], id: ItemId) -> Option<usize> {
    items.binary_search_by_key(&id.0, |item| item.id.0).ok()
}

/// The order key of the last glass item among `planned` (in draw order), `None` without glass.
pub(super) fn last_glass_key(planned: &[PlanItem]) -> Option<OrderKey> {
    planned
        .iter()
        .rev()
        .find(|item| item.glass.is_some())
        .map(|item| (item.z, item.seq))
}

/// Does replacing quad `old` by `new` need a re-plan? `key` is the quad's order key and
/// `glass_top` the key of the last glass of the plan (`last_glass_key`).
///
/// The plan reads a content item through its place in the draw order and its bounds, and the
/// bounds only matter to glass drawn after it (dependency, work region, work pass, no-blend
/// write): the planner looks at the items before a glass. A quad that is drawn after every
/// glass is never before one, so moving or resizing it, over a glass or away from it, gives
/// the plan a re-plan would give. That is the only case without a re-plan; a quad that is not
/// after every glass (or the same key as the last one) re-plans whenever its bounds change, and
/// every quad does when it starts or stops drawing.
pub(super) fn quad_change_replans(
    old: &Quad,
    new: &Quad,
    key: OrderKey,
    glass_top: Option<OrderKey>,
) -> bool {
    quad_draws(old) != quad_draws(new)
        || (quad_pixel_bounds(old) != quad_pixel_bounds(new)
            && glass_top.is_some_and(|top| key <= top))
}

/// The item is in the `(z, seq)` order: visible, and for content it can touch a pixel (a
/// quad needs opacity above 0 and an area, a custom item non-empty bounds). Items outside
/// it draw nothing and cause no dependency. A glass item with an empty draw rect stays in,
/// so `prepare` can report it.
pub(super) fn in_order(item: &Item) -> bool {
    item.visible
        && match &item.kind {
            ItemKind::Glass(_) => true,
            ItemKind::Quad(quad) => quad_draws(quad),
            ItemKind::Custom(custom) => !is_empty(custom.bounds()),
        }
}

/// `None` when the item is not in the draw order.
pub(super) fn plan_item(item: &Item, canvas: [u32; 2]) -> Option<PlanItem> {
    if !in_order(item) {
        return None;
    }
    let (bounds, glass) = match &item.kind {
        ItemKind::Glass(glass) => {
            let setup = GlassSetup::new(glass, canvas);
            (
                setup.rect,
                Some(GlassGeom {
                    footprint: setup.footprint,
                    blurred: setup.blurred(),
                    reads_backdrop: item.reads_backdrop,
                }),
            )
        }
        ItemKind::Quad(quad) => (quad_pixel_bounds(quad), None),
        ItemKind::Custom(custom) => (custom.bounds(), None),
    };
    Some(PlanItem {
        id: item.id,
        z: item.z,
        seq: item.seq,
        bounds,
        glass,
    })
}

#[cfg(test)]
mod tests;
