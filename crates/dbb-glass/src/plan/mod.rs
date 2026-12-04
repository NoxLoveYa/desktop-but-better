//! The planner of the z-ordered glass layer scene (see `docs/glass-layers.md`, "The planner").
//!
//! Pure CPU: it takes the visible items in `(z, seq)` order with their bounds and, for glass,
//! its footprint and whether it blurs. It works out which glass items depend on something
//! drawn below them, where each one reads its source from, and the list of steps (blur
//! passes, snapshots, work and target passes) that a frame records. Nothing here touches the
//! GPU, so every rule is covered by plain unit tests.


use crate::{geom::Rect, params::GlassParams};

// The rect helpers live in `geom`; these re-exports keep the old `plan::` paths valid until the
// public API pass.
pub use crate::geom::{clamp, grow, intersect, intersects, is_empty, union, RectF};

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
/// The reach follows the resolved blur (`Resolved::chain_sigma_px`, `decimation`). The result
/// is clamped to the canvas; the clamp-to-edge sampler gives the same values from any
/// canvas-sized source there.
pub fn footprint(draw_rect: Rect, params: &GlassParams, canvas: [u32; 2]) -> Rect {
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
    Layer { clear_transparent: bool },
}

/// What the planner needs to know about a glass item.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct GlassGeom {
    /// `footprint(draw_rect, params, canvas)`.
    pub footprint: Rect,
    /// True when the blur chain runs (`Resolved::blurs`).
    pub blurred: bool,
}

/// One visible item. `bounds` is the draw rect for glass, the pixel bounds for content.
/// Items that are not visible, and content items with opacity 0, are left out by the caller.
#[derive(Clone, PartialEq, Debug)]
pub struct PlanItem {
    pub id: ItemId,
    pub z: i32,
    pub seq: u64,
    pub bounds: Rect,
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
    pub id: ItemId,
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
    Blur { glass: ItemId },
    /// Copy of the composite over the footprint of an unblurred dependent glass.
    Snapshot { glass: ItemId },
    /// Layer mode: a pass on `W`. `blit` first copies the backdrop `B` over the work region.
    WorkPass { blit: bool, draws: Vec<ItemId> },
    /// A pass on the output target: `T` (Composite, loaded) or `L` (Layer, cleared).
    TargetPass { clear: bool, draws: Vec<ItemId> },
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Plan {
    /// One entry per glass item, in drawing order.
    pub glass: Vec<GlassPlan>,
    /// Layer mode: `D`, the bounding rect of the footprints of the dependent glass items,
    /// clamped to the canvas. `None` when there is no dependent glass.
    pub work_region: Option<Rect>,
    pub steps: Vec<Step>,
}

impl Plan {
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
/// non-zero area. See the module doc and `docs/glass-layers.md` for the step sequences.
pub fn plan(canvas: [u32; 2], mode: PlanMode, items: &[PlanItem]) -> Plan {
    let n = items.len();
    let dependent: Vec<bool> = items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            item.glass.is_some_and(|g| {
                items[..i]
                    .iter()
                    .any(|earlier| intersects(earlier.bounds, g.footprint))
            })
        })
        .collect();
    let dep_idx: Vec<usize> = (0..n).filter(|&i| dependent[i]).collect();

    let layer = matches!(mode, PlanMode::Layer { .. });
    let clear_transparent = matches!(
        mode,
        PlanMode::Layer {
            clear_transparent: true,
            ..
        }
    );

    // `D`: only Layer mode has a work texture.
    let work_region = if layer {
        dep_idx
            .iter()
            .filter_map(|&i| items[i].glass.map(|g| g.footprint))
            .reduce(union)
            .map(|d| clamp(d, canvas))
    } else {
        None
    };
    let last_dep = dep_idx.last().copied();
    let to_work: Vec<bool> = (0..n)
        .map(|i| match (work_region, last_dep) {
            (Some(d), Some(last)) => i < last && intersects(items[i].bounds, d),
            _ => false,
        })
        .collect();

    let glass = items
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
        .collect();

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

    Plan {
        glass,
        work_region,
        steps,
    }
}

#[cfg(test)]
mod tests;
