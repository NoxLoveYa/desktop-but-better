//! Refraction: full glass over a backdrop bigger than the window, and animated glass that allocates nothing.

use super::*;
use dbb_glass::{GlassItem, ItemKind};

// Refraction: full glass over a backdrop texture bigger than the window, and animated glass that allocates nothing.

const DOCK_WINDOW: [u32; 2] = [700, 150];
pub(super) const GROW: u32 = 40;

/// The dock's glass at width `w`, `h` high, centred in the window and 6 px above its bottom edge; its bounds are the
/// widest the dock gets (what `dock::ui` gives `set_glass_bounds`).
fn dock_piece(rig: &mut Rig, w: f32, h: f32) {
    let x = ((DOCK_WINDOW[0] as f32 - w) / 2.0).round();
    rig.content.set_piece(
        0,
        RectF {
            x,
            y: 144.0 - h,
            w,
            h,
        },
        20.0,
    );
    rig.content.set_piece_bounds(
        0,
        Some(RectF {
            x: 50.0,
            y: 90.0,
            w: 600.0,
            h: 54.0,
        }),
    );
}

#[test]
fn the_magnifying_dock_in_refraction_allocates_nothing_after_its_first_frame() {
    let Some(mut rig) = rig_sized(DOCK_WINDOW, Some(GROW)) else {
        eprintln!("no DX12 adapter: skipped");
        return;
    };
    dock_piece(&mut rig, 400.0, 54.0);
    assert!(rig.owed(), "the first frame is owed");
    let first = rig.scene.stats();
    assert!(
        first.textures_created > 0,
        "the blur chain is made once: {first:?}"
    );
    assert_eq!(first.dependent_glass, 0);

    let mut retargeted = 0;
    for w in (402..=600).step_by(2).chain((300..=598).rev().step_by(5)) {
        dock_piece(&mut rig, w as f32, 54.0);
        assert!(rig.owed(), "width {w}");
        let s = rig.scene.stats();
        assert_eq!(
            (s.textures_created, s.gpu_objects_created),
            (0, 0),
            "width {w}: {s:?}"
        );
        retargeted += s.blur_retargeted;
    }
    assert!(
        retargeted > 100,
        "the chain followed the glass instead of being rebuilt: {retargeted}"
    );
    // Nothing moves: no frame at all.
    assert!(!rig.owed());
    rig.gpu.wait();
    assert_eq!(rig.gpu.error_count(), 0, "wgpu reported errors");
}

#[test]
fn the_height_of_an_animated_glass_does_not_rebuild_the_blur_either() {
    let Some(mut rig) = rig_sized(DOCK_WINDOW, Some(GROW)) else {
        return;
    };
    dock_piece(&mut rig, 400.0, 54.0);
    assert!(rig.owed());
    for h in [52.0, 50.0, 48.0, 54.0, 46.0] {
        dock_piece(&mut rig, 400.0, h);
        assert!(rig.owed(), "height {h}");
        let s = rig.scene.stats();
        assert_eq!(
            (s.textures_created, s.gpu_objects_created),
            (0, 0),
            "height {h}: {s:?}"
        );
    }
}

/// The control of the two tests above: the same animation with the blur left to `resolve` (sigma follows the height)
/// rebuilds the chain, so the tests do see an allocation when there is one.
#[test]
fn unpinned_glass_rebuilds_its_blur_when_its_height_changes() {
    let Some(mut rig) = rig_sized(DOCK_WINDOW, Some(GROW)) else {
        return;
    };
    let look = Look::default();
    let unpinned = |h: f32| {
        crate::glass_window::look::glass_params(&look, [400.0, h], 20.0, 96, 40).expect("fits")
    };
    let id = rig.scene.insert(
        0,
        ItemKind::Glass(GlassItem {
            centre: [GROW as i32 + 350, GROW as i32 + 117],
            params: unpinned(54.0),
        }),
    );
    assert!(rig.scene.prepare(&rig.gpu).unwrap());
    let mut created = 0;
    for h in [52.0, 50.0, 48.0] {
        rig.scene.set_glass(
            id,
            &GlassItem {
                centre: [GROW as i32 + 350, GROW as i32 + 117],
                params: unpinned(h),
            },
        );
        assert!(rig.scene.prepare(&rig.gpu).unwrap());
        created += rig.scene.stats().textures_created;
    }
    assert!(
        created > 0,
        "an unpinned height change makes new blur textures"
    );
}

#[test]
fn refraction_draws_the_body_that_option_b_leaves_to_dwm() {
    let Some(mut rig) = rig_sized(DOCK_WINDOW, Some(GROW)) else {
        return;
    };
    dock_piece(&mut rig, 400.0, 54.0);
    assert!(rig.owed());
    let px = rig.draw();
    let at = |x: u32, y: u32| &px[((y * DOCK_WINDOW[0] + x) * 4) as usize..][..4];
    // The middle of the glass (window pixels): drawn, over the grey backdrop, opaque.
    assert_eq!(at(350, 117)[3], 255, "refraction draws the body");
    assert!(
        at(350, 117)[0] > 40,
        "a veiled grey, not black: {:?}",
        at(350, 117)
    );
    // Outside the glass and its shadow, nothing.
    assert_eq!(at(5, 5)[3], 0);
    rig.gpu.wait();
    assert_eq!(rig.gpu.error_count(), 0, "wgpu reported errors");
}

#[test]
fn switching_the_item_kind_makes_the_glass_again_without_leaking_items() {
    let Some(mut rig) = rig_sized(DOCK_WINDOW, Some(GROW)) else {
        return;
    };
    for _ in 0..20 {
        dock_piece(&mut rig, 400.0, 54.0);
        assert!(rig.owed());
        assert_eq!(rig.items.glass.iter().flatten().count(), 1);
        rig.items.reset_glass(&mut rig.scene);
        assert!(rig.items.glass.is_empty(), "every glass item is removed");
    }
}
