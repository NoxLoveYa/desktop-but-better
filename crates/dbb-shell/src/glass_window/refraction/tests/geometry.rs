//! Blur pinning, the region the source delivers, popups and kept pieces, and the luma of several pieces.

use super::*;
use crate::glass_window::look::base_params;
use crate::glass_window::refraction::geometry::{
    clamp_to_strip, combine_luma, grow_for, luma_pieces, reach_px, region_of,
};
use dbb_glass::RectF;
use dbb_win::backdrop::Rect;

// pinning

#[test]
fn a_pinned_blur_is_the_same_for_every_size_of_an_animated_glass() {
    let look = Look::default();
    let big = piece(520.0, 60.0, Some(dock_bounds(520.0, 60.0)));
    let (sigma, dec) = pinned_blur(&look, [520.0, 60.0], big.radius, 96);
    // The glass at rest is narrower; its height is the same, but also try a glass whose height changes.
    for (w, h) in [
        (300.0, 60.0),
        (410.0, 60.0),
        (520.0, 60.0),
        (480.0, 52.0),
        (500.0, 44.0),
    ] {
        let p = piece(w, h, big.bounds);
        let g = piece_params(&look, &p, 96, 40).expect("fits");
        let r = g.resolve();
        assert!(
            (r.sigma_px - sigma).abs() < 1e-3,
            "{w}x{h}: sigma {} vs {sigma}",
            r.sigma_px
        );
        assert_eq!(r.decimation, dec, "{w}x{h}");
    }
}

#[test]
fn without_pinning_the_blur_follows_the_size_which_is_what_pinning_prevents() {
    let look = Look::default();
    let a = base_params(&look, [300.0, 60.0], 20.0, 96)
        .resolve()
        .sigma_px;
    let b = base_params(&look, [300.0, 44.0], 20.0, 96)
        .resolve()
        .sigma_px;
    assert!(
        (a - b).abs() > 0.01,
        "the resolved sigma follows the height: {a} vs {b}"
    );
}

#[test]
fn a_piece_with_bounds_reserves_the_draw_size_of_its_bounds() {
    let look = Look::default();
    let p = piece(300.0, 60.0, Some(dock_bounds(520.0, 60.0)));
    let res = reserve_of(&look, &p, 96, 40).expect("bounds give a reserve");
    let at_bounds = piece_params(&look, &piece(520.0, 60.0, p.bounds), 96, 40)
        .unwrap()
        .resolve()
        .draw_size;
    assert_eq!(res, at_bounds);
    assert!(res[0] >= 520, "{res:?}");
    assert_eq!(
        reserve_of(&look, &piece(300.0, 60.0, None), 96, 40),
        None,
        "no bounds, no reserve"
    );
}

#[test]
fn the_region_reaches_far_enough_for_the_largest_glass_and_its_blur() {
    let look = Look::default();
    let p = piece(300.0, 60.0, Some(dock_bounds(520.0, 60.0)));
    let reach = reach_px(&look, std::slice::from_ref(&p), 96);
    let g = piece_params(&look, &piece(520.0, 60.0, p.bounds), 96, 40)
        .unwrap()
        .resolve();
    assert_eq!(reach, g.margin + g.blur_reach_px());
    let grow = grow_for(&look, std::slice::from_ref(&p), 96);
    assert!(
        grow >= reach && grow.is_multiple_of(GROW_STEP) && grow < reach + GROW_STEP,
        "grow {grow}, reach {reach}"
    );
    // Frosted glass blurs farther.
    let frosted = Look {
        appearance: 1.0,
        ..look
    };
    assert!(reach_px(&frosted, std::slice::from_ref(&p), 96) > reach);
    assert_eq!(grow_for(&look, &[], 96), 0, "no glass, no region");
}

#[test]
fn the_region_is_the_window_grown_on_every_side() {
    let w = Rect {
        left: 100,
        top: 1300,
        right: 900,
        bottom: 1440,
    };
    let r = region_of(w, 24);
    assert_eq!((r.x, r.y, r.w, r.h), (76, 1276, 848, 188));
    assert_eq!(
        (r.right(), r.bottom()),
        (924, 1464),
        "it may reach past the monitor: the source repeats the edge"
    );
}

#[test]
fn a_top_bar_takes_the_monitor_cut_to_its_strip_so_the_windows_below_are_not_backdrop() {
    let monitor = MonitorInfo {
        handle: 1,
        x: 2560,
        y: 0,
        w: 2560,
        h: 1440,
        refresh_hz: 144,
    };
    let bar = Rect {
        left: 2560,
        top: 0,
        right: 5120,
        bottom: 37,
    };
    let cut = clamp_to_strip(monitor, bar);
    assert_eq!((cut.x, cut.y, cut.w, cut.h), (2560, 0, 2560, 37));
    assert_eq!(
        (cut.handle, cut.refresh_hz),
        (1, 144),
        "only the rectangle changes"
    );
    // The region reaches `grow` px below the bar; the valid part stops at the strip, the rest repeats its last row.
    let region = region_of(bar, 56);
    assert_eq!(
        dbb_win::backdrop::geometry::valid_rect(region, &cut),
        Some((56, 56, 2616, 93))
    );
    assert_eq!(region.h, 37 + 112);
    // A bar taller than the monitor, or above it, never gives a negative or oversized height.
    assert_eq!(
        clamp_to_strip(
            monitor,
            Rect {
                bottom: 9999,
                ..bar
            }
        )
        .h,
        1440
    );
    assert_eq!(clamp_to_strip(monitor, Rect { bottom: -5, ..bar }).h, 0);
}

// popups

#[test]
fn a_popup_is_paused_while_it_is_off_the_screen_or_a_fullscreen_app_covers_its_monitor() {
    assert!(!paused(false, false));
    assert!(paused(true, false), "a fullscreen app");
    assert!(paused(false, true), "a popup that is not shown");
    assert!(
        paused(true, true),
        "both: it resumes only when both are over"
    );
}

/// A popup window that a host fed, as `popup::feed` does, on a monitor with refraction on.
fn fed_popup() -> Refraction {
    let monitor = MonitorInfo {
        handle: 1,
        x: 0,
        y: 0,
        w: 2560,
        h: 1440,
        refresh_hz: 144,
    };
    Refraction {
        setting: true,
        env_ok: true,
        monitor: Some(monitor),
        popup: true,
        ..Refraction::default()
    }
}

#[test]
fn pinning_a_popup_changes_no_input_and_keeps_its_source() {
    let t0 = Instant::now();
    let mut r = fed_popup();
    // Shown (the host cleared `hidden`), with its glass and its GPU side: the source starts and goes live.
    r.hidden = false;
    let inputs = r.inputs(true, true, true);
    assert!(inputs.wanted() && !inputs.fullscreen);
    assert_eq!(r.machine.set_inputs(inputs, t0), vec![Action::StartSource]);
    r.machine.first_frame();
    // Pinning changes the host's mode and nothing the window is fed (`Host::pin` calls no setter that reaches here):
    // the inputs are what they were, and the machine has nothing to do.
    assert_eq!(r.inputs(true, true, true), r.machine.inputs());
    assert_eq!(r.machine.set_inputs(r.inputs(true, true, true), t0), vec![]);
    assert!(r.live());
    assert_eq!(
        r.deadline(),
        None,
        "a pinned popover over a still backdrop owes nothing: 0 wake-ups"
    );
    // What does change them: the window going off the screen, which pauses (not stops) the source.
    r.hidden = true;
    assert_eq!(
        r.machine.set_inputs(r.inputs(true, true, true), t0),
        vec![Action::ShowDwm, Action::SuspendSource]
    );
    assert!(r.machine.has_source());
}

#[test]
fn a_window_that_never_asked_is_not_hidden_and_is_not_a_popup() {
    let r = Refraction::default();
    assert!(
        !r.hidden && !r.popup,
        "a bar is never hidden, and keeps the list of windows its owner names"
    );
}

fn flat_piece(w: f32, h: f32) -> PieceData {
    PieceData {
        rect: RectF {
            x: 0.0,
            y: 0.0,
            w,
            h,
        },
        radius: 0.0,
        bounds: None,
        flat: true,
        reads_backdrop: true,
    }
}

#[test]
fn a_plate_inside_the_strip_is_not_measured_twice() {
    let strip = flat_piece(1920.0, 37.0);
    let inside = piece(100.0, 28.0, None);
    let sticking_out = PieceData {
        rect: RectF {
            x: 1880.0,
            y: 9.0,
            w: 100.0,
            h: 28.0,
        },
        ..inside
    };
    // The plate lies in the strip: only the strip is read. One that sticks out of it is its own area.
    assert_eq!(luma_pieces(&[strip, inside]).count(), 1);
    assert!(luma_pieces(&[strip, inside]).next().unwrap().flat);
    assert_eq!(luma_pieces(&[strip, inside, sticking_out]).count(), 2);
    // Without a strip every plate counts; an empty piece never does.
    assert_eq!(luma_pieces(&[inside, sticking_out]).count(), 2);
    assert_eq!(luma_pieces(&[strip, piece(0.0, 28.0, None)]).count(), 1);
}

#[test]
fn a_kept_piece_holds_the_source_while_the_only_plate_is_away_and_the_region_does_not_change_when_it_comes_back(
) {
    let t0 = Instant::now();
    let plate = piece(120.0, 29.0, None);
    let kept = PieceData {
        rect: RectF {
            x: 0.0,
            y: 0.0,
            w: 116.0,
            h: 29.0,
        },
        ..plate
    };
    assert!(has_glass(&[plate], None));
    assert!(
        !has_glass(&[], None),
        "nothing kept, nothing drawn: no glass, the source stops"
    );
    assert!(
        has_glass(&[], Some(&kept)),
        "nothing drawn, one kept: the source stays"
    );
    assert!(!has_glass(&[piece(0.0, 29.0, None)], None));
    // The mode machine: the plate goes (the app plate with no window in front) and comes back.
    let mut r = Refraction {
        setting: true,
        env_ok: true,
        monitor: Some(MonitorInfo {
            handle: 1,
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
            refresh_hz: 60,
        }),
        ..Refraction::default()
    };
    assert_eq!(
        r.machine
            .set_inputs(r.inputs(has_glass(&[plate], Some(&kept)), true, true), t0),
        vec![Action::StartSource]
    );
    r.machine.first_frame();
    assert_eq!(
        r.machine
            .set_inputs(r.inputs(has_glass(&[], Some(&kept)), true, true), t0),
        vec![],
        "the plate went: nothing happens"
    );
    assert!(r.live());
    // The region follows the toggles, not the plate that is shown.
    let look = Look::default();
    assert_eq!(
        grow_for(&look, [&plate, &kept], 96),
        grow_for(&look, [&kept], 96)
    );
    assert_eq!(grow_for(&look, [&kept], 96), grow_for(&look, [&plate], 96));
    // Without it the source would have stopped.
    let mut r = Refraction {
        setting: true,
        env_ok: true,
        monitor: r.monitor,
        ..Refraction::default()
    };
    r.machine.set_inputs(r.inputs(true, true, true), t0);
    r.machine.first_frame();
    assert_eq!(
        r.machine
            .set_inputs(r.inputs(has_glass(&[], None), true, true), t0),
        vec![Action::ShowDwm, Action::StopSource]
    );
}

#[test]
fn the_region_for_a_kept_plate_is_that_of_every_plate_the_bar_can_have() {
    use crate::top_bar::compose::plate_reserve;
    let look = Look::default();
    for dpi in [96u32, 144, 192] {
        let r = plate_reserve(crate::bar::scale(37, dpi), dpi);
        let of_width = |w: f32| PieceData {
            rect: RectF {
                x: 8.0,
                y: r.rect.top as f32,
                w,
                h: r.rect.height() as f32,
            },
            radius: r.radius as f32,
            ..piece(1.0, 1.0, None)
        };
        let kept = of_width(r.rect.width() as f32);
        let kept_grow = grow_for(&look, [&kept], dpi);
        assert!(
            kept_grow > 0,
            "dpi {dpi}: a bar with plates on has a region even with none showing"
        );
        // A plate of any width the bar makes (a glyph's, the app name with its title) asks for no more.
        for w in [r.rect.height() as f32, 60.0, 120.0, 400.0, 1200.0] {
            assert!(
                grow_for(&look, [&of_width(w)], dpi) <= kept_grow,
                "dpi {dpi}, width {w}"
            );
        }
    }
}

#[test]
fn luma_of_several_pieces_is_weighted_by_area() {
    assert_eq!(combine_luma(&[]), None);
    assert_eq!(combine_luma(&[(0.2, 0.0)]), None);
    let l = combine_luma(&[(1.0, 300.0), (0.0, 100.0)]).unwrap();
    assert!((l - 0.75).abs() < 1e-6, "{l}");
}
