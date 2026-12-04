//! The planner of the z-ordered glass layer scene (see `docs/glass-layers.md`, "The planner").
//!
//! Pure CPU: it takes the visible items in `(z, seq)` order with their bounds and, for glass,
//! its footprint and whether it blurs. It works out which glass items depend on something
//! drawn below them, where each one reads its source from, and the list of steps (blur
//! passes, snapshots, work and target passes) that a frame records. Nothing here touches the
//! GPU, so every rule is covered by plain unit tests.

use crate::{content::quad_bounds, gpu::Rect, params::GlassParams};

/// Identifies a scene item. Never reused within a scene.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ItemId(pub(crate) u32);

/// Float pixel rectangle, the placement of a content item. Its edges are anti-aliased by the
/// shader.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    /// Smallest integer rect that holds every pixel the rect can touch; a rect without area
    /// (zero or negative size, NaN) is empty. This is `content::quad_bounds`, the one rule for
    /// planning, scissors and the shader's early exit.
    pub fn pixel_bounds(&self) -> Rect {
        quad_bounds([self.x, self.y, self.w, self.h])
    }
}

fn right(r: Rect) -> i64 {
    i64::from(r.x) + i64::from(r.w)
}

fn bottom(r: Rect) -> i64 {
    i64::from(r.y) + i64::from(r.h)
}

/// True when the rect has no area.
pub fn is_empty(r: Rect) -> bool {
    r.w == 0 || r.h == 0
}

/// Overlap of two rects, `None` when it has no area (touching edges do not count).
pub fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let x0 = i64::from(a.x).max(i64::from(b.x));
    let y0 = i64::from(a.y).max(i64::from(b.y));
    let x1 = right(a).min(right(b));
    let y1 = bottom(a).min(bottom(b));
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(Rect {
        x: x0 as i32,
        y: y0 as i32,
        w: (x1 - x0) as u32,
        h: (y1 - y0) as u32,
    })
}

/// True when the rects overlap with a non-zero area.
pub fn intersects(a: Rect, b: Rect) -> bool {
    intersect(a, b).is_some()
}

/// Bounding rect of both. An empty rect does not contribute.
pub fn union(a: Rect, b: Rect) -> Rect {
    if is_empty(a) {
        return b;
    }
    if is_empty(b) {
        return a;
    }
    let x0 = i64::from(a.x).min(i64::from(b.x));
    let y0 = i64::from(a.y).min(i64::from(b.y));
    let x1 = right(a).max(right(b));
    let y1 = bottom(a).max(bottom(b));
    Rect {
        x: x0 as i32,
        y: y0 as i32,
        w: (x1 - x0) as u32,
        h: (y1 - y0) as u32,
    }
}

/// `r` grown by `by` pixels on every side.
pub fn grow(r: Rect, by: u32) -> Rect {
    Rect {
        x: r.x.saturating_sub(by as i32),
        y: r.y.saturating_sub(by as i32),
        w: r.w.saturating_add(by.saturating_mul(2)),
        h: r.h.saturating_add(by.saturating_mul(2)),
    }
}

/// `r` clipped to the canvas `(0, 0, canvas)`. A rect fully outside gives an empty rect at the
/// origin.
pub fn clamp(r: Rect, canvas: [u32; 2]) -> Rect {
    let whole = Rect {
        x: 0,
        y: 0,
        w: canvas[0],
        h: canvas[1],
    };
    intersect(r, whole).unwrap_or(Rect {
        x: 0,
        y: 0,
        w: 0,
        h: 0,
    })
}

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
mod tests {
    use super::*;

    const CANVAS: [u32; 2] = [640, 360];

    fn rect(x: i32, y: i32, w: u32, h: u32) -> Rect {
        Rect { x, y, w, h }
    }

    fn id(n: u32) -> ItemId {
        ItemId(n)
    }

    fn layer(clear_transparent: bool) -> PlanMode {
        PlanMode::Layer { clear_transparent }
    }

    /// Glass of 100x40 px around `centre`, blur pinned to `sigma` (0 = off). The shadow is
    /// off, so the margin is `margin_px` (draw rect 108x48) and the numbers stay small.
    fn glass_params(sigma: f32) -> GlassParams {
        GlassParams {
            size_px: [100.0, 40.0],
            shadow_opacity: 0.0,
            ..GlassParams::default()
        }
        .with_blur(sigma, 0)
    }

    fn glass(n: u32, z: i32, centre: [i32; 2], sigma: f32) -> PlanItem {
        let params = glass_params(sigma);
        let bounds = params.draw_rect(centre);
        PlanItem {
            id: id(n),
            z,
            seq: u64::from(n),
            bounds,
            glass: Some(GlassGeom {
                footprint: footprint(bounds, &params, CANVAS),
                blurred: sigma > 0.0,
            }),
        }
    }

    fn quad(n: u32, z: i32, bounds: Rect) -> PlanItem {
        PlanItem {
            id: id(n),
            z,
            seq: u64::from(n),
            bounds,
            glass: None,
        }
    }

    /// Glass at (200, 100) of draw rect (146, 76, 108, 48); sigma 2 footprint (138, 68, 124, 64).
    fn g(n: u32, z: i32) -> PlanItem {
        glass(n, z, [200, 100], 2.0)
    }

    fn target(clear: bool, draws: &[u32]) -> Step {
        Step::TargetPass {
            clear,
            draws: draws.iter().map(|&n| id(n)).collect(),
        }
    }

    fn work(blit: bool, draws: &[u32]) -> Step {
        Step::WorkPass {
            blit,
            draws: draws.iter().map(|&n| id(n)).collect(),
        }
    }

    fn blur(n: u32) -> Step {
        Step::Blur { glass: id(n) }
    }

    fn snapshot(n: u32) -> Step {
        Step::Snapshot { glass: id(n) }
    }

    // 1
    #[test]
    fn empty_scene() {
        let p = plan(CANVAS, PlanMode::Composite, &[]);
        assert!(p.steps.is_empty());
        assert!(p.glass.is_empty());
        assert_eq!(p.work_region, None);

        for clear_transparent in [true, false] {
            let p = plan(CANVAS, layer(clear_transparent), &[]);
            assert_eq!(p.steps, vec![target(true, &[])]);
            assert_eq!(p.work_region, None);
        }
    }

    // 2
    #[test]
    fn one_blurred_glass() {
        let items = [g(1, 0)];
        let p = plan(CANVAS, PlanMode::Composite, &items);
        assert_eq!(p.steps, vec![blur(1), target(false, &[1])]);
        let gp = p.glass_plan(id(1)).unwrap();
        assert_eq!(gp.source, Source::Backdrop);
        assert!(!gp.write_target);
        assert!(!gp.to_work);

        let p = plan(CANVAS, layer(true), &items);
        assert_eq!(p.steps, vec![blur(1), target(true, &[1])]);
        let gp = p.glass_plan(id(1)).unwrap();
        assert_eq!(gp.source, Source::Backdrop);
        assert!(gp.write_target);

        let p = plan(CANVAS, layer(false), &items);
        assert!(!p.glass_plan(id(1)).unwrap().write_target);
        assert_eq!(p.pass_count(), 3);
    }

    // 3
    #[test]
    fn quad_above_glass_is_independent() {
        let items = [g(1, 0), quad(2, 10, rect(160, 90, 40, 20))];
        for mode in [PlanMode::Composite, layer(true)] {
            let p = plan(CANVAS, mode, &items);
            assert_eq!(p.glass_plan(id(1)).unwrap().source, Source::Backdrop);
            assert_eq!(p.work_region, None);
            let clear = matches!(mode, PlanMode::Layer { .. });
            assert_eq!(p.steps, vec![blur(1), target(clear, &[1, 2])]);
        }
    }

    // 4
    #[test]
    fn quad_below_makes_glass_dependent() {
        let items = [quad(1, -1, rect(160, 90, 40, 20)), g(2, 0)];
        let fp = items[1].glass.unwrap().footprint;
        assert_eq!(fp, rect(138, 68, 124, 64));

        let p = plan(CANVAS, layer(true), &items);
        assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Composite);
        assert_eq!(p.work_region, Some(fp));
        assert_eq!(
            p.steps,
            vec![work(true, &[1]), blur(2), target(true, &[1, 2])]
        );
        // The quad lies under the draw rect, so the glass must blend.
        assert!(!p.glass_plan(id(2)).unwrap().write_target);

        let p = plan(CANVAS, PlanMode::Composite, &items);
        assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Composite);
        assert_eq!(p.work_region, None);
        assert_eq!(
            p.steps,
            vec![target(false, &[1]), blur(2), target(false, &[2])]
        );
    }

    // 5
    #[test]
    fn footprint_edge_touch_versus_overlap() {
        // Footprint is (138, 68, 124, 64): x 138..262, y 68..132.
        let touching = [quad(1, -1, rect(38, 90, 100, 20)), g(2, 0)];
        let overlapping = [quad(1, -1, rect(38, 90, 101, 20)), g(2, 0)];
        let below = [quad(1, -1, rect(160, 4, 40, 64)), g(2, 0)];
        let below_by_one = [quad(1, -1, rect(160, 4, 40, 65)), g(2, 0)];
        for mode in [PlanMode::Composite, layer(true)] {
            for items in [&touching, &below] {
                let p = plan(CANVAS, mode, items);
                assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Backdrop);
            }
            for items in [&overlapping, &below_by_one] {
                let p = plan(CANVAS, mode, items);
                assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Composite);
            }
        }
        // Zero-area bounds never overlap.
        let empty = [quad(1, -1, rect(160, 90, 0, 20)), g(2, 0)];
        let p = plan(CANVAS, PlanMode::Composite, &empty);
        assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Backdrop);
    }

    // 6
    #[test]
    fn glass_over_glass() {
        let items = [g(1, 0), glass(2, 1, [240, 110], 2.0)];
        let p = plan(CANVAS, layer(true), &items);
        assert_eq!(p.glass_plan(id(1)).unwrap().source, Source::Backdrop);
        assert!(p.glass_plan(id(1)).unwrap().to_work);
        assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Composite);
        assert!(!p.glass_plan(id(2)).unwrap().to_work);
        assert_eq!(
            p.steps,
            vec![blur(1), work(true, &[1]), blur(2), target(true, &[1, 2])]
        );
        // The lower glass has nothing below, the upper one does.
        assert!(p.glass_plan(id(1)).unwrap().write_target);
        assert!(!p.glass_plan(id(2)).unwrap().write_target);

        let p = plan(CANVAS, PlanMode::Composite, &items);
        assert_eq!(
            p.steps,
            vec![blur(1), target(false, &[1]), blur(2), target(false, &[2])]
        );
    }

    // 7
    #[test]
    fn ties_follow_insertion_order() {
        // Same z, inserted: quad (seq 1), glass (seq 2), quad (seq 3).
        let mut items = vec![
            quad(3, 5, rect(160, 90, 40, 20)),
            PlanItem { seq: 2, ..g(2, 5) },
            PlanItem {
                seq: 1,
                ..quad(1, 5, rect(160, 90, 40, 20))
            },
        ];
        sort_items(&mut items);
        let order: Vec<u32> = items.iter().map(|i| i.id.0).collect();
        assert_eq!(order, vec![1, 2, 3]);
        let p = plan(CANVAS, PlanMode::Composite, &items);
        // The quad inserted before is below the glass, the one inserted after is above.
        assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Composite);
        assert_eq!(
            p.steps,
            vec![target(false, &[1]), blur(2), target(false, &[2, 3])]
        );

        // `set_z` changes z only and keeps seq: the glass moves above both quads.
        for item in &mut items {
            if item.id == id(2) {
                item.z = 9;
            }
        }
        sort_items(&mut items);
        let order: Vec<u32> = items.iter().map(|i| i.id.0).collect();
        assert_eq!(order, vec![1, 3, 2]);
        assert_eq!(items[2].seq, 2);

        // And below both with a lower z.
        items[2].z = 1;
        sort_items(&mut items);
        let order: Vec<u32> = items.iter().map(|i| i.id.0).collect();
        assert_eq!(order, vec![2, 1, 3]);
        let p = plan(CANVAS, PlanMode::Composite, &items);
        assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Backdrop);
    }

    // 8
    #[test]
    fn unblurred_dependent_glass_snapshots() {
        let below = quad(1, -1, rect(160, 90, 40, 20));
        let unblurred = glass(2, 0, [200, 100], 0.0);
        assert!(!unblurred.glass.unwrap().blurred);
        let items = [below, unblurred];

        let p = plan(CANVAS, PlanMode::Composite, &items);
        assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Snapshot);
        assert_eq!(
            p.steps,
            vec![target(false, &[1]), snapshot(2), target(false, &[2])]
        );

        let p = plan(CANVAS, layer(true), &items);
        assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Snapshot);
        assert_eq!(
            p.steps,
            vec![work(true, &[1]), snapshot(2), target(true, &[1, 2])]
        );
        assert_eq!(p.pass_count(), 2);

        // An unblurred independent glass has no step but its draw.
        let p = plan(CANVAS, PlanMode::Composite, &[items[1].clone()]);
        assert_eq!(p.steps, vec![target(false, &[2])]);
    }

    // 9
    #[test]
    fn work_passes_only_hold_items_that_matter() {
        // Dependent glass 3 (footprint x 138..262, y 68..132). Quad 1 is under it, quad 2 is far
        // away, quad 4 comes after the glass.
        let items = [
            quad(1, -2, rect(160, 90, 40, 20)),
            quad(2, -1, rect(500, 300, 40, 20)),
            g(3, 0),
            quad(4, 1, rect(160, 90, 40, 20)),
        ];
        let p = plan(CANVAS, layer(true), &items);
        assert_eq!(p.work_region, Some(rect(138, 68, 124, 64)));
        assert_eq!(
            p.steps,
            vec![work(true, &[1]), blur(3), target(true, &[1, 2, 3, 4])]
        );
        assert!(p.glass_plan(id(3)).unwrap().source == Source::Composite);
        assert!(!p.glass_plan(id(3)).unwrap().to_work);
    }

    #[test]
    fn work_region_unions_and_splits_runs() {
        // Dock-like scene: icons under the panel, a label, then a button over the panel's right
        // end. Panel and button are both dependent.
        let panel = glass(5, 0, [200, 100], 2.0);
        let button = glass(7, 20, [250, 100], 2.0);
        let items = [
            quad(1, -10, rect(150, 90, 20, 20)),
            quad(2, -10, rect(180, 90, 20, 20)),
            panel,
            quad(6, 10, rect(150, 110, 100, 10)),
            button,
            quad(8, 30, rect(150, 90, 20, 20)),
        ];
        let p = plan(CANVAS, layer(true), &items);
        let fp_panel = items[2].glass.unwrap().footprint;
        let fp_button = items[4].glass.unwrap().footprint;
        assert_eq!(p.work_region, Some(union(fp_panel, fp_button)));
        assert_eq!(
            p.steps,
            vec![
                work(true, &[1, 2]),
                blur(5),
                work(false, &[5, 6]),
                blur(7),
                target(true, &[1, 2, 5, 6, 7, 8]),
            ]
        );
        assert!(p.glass_plan(id(5)).unwrap().to_work);
        assert!(!p.glass_plan(id(7)).unwrap().to_work);
        assert_eq!(p.pass_count(), 7);

        let p = plan(CANVAS, PlanMode::Composite, &items);
        assert_eq!(
            p.steps,
            vec![
                target(false, &[1, 2]),
                blur(5),
                target(false, &[5, 6]),
                blur(7),
                target(false, &[7, 8]),
            ]
        );
        assert_eq!(p.pass_count(), 7);
    }

    #[test]
    fn independent_blurs_go_first() {
        // Glass 2 is independent, glass 4 depends on quad 3, which lies in its footprint only.
        let items = [
            quad(1, -1, rect(400, 250, 30, 30)),
            glass(2, 0, [100, 50], 2.0),
            glass(4, 1, [420, 265], 2.0),
        ];
        let p = plan(CANVAS, PlanMode::Composite, &items);
        assert_eq!(p.glass_plan(id(2)).unwrap().source, Source::Backdrop);
        assert_eq!(p.glass_plan(id(4)).unwrap().source, Source::Composite);
        assert_eq!(
            p.steps,
            vec![
                blur(2),
                target(false, &[1, 2]),
                blur(4),
                target(false, &[4])
            ]
        );
    }

    // 10
    #[test]
    fn footprint_blur_grows_by_pad_plus_two() {
        // `glass_params` has no shadow, so the draw rect below is the 4 px margin one.
        let params = glass_params(2.0);
        let draw = params.draw_rect([300, 200]);
        assert_eq!(draw, rect(246, 176, 108, 48));
        // sigma 2: kernel radius 6, so pad 6 and 8 px of growth.
        assert_eq!(footprint(draw, &params, CANVAS), rect(238, 168, 124, 64));

        // Half-res: the kernel is for sigma 1 in decimated px (radius 4), so pad 4 * 2 = 8.
        let half = GlassParams {
            blur_decimation: 2,
            ..glass_params(2.0)
        };
        assert_eq!(footprint(draw, &half, CANVAS), rect(236, 166, 128, 68));
        // Quarter-res: sigma 0.5 (radius 2), pad 2 * 4 = 8.
        let quarter = GlassParams {
            blur_decimation: 4,
            ..glass_params(2.0)
        };
        assert_eq!(footprint(draw, &quarter, CANVAS), rect(236, 166, 128, 68));
        // sigma 1: 3 -> 2 pairs -> radius 4 -> grow 6.
        let s = glass_params(1.0);
        assert_eq!(footprint(draw, &s, CANVAS), rect(240, 170, 120, 60));
        // sigma 3: 9 -> 5 pairs -> radius 10 -> grow 12.
        let s3 = glass_params(3.0);
        assert_eq!(footprint(draw, &s3, CANVAS), rect(234, 164, 132, 72));
    }

    #[test]
    fn footprint_is_clamped_to_the_canvas() {
        let params = glass_params(2.0);
        // Draw rect touching the top-left corner.
        let draw = params.draw_rect([54, 24]);
        assert_eq!(draw, rect(0, 0, 108, 48));
        assert_eq!(footprint(draw, &params, CANVAS), rect(0, 0, 116, 56));
        // Draw rect touching the bottom-right corner.
        let draw = params.draw_rect([640 - 54, 360 - 24]);
        assert_eq!(draw, rect(532, 312, 108, 48));
        assert_eq!(footprint(draw, &params, CANVAS), rect(524, 304, 116, 56));
    }

    #[test]
    fn footprint_without_blur_is_the_draw_rect_plus_two() {
        // The lens looks inward, so even a strong dispersion does not widen the footprint.
        let params = GlassParams {
            blur_scale: 0.0,
            dispersion: 0.05,
            shadow_opacity: 0.0,
            ..GlassParams::default()
        };
        let draw = params.draw_rect([300, 200]);
        assert_eq!(draw, rect(96, 116, 408, 168));
        assert_eq!(footprint(draw, &params, CANVAS), rect(94, 114, 412, 172));

        // With the default shadow the draw rect carries the margin 18; the footprint follows.
        let params = GlassParams {
            blur_scale: 0.0,
            ..GlassParams::default()
        };
        let draw = params.draw_rect([300, 200]);
        assert_eq!(draw, rect(82, 102, 436, 196));
        assert_eq!(footprint(draw, &params, CANVAS), rect(80, 100, 440, 200));
    }

    #[test]
    fn footprint_pad_follows_the_resolved_blur() {
        // Default appearance: sigma 3 on a 400x160 glass, full resolution: kernel radius 10,
        // pad 10, footprint grows by 12.
        let params = GlassParams::default();
        let draw = params.draw_rect([300, 200]);
        assert_eq!(footprint(draw, &params, CANVAS), rect(70, 90, 460, 220));
        // Half resolution (pinned): kernel for sigma 1.5 (radius 6 decimated px), pad 12,
        // footprint grows by 14.
        let half = GlassParams {
            blur_decimation: 2,
            ..GlassParams::default()
        };
        assert_eq!(footprint(draw, &half, CANVAS), rect(68, 88, 464, 224));
        // Ultra-clear: sigma 1.5, full resolution: radius 6, pad 6, grows by 8.
        let clear = GlassParams {
            appearance: 0.0,
            ..GlassParams::default()
        };
        assert_eq!(footprint(draw, &clear, CANVAS), rect(74, 94, 452, 212));
    }

    #[test]
    fn footprint_covers_the_full_blur_reach_at_the_tinted_end() {
        // Fully tinted: sigma 40 at eighth resolution is a kernel for sigma 5 (radius 16
        // decimated px), so pad 128 px; the draw rect (436x196) is 4 modulo 8 on both sides, so
        // the chain's region is rounded up by 4: reach 128 + 4 + 1 = 133, and the footprint
        // grows by 134 (not the 30 + 2 that a chain capped at sigma 10 gave).
        let tinted = GlassParams {
            appearance: 1.0,
            ..GlassParams::default()
        };
        let r = tinted.resolve();
        assert_eq!((r.chain_sigma_px(), r.decimation), (40.0, 8));
        assert_eq!(r.blur_reach_px(), 133);
        let canvas = [1000, 800];
        let draw = tinted.draw_rect([500, 400]);
        assert_eq!(draw, rect(282, 302, 436, 196));
        let fp = footprint(draw, &tinted, canvas);
        assert_eq!(fp, rect(148, 168, 704, 464));
        // The footprint holds everything the chain reads: reach beyond the draw rect + 1.
        assert_eq!(
            fp,
            grow(draw, r.blur_reach_px() + 1),
            "footprint = draw rect + reach + 1 px of safety"
        );
        let reads = crate::blur::source_reads(draw, r.chain_sigma_px(), r.decimation);
        assert_eq!(
            intersect(reads, fp),
            Some(reads),
            "the chain reads inside it"
        );
        // A pinned decimation too low for the sigma is clamped to the cap, and the footprint
        // follows the clamped sigma (10 at decimation 1: radius 30).
        let clamped = GlassParams {
            blur_decimation: 1,
            ..tinted
        };
        assert_eq!(clamped.resolve().chain_sigma_px(), 10.0);
        assert_eq!(footprint(draw, &clamped, canvas), rect(250, 270, 500, 260));
    }

    #[test]
    fn rect_helpers() {
        let a = rect(0, 0, 10, 10);
        assert_eq!(intersect(a, rect(5, 5, 10, 10)), Some(rect(5, 5, 5, 5)));
        assert_eq!(intersect(a, rect(10, 0, 5, 5)), None);
        assert_eq!(intersect(a, rect(0, 0, 0, 5)), None);
        assert_eq!(union(a, rect(20, -5, 5, 5)), rect(0, -5, 25, 15));
        assert_eq!(union(a, rect(50, 50, 0, 0)), a);
        assert_eq!(union(rect(7, 7, 0, 3), a), a);
        assert_eq!(grow(a, 3), rect(-3, -3, 16, 16));
        assert_eq!(clamp(rect(-5, -5, 20, 20), [12, 8]), rect(0, 0, 12, 8));
        assert_eq!(clamp(rect(100, 100, 5, 5), [12, 8]), rect(0, 0, 0, 0));
        // Large values do not overflow.
        let big = rect(i32::MAX - 1, 0, u32::MAX, 4);
        assert!(!intersects(big, a));
    }

    #[test]
    fn pixel_bounds_of_float_rects() {
        let r = RectF {
            x: 10.25,
            y: 5.0,
            w: 20.5,
            h: 3.0,
        };
        assert_eq!(r.pixel_bounds(), rect(10, 5, 21, 3));
        // One rule with `quad_bounds`: no area is empty, at a fractional position too.
        for (x, w, h) in [(10.5, 0.0, 4.0), (-2.5, 1.0, -4.0), (3.0, -1.0, 2.0)] {
            let none = RectF { x, y: -0.5, w, h };
            assert!(is_empty(none.pixel_bounds()), "{none:?}");
        }
        let nan = RectF {
            x: f32::NAN,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        };
        assert!(is_empty(nan.pixel_bounds()));
    }

    #[test]
    fn footprint_holds_what_the_chain_reads_for_every_decimation_and_size() {
        // Odd glass sizes make the draw rect round up unevenly at every decimation; the
        // footprint (unclamped, on a big canvas) must still hold the chain's reads.
        let big = [4000, 4000];
        for decimation in [1u32, 2, 4, 8] {
            for extra in 0..8 {
                let params = GlassParams {
                    size_px: [100.0 + extra as f32, 40.0 + extra as f32],
                    shadow_opacity: 0.0,
                    ..GlassParams::default()
                }
                .with_blur(2.0 * decimation as f32, decimation);
                let r = params.resolve();
                let draw = params.draw_rect([2000, 2000]);
                let fp = footprint(draw, &params, big);
                let reads = crate::blur::source_reads(draw, r.chain_sigma_px(), r.decimation);
                assert_eq!(
                    intersect(reads, fp),
                    Some(reads),
                    "decimation {decimation} extra {extra}: {reads:?} not in {fp:?}"
                );
            }
        }
    }
}
