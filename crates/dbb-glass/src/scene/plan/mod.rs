//! The planner of the z-ordered glass layer scene (see `docs/glass-layers.md`, "The planner").
//!
//! Pure CPU: it takes the visible items in `(z, seq)` order with their bounds and, for glass,
//! its footprint and whether it blurs. It works out which glass items depend on something
//! drawn below them, where each one reads its source from, and the list of steps (blur
//! passes, snapshots, work and target passes) that a frame records. Nothing here touches the
//! GPU, so every rule is covered by plain unit tests.
//!
//! The one rule: a glass item is *dependent* when an item drawn before it (lower `z`, or equal
//! `z` and inserted earlier) has bounds that overlap the glass's footprint with a non-zero
//! area. A dependent glass cannot read the plain backdrop, because something was drawn under
//! it; it reads the composite so far instead (`Source::Composite`, or `Source::Snapshot` when
//! it does not blur). An independent glass reads the backdrop and its blur runs first, before
//! any pass of the frame.
//!
//! Ids are opaque: [`ItemId`] is handed out by [`Scene::insert`](crate::Scene::insert), so the
//! planner is exercised by this module's unit tests and, through the scene, by `tests/scene`.
//! `PrepareStats::dependent_glass` and `Scene::passes` show what it planned for a live scene.

use crate::{
    geom::{clamp, grow, intersects, union, Rect},
    params::GlassParams,
};

/// Identifies a scene item. Never reused within a scene.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ItemId(pub(crate) u32);

/// Canvas rect a glass item can read from its source, for a glass drawn into `draw_rect`
/// (`GlassParams::draw_rect`).
///
/// * Blur on: `draw_rect` grown by `Resolved::blur_reach_px + 1`. The reach is what the chain
///   reads beyond the draw rect: the kernel radius in decimated pixels times the decimation
///   (`blur::pad_px`: 128 px at sigma 40, eighth resolution), the rows and columns its region
///   is rounded up by, and 1 px of safety; the footprint adds one more. The glass itself
///   reads only the blur output, which covers the draw rect.
/// * Blur off: the glass samples its source directly. Every lookup of the look (the lens
///   moves it inward along the edge normal, the shadow and the spill read at most the margin
///   outside the shape) stays inside the draw rect, so it grows by 2 px: the bilinear taps
///   and a 1 px safety margin.
///
/// * Overlay glass (`GlassParams::overlay`): it reads nothing, so the footprint is empty and
///   nothing drawn below makes it dependent.
///
/// The reach follows the resolved blur (`Resolved::chain_sigma_px`, `decimation`). The result
/// is clamped to the canvas; the clamp-to-edge sampler gives the same values from any
/// canvas-sized source there.
pub fn footprint(draw_rect: Rect, params: &GlassParams, canvas: [u32; 2]) -> Rect {
    if params.overlay {
        return Rect {
            x: draw_rect.x,
            y: draw_rect.y,
            w: 0,
            h: 0,
        };
    }
    let resolved = params.resolve();
    let by = if resolved.blurs() {
        resolved.blur_reach_px() + 1
    } else {
        2
    };
    clamp(grow(draw_rect, by), canvas)
}

/// Where a frame is drawn.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PlanMode {
    /// Onto a canvas-sized target that already holds the backdrop.
    Composite,
    /// Onto a transparent layer. `clear_transparent` is true when the layer is cleared to
    /// transparent black, which allows the no-blend glass write. (Where the layer sits on the
    /// canvas does not change the plan: the scene clips each draw to it.)
    Layer {
        /// The layer is cleared to transparent black.
        clear_transparent: bool,
    },
}

/// What the planner needs to know about a glass item.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct GlassGeom {
    /// `footprint(draw_rect, params, canvas)`.
    pub footprint: Rect,
    /// True when the blur chain runs (`Resolved::blurs`).
    pub blurred: bool,
    /// The glass asks to read the plain backdrop whatever is drawn below it (`Scene::set_reads_backdrop`): it is never
    /// dependent. Its own pixels then show the backdrop, not the items under it.
    pub reads_backdrop: bool,
}

/// One visible item. `bounds` is the draw rect for glass, the pixel bounds for content.
/// Items that are not visible, and content items with opacity 0, are left out by the caller.
#[derive(Clone, PartialEq, Debug)]
pub struct PlanItem {
    /// The scene item this describes.
    pub id: ItemId,
    /// Stacking value; higher draws later.
    pub z: i32,
    /// Insertion order, the tie-break for equal `z`.
    pub seq: u64,
    /// Draw rect for glass, pixel bounds for content.
    pub bounds: Rect,
    /// `Some` for a glass item, `None` for content.
    pub glass: Option<GlassGeom>,
}

/// Sorts items into drawing order: ascending `(z, seq)`. `seq` is assigned at insert and kept
/// by `set_z`, so equal `z` draws in insertion order.
pub fn sort_items(items: &mut [PlanItem]) {
    items.sort_by_key(|item| (item.z, item.seq));
}

/// Where the blur (or the glass, when it does not blur) reads its pixels.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// The backdrop texture `B`. Nothing below the glass in its footprint.
    Backdrop,
    /// The composite so far (`T` or `W`), read by the blur passes at the glass' place.
    Composite,
    /// A copy of the composite over the footprint, taken at the glass' place (unblurred glass).
    Snapshot,
}

/// Plan of one glass item.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GlassPlan {
    /// The glass item this plans.
    pub id: ItemId,
    /// Where the glass (or its blur) reads its pixels.
    pub source: Source,
    /// Layer mode: the glass is also drawn into the work texture `W`.
    pub to_work: bool,
    /// Layer mode: drawn into the layer with the no-blend write pipeline (cleared transparent
    /// layer and nothing earlier under its draw rect). Otherwise src-over.
    pub write_target: bool,
}

/// One step of a frame, in recording order.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Step {
    /// The two blur passes of a glass item.
    Blur {
        /// The glass whose blur chain is recorded.
        glass: ItemId,
    },
    /// Copy of the composite over the footprint of an unblurred dependent glass.
    Snapshot {
        /// The glass that reads the copy.
        glass: ItemId,
    },
    /// Layer mode: a pass on `W`. `blit` first copies the backdrop `B` over the work region.
    WorkPass {
        /// Copy the backdrop over the work region before drawing.
        blit: bool,
        /// Items drawn in this pass, in order.
        draws: Vec<ItemId>,
    },
    /// A pass on the output target: `T` (Composite, loaded) or `L` (Layer, cleared).
    TargetPass {
        /// Clear the target first (Layer) instead of loading it (Composite).
        clear: bool,
        /// Items drawn in this pass, in order.
        draws: Vec<ItemId>,
    },
}

/// The plan of one frame: what each glass reads, the work region, and the steps to record.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Plan {
    /// One entry per glass item, in drawing order.
    pub glass: Vec<GlassPlan>,
    /// Layer mode: `D`, the bounding rect of the footprints of the dependent glass items,
    /// clamped to the canvas. `None` when there is no dependent glass.
    pub work_region: Option<Rect>,
    /// What a frame records, in order.
    pub steps: Vec<Step>,
}

impl Plan {
    /// The plan of the glass item `id`, `None` when it is not a planned glass.
    pub fn glass_plan(&self, id: ItemId) -> Option<&GlassPlan> {
        self.glass.iter().find(|g| g.id == id)
    }

    /// Number of timed render passes the steps record (a blur is two: a decimating blur chain
    /// also has a downsample pass, which is timed with its horizontal pass).
    pub fn pass_count(&self) -> usize {
        self.steps
            .iter()
            .map(|step| match step {
                Step::Blur { .. } => 2,
                Step::Snapshot { .. } => 0,
                Step::WorkPass { .. } | Step::TargetPass { .. } => 1,
            })
            .sum()
    }
}

/// Plans one frame. `items` must already be in drawing order (see `sort_items`) and hold
/// visible items only.
///
/// A glass item is *dependent* when an earlier item's bounds overlap its footprint with a
/// non-zero area, unless it reads the plain backdrop by request (`GlassGeom::reads_backdrop`).
/// See the module doc and `docs/glass-layers.md` for the step sequences.
pub fn plan(canvas: [u32; 2], mode: PlanMode, items: &[PlanItem]) -> Plan {
    let n = items.len();
    let dependent = dependent_flags(items);
    let dep_idx: Vec<usize> = (0..n).filter(|&i| dependent[i]).collect();

    let layer = matches!(mode, PlanMode::Layer { .. });
    let clear_transparent = matches!(
        mode,
        PlanMode::Layer {
            clear_transparent: true,
            ..
        }
    );

    let work_region = work_region_of(canvas, items, &dep_idx, layer);
    let to_work = to_work_flags(items, &dep_idx, work_region);
    let glass = glass_plans(items, &dependent, &to_work, clear_transparent);
    let steps = plan_steps(items, &dependent, &dep_idx, &to_work, layer);

    Plan {
        glass,
        work_region,
        steps,
    }
}

/// Per item: a glass whose footprint an earlier item's bounds overlap, and that does not read
/// the plain backdrop by request.
fn dependent_flags(items: &[PlanItem]) -> Vec<bool> {
    items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            item.glass.is_some_and(|g| {
                !g.reads_backdrop
                    && items[..i]
                        .iter()
                        .any(|earlier| intersects(earlier.bounds, g.footprint))
            })
        })
        .collect()
}

/// `D`: only Layer mode has a work texture.
fn work_region_of(
    canvas: [u32; 2],
    items: &[PlanItem],
    dep_idx: &[usize],
    layer: bool,
) -> Option<Rect> {
    if layer {
        dep_idx
            .iter()
            .filter_map(|&i| items[i].glass.map(|g| g.footprint))
            .reduce(union)
            .map(|d| clamp(d, canvas))
    } else {
        None
    }
}

/// Per item: drawn into the work texture, because it is before the last dependent glass and
/// touches `D`.
fn to_work_flags(items: &[PlanItem], dep_idx: &[usize], work_region: Option<Rect>) -> Vec<bool> {
    let last_dep = dep_idx.last().copied();
    (0..items.len())
        .map(|i| match (work_region, last_dep) {
            (Some(d), Some(last)) => i < last && intersects(items[i].bounds, d),
            _ => false,
        })
        .collect()
}

/// One entry per glass item, in drawing order.
fn glass_plans(
    items: &[PlanItem],
    dependent: &[bool],
    to_work: &[bool],
    clear_transparent: bool,
) -> Vec<GlassPlan> {
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| item.glass.is_some())
        .map(|(i, item)| GlassPlan {
            id: item.id,
            source: match (dependent[i], item.glass.is_some_and(|g| g.blurred)) {
                (false, _) => Source::Backdrop,
                (true, true) => Source::Composite,
                (true, false) => Source::Snapshot,
            },
            to_work: to_work[i],
            write_target: clear_transparent
                && !items[..i]
                    .iter()
                    .any(|earlier| intersects(earlier.bounds, item.bounds)),
        })
        .collect()
}

/// What a frame records, in order.
fn plan_steps(
    items: &[PlanItem],
    dependent: &[bool],
    dep_idx: &[usize],
    to_work: &[bool],
    layer: bool,
) -> Vec<Step> {
    let n = items.len();
    let ids = |range: std::ops::Range<usize>, only_work: bool| -> Vec<ItemId> {
        range
            .filter(|&i| !only_work || to_work[i])
            .map(|i| items[i].id)
            .collect()
    };
    let dependent_step = |i: usize| {
        let id = items[i].id;
        if items[i].glass.is_some_and(|g| g.blurred) {
            Step::Blur { glass: id }
        } else {
            Step::Snapshot { glass: id }
        }
    };
    // End of the run of items that starts at the `k`-th dependent glass.
    let run_end = |k: usize| dep_idx.get(k + 1).copied().unwrap_or(n);

    let mut steps = Vec::new();
    // Independent blurs read nothing drawn this frame, so they all go first.
    for (i, item) in items.iter().enumerate() {
        if !dependent[i] && item.glass.is_some_and(|g| g.blurred) {
            steps.push(Step::Blur { glass: item.id });
        }
    }

    if layer {
        if let Some(&first) = dep_idx.first() {
            steps.push(Step::WorkPass {
                blit: true,
                draws: ids(0..first, true),
            });
            for (k, &d) in dep_idx.iter().enumerate() {
                steps.push(dependent_step(d));
                let draws = ids(d..run_end(k), true);
                if !draws.is_empty() {
                    steps.push(Step::WorkPass { blit: false, draws });
                }
            }
        }
        // Layer mode always records its target pass, so the swap chain is cleared.
        steps.push(Step::TargetPass {
            clear: true,
            draws: ids(0..n, false),
        });
    } else {
        let first = dep_idx.first().copied().unwrap_or(n);
        let draws = ids(0..first, false);
        if !draws.is_empty() {
            steps.push(Step::TargetPass {
                clear: false,
                draws,
            });
        }
        for (k, &d) in dep_idx.iter().enumerate() {
            steps.push(dependent_step(d));
            steps.push(Step::TargetPass {
                clear: false,
                draws: ids(d..run_end(k), false),
            });
        }
    }

    steps
}

#[cfg(test)]
mod tests;
