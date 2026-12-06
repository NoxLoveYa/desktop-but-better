use super::*;
use dbb_glass::RectF;

fn at(ms: u64, t0: Instant) -> Instant {
    t0 + Duration::from_millis(ms)
}

fn piece(w: f32, h: f32, bounds: Option<RectF>) -> PieceData {
    PieceData {
        rect: RectF {
            x: 10.0,
            y: 9.0,
            w,
            h,
        },
        radius: h * 0.34,
        bounds,
        flat: false,
        reads_backdrop: false,
    }
}

fn dock_bounds(w: f32, h: f32) -> RectF {
    RectF {
        x: 0.0,
        y: 9.0,
        w,
        h,
    }
}

// pacing

#[test]
fn the_first_frame_after_a_pause_is_never_delayed_and_sooner_ones_share_one_deadline() {
    let t0 = Instant::now();
    let mut t = Throttle::new(FPS_CAP);
    assert_eq!(t.request(t0), Go::Now, "the first one");
    t.done(t0);
    assert_eq!(t.deadline(), None, "nothing waits: no timer");
    let interval = Duration::from_secs_f64(1.0 / 60.0);
    // A 280 fps source: three more wake-ups inside the interval.
    assert_eq!(t.request(at(4, t0)), Go::Later(t0 + interval));
    assert_eq!(t.request(at(8, t0)), Go::Queued, "no second timer");
    assert_eq!(t.request(at(12, t0)), Go::Queued);
    assert_eq!(t.deadline(), Some(t0 + interval));
    assert!(!t.due(at(8, t0)));
    assert!(t.due(t0 + interval));
    t.done(t0 + interval);
    assert_eq!(
        t.deadline(),
        None,
        "the timer exists only while a frame waits"
    );
    // A wake-up long after: drawn at once.
    assert_eq!(t.request(at(1000, t0)), Go::Now);
}

#[test]
fn a_timer_that_fires_a_hair_early_is_still_due() {
    let t0 = Instant::now();
    let mut t = Throttle::new(FPS_CAP);
    t.done(t0);
    let Go::Later(d) = t.request(at(1, t0)) else {
        panic!("waits")
    };
    assert!(t.due(d - Duration::from_micros(400)));
    assert!(!t.due(d - Duration::from_millis(2)));
}

#[test]
fn a_capped_source_never_exceeds_sixty_a_second() {
    let t0 = Instant::now();
    let mut t = Throttle::new(FPS_CAP);
    let (mut drawn, mut timers) = (0u32, 0u32);
    // A 280 Hz source for two seconds; the thread wakes for each frame and at each deadline.
    let step = Duration::from_micros(3571);
    let mut now = t0;
    while now < t0 + Duration::from_secs(2) {
        match t.request(now) {
            Go::Now => {
                t.done(now);
                drawn += 1;
            }
            Go::Later(_) => timers += 1,
            Go::Queued => {}
        }
        let next = now + step;
        now = match t.deadline() {
            Some(d) if d < next => {
                if t.due(d) {
                    t.done(d);
                    drawn += 1;
                }
                next
            }
            _ => next,
        };
    }
    assert!((118..=122).contains(&drawn), "{drawn} frames in 2 s");
    assert!(timers <= drawn, "at most one timer per frame: {timers}");
}

#[test]
fn a_spent_deadline_does_not_linger_in_the_past() {
    let t0 = Instant::now();
    let mut t = Throttle::new(FPS_CAP);
    t.done(t0);
    let Go::Later(d) = t.request(at(2, t0)) else {
        panic!("waits")
    };
    assert!(!t.take_due(at(5, t0)), "not due yet: it keeps waiting");
    assert_eq!(t.deadline(), Some(d));
    assert!(t.take_due(d), "due");
    assert_eq!(
        t.deadline(),
        None,
        "taken even if the frame turns out to be gone: the timer is not re-armed in the past"
    );
    assert!(!t.take_due(d), "once");
}

#[test]
fn an_idle_source_leaves_no_deadline() {
    let t = Throttle::new(FPS_CAP);
    assert_eq!(t.deadline(), None);
    assert!(!t.due(Instant::now()));
}

#[test]
fn the_luma_gate_allows_four_a_second() {
    let t0 = Instant::now();
    let mut g = Throttle::new(LUMA_FPS);
    assert_eq!(g.request(t0), Go::Now);
    g.done(t0);
    assert_eq!(g.request(at(100, t0)), Go::Later(at(250, t0)));
    assert_eq!(g.request(at(200, t0)), Go::Queued);
}

// the state of a window that never asked for refraction (option B, the default)

#[test]
fn a_window_in_option_b_has_no_source_no_deadline_and_keeps_its_sprites() {
    let r = Refraction::default();
    assert_eq!(r.phase(), Phase::Dwm);
    assert!(!r.live() && !r.hides_sprites());
    assert_eq!(r.deadline(), None, "no timer: the thread sleeps");
    assert_eq!(r.stats(), Stats::default(), "nothing was ever started");
    assert!(r.source.is_none(), "the source does not exist");
}

#[test]
fn the_earliest_of_the_waiting_deadlines_is_the_one_the_timer_is_set_for() {
    let t0 = Instant::now();
    let mut r = Refraction {
        fade_due: Some(t0 + Duration::from_millis(30)),
        ..Refraction::default()
    };
    assert_eq!(r.deadline(), Some(t0 + Duration::from_millis(30)));
    r.pace.done(t0);
    let Go::Later(d) = r.pace.request(t0 + Duration::from_millis(2)) else {
        panic!("waits")
    };
    assert_eq!(
        r.deadline(),
        Some(d),
        "the frame cap is sooner than the fade"
    );
    r.pace.cancel();
    r.fade_due = None;
    assert_eq!(r.deadline(), None);
}

#[test]
fn a_start_that_waits_for_its_first_frame_owes_a_deadline() {
    let t0 = Instant::now();
    let mut r = Refraction::default();
    let on = Inputs {
        setting: true,
        has_glass: true,
        env_ok: true,
        fullscreen: false,
        ready: true,
    };
    assert_eq!(r.machine.set_inputs(on, t0), vec![Action::StartSource]);
    assert_eq!(
        r.deadline(),
        Some(t0 + super::super::mode::FIRST_FRAME_DEADLINE)
    );
    r.machine.first_frame();
    assert_eq!(
        r.deadline(),
        None,
        "a live window with nothing changing behind it sleeps: 0 frames, 0 wake-ups"
    );
}

#[test]
fn every_deadline_the_window_waits_for_is_one_the_timer_is_armed_for() {
    let t0 = Instant::now();
    let mut r = Refraction::default();
    let ms = |n| t0 + Duration::from_millis(n);
    r.hide_due = Some(ms(30));
    assert_eq!(r.deadline(), Some(ms(30)));
    r.leave_due = Some(ms(20));
    assert_eq!(r.deadline(), Some(ms(20)));
    r.read_due = Some(ms(5));
    assert_eq!(
        r.deadline(),
        Some(ms(5)),
        "the luma read is looked at first"
    );
    r.read_due = None;
    r.leave_due = None;
    r.hide_due = None;
    assert_eq!(r.deadline(), None, "nothing waits: the thread sleeps");
}

#[test]
fn the_sprites_are_hidden_once_one_compositor_frame_after_the_first_refraction_frame() {
    let t0 = Instant::now();
    let mut r = Refraction::default();
    let frame = frame_delay_for(120);
    assert!(!r.schedule_hide(t0, frame), "option B: nothing to hide");
    let on = Inputs {
        setting: true,
        has_glass: true,
        env_ok: true,
        fullscreen: false,
        ready: true,
    };
    r.machine.set_inputs(on, t0);
    assert!(
        !r.schedule_hide(t0, frame),
        "starting: option B still shows"
    );
    r.machine.first_frame();
    assert!(r.schedule_hide(t0, frame));
    assert_eq!(r.deadline(), Some(t0 + frame));
    assert!(
        !r.hides_sprites(),
        "not before the deadline: the sprites stay for the frame"
    );
    assert!(
        !r.schedule_hide(t0 + Duration::from_millis(3), frame),
        "once"
    );
    assert_eq!(
        r.deadline(),
        Some(t0 + frame),
        "the later frames do not push it back"
    );
    r.hide_due = None;
    r.set_shown(true);
    assert!(r.hides_sprites());
    assert!(!r.schedule_hide(t0, frame), "already hidden");
}

#[test]
fn the_wait_for_the_sprites_is_one_compositor_frame_of_the_display() {
    assert_eq!(frame_delay_for(60), Duration::from_micros(16_666 + 2_000));
    assert_eq!(frame_delay_for(240), Duration::from_micros(4_166 + 2_000));
    assert_eq!(frame_delay_for(0), frame_delay_for(60), "unknown: 60 Hz");
    assert_eq!(
        frame_delay_for(10),
        frame_delay_for(30),
        "never longer than a 30 Hz frame"
    );
}

// dock animation and backdrop frames

#[test]
fn a_frame_uploaded_during_an_animation_is_drawn_at_the_grace_deadline_if_no_tick_comes() {
    let t0 = Instant::now();
    let mut a = Animating::default();
    assert!(!a.defers(t0), "no animation: draw now");
    assert_eq!(a.deadline(), None);
    a.set(true, t0);
    assert!(a.defers(at(5, t0)), "rides on the animation's next frame");
    let due = t0 + ANIMATION_FRAME_GRACE;
    assert_eq!(
        a.deadline(),
        Some(due),
        "the draw is owed when the grace ends: the timer is armed for it"
    );
    // The animator was cancelled outside a frame: no tick, no `set` again.
    assert!(!a.take_due(at(20, t0)), "not due yet");
    assert!(a.take_due(due), "due: draw the waiting frame");
    assert_eq!(a.deadline(), None, "once");
    assert!(!a.take_due(due + Duration::from_secs(1)));
}

#[test]
fn a_running_animation_keeps_the_owed_draw_back_and_its_end_leaves_it_owed() {
    let t0 = Instant::now();
    let mut a = Animating::default();
    a.set(true, t0);
    assert!(a.defers(at(10, t0)));
    // The animation ticks again before the deadline: the grace moves on, the draw with it.
    a.set(true, at(40, t0));
    assert!(
        !a.take_due(t0 + ANIMATION_FRAME_GRACE),
        "the animation still runs: its tick presents"
    );
    assert_eq!(a.deadline(), Some(at(40, t0) + ANIMATION_FRAME_GRACE));
    // The animation ends: what it did not present is still owed.
    a.set(false, at(60, t0));
    assert!(a.deadline().is_some());
    assert!(a.take_due(at(40, t0) + ANIMATION_FRAME_GRACE));
    assert!(
        !a.defers(at(200, t0)),
        "after the end a frame is drawn at once"
    );
}

#[test]
fn a_draw_owed_to_an_animation_arms_the_window_timer() {
    let t0 = Instant::now();
    let mut r = Refraction::default();
    r.animating.set(true, t0);
    assert!(r.animating.defers(t0));
    assert_eq!(r.deadline(), Some(t0 + ANIMATION_FRAME_GRACE));
    assert!(r.animating.take_due(t0 + ANIMATION_FRAME_GRACE));
    assert_eq!(r.deadline(), None, "spent: the thread sleeps again");
}

#[test]
fn nothing_is_presented_while_the_hand_over_waits_for_its_first_luma() {
    let mut r = Refraction::default();
    assert!(!r.blocks_present());
    r.first_waits = true;
    assert!(
        r.blocks_present(),
        "a draw before the luma would show the old scheme, then again"
    );
    assert!(
        r.release_first(),
        "the luma is done: the first frame is presented now"
    );
    assert!(!r.blocks_present());
    assert!(!r.release_first(), "once: no second 'live'");
}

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
