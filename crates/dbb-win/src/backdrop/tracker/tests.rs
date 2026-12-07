use super::super::win_events::Kind;
use super::*;

fn options(enabled: bool) -> MirrorOptions {
    let mut o = MirrorOptions::default();
    o.anim.enabled = enabled;
    o
}

fn tracker(own: Vec<isize>, region: Region) -> (ThumbTracker, Arc<TrackerShared>) {
    let shared = Arc::new(TrackerShared::new(region));
    // Mirror handle 1 is not in the z-order: every rebuild finds an empty list.
    (
        ThumbTracker::new(1, own, region, shared.clone(), options(true), 60),
        shared,
    )
}

#[test]
fn pause_and_resume_are_acknowledged_without_a_mirror_window() {
    let region = Region {
        x: 0,
        y: 0,
        w: 100,
        h: 50,
    };
    let (mut tracker, shared) = tracker(vec![], region);
    tracker.handle(Event::Command(Command::Pause.code()));
    assert!(tracker.paused);
    // Window events are ignored while paused.
    tracker.handle(Event::Window {
        kind: Kind::Show,
        hwnd: 5,
        at: 0,
    });
    assert_eq!(shared.stats.rebuilds.load(Ordering::Relaxed), 1);
    tracker.handle(Event::Command(Command::Resume.code()));
    assert!(!tracker.paused);
    assert_eq!(shared.stats.rebuilds.load(Ordering::Relaxed), 2);
    assert!(shared.wait_ack(2, std::time::Duration::from_millis(5)));
}

#[test]
fn a_resync_lists_the_windows_again_unless_the_tracker_is_paused() {
    let region = Region {
        x: 0,
        y: 0,
        w: 100,
        h: 50,
    };
    let (mut tracker, shared) = tracker(vec![], region);
    let rebuilds = || shared.stats.rebuilds.load(Ordering::Relaxed);
    let before = rebuilds();
    tracker.handle(Event::Resync);
    assert_eq!(rebuilds(), before + 1);
    tracker.handle(Event::Command(Command::Pause.code()));
    let paused = rebuilds();
    tracker.handle(Event::Resync);
    assert_eq!(
        rebuilds(),
        paused,
        "a paused tracker keeps nothing: its Resume lists"
    );
    assert!(tracker.paused);
}

#[test]
fn a_region_command_takes_the_new_region_and_is_acknowledged() {
    let region = Region {
        x: 0,
        y: 0,
        w: 100,
        h: 50,
    };
    let (mut tracker, shared) = tracker(vec![], region);
    let moved = Region {
        x: 10,
        y: 20,
        w: 200,
        h: 60,
    };
    *shared.region.lock().unwrap() = moved;
    tracker.handle(Event::Command(Command::Region.code()));
    assert_eq!(tracker.set.region(), moved);
    assert_eq!(
        *shared.laid_out.lock().unwrap(),
        moved,
        "the capture tags its frames with the new region"
    );
    assert!(shared.wait_ack(1, std::time::Duration::from_millis(5)));
}

#[test]
fn events_of_our_own_windows_change_nothing() {
    let region = Region {
        x: 0,
        y: 0,
        w: 100,
        h: 50,
    };
    let (mut tracker, shared) = tracker(vec![7], region);
    tracker.handle(Event::Window {
        kind: Kind::Show,
        hwnd: 7,
        at: 0,
    });
    tracker.handle(Event::Window {
        kind: Kind::Reorder,
        hwnd: 1,
        at: 0,
    });
    assert_eq!(shared.stats.rebuilds.load(Ordering::Relaxed), 1);
    // A structural event of another window rebuilds.
    tracker.handle(Event::Window {
        kind: Kind::Show,
        hwnd: 8,
        at: 0,
    });
    assert_eq!(shared.stats.rebuilds.load(Ordering::Relaxed), 2);
}

/// A tracker with an open animation of a window that does not exist and no clock thread (the test
/// writes the clock's `tick_at` itself and plays the mirror's frames into the probe).
fn animating() -> (ThumbTracker, Arc<TrackerShared>, Arc<ClockShared>) {
    use super::super::{anim::Animation, geometry::Rect};
    let (mut tracker, shared) = tracker(
        vec![],
        Region {
            x: 0,
            y: 0,
            w: 100,
            h: 50,
        },
    );
    let clock = tracker.clock_state.clone().expect("a clock state");
    tracker.clock = None;
    tracker.animator.start(Animation {
        hwnd: 5,
        kind: AnimKind::Open,
        t0: qpc_100ns() + 100_000_000,
        rect: Rect {
            left: 0,
            top: 0,
            right: 10,
            bottom: 10,
        },
        dpi_scale: 1.0,
        under: Vec::new(),
        from: None,
        visible: None,
        button: None,
    });
    (tracker, shared, clock)
}

/// One tick whose update lands in a mirror frame 5 ms later.
fn tick_and_land(tracker: &mut ThumbTracker, shared: &TrackerShared, clock: &ClockShared) {
    clock.tick_at.store(qpc_100ns(), Ordering::SeqCst);
    tracker.on_tick();
    shared.probe.on_frame(qpc_100ns() + 50_000, 0);
}

#[test]
fn the_landing_estimate_changes_at_the_end_of_a_burst_and_not_during_it() {
    let (mut tracker, shared, clock) = animating();
    let frame = settings::frame_ms(60);
    let lead = (1.5 * frame * 10_000.0).round() as i64;
    assert_eq!(tracker.lead_100ns(), lead);
    for i in 0..6 {
        tick_and_land(&mut tracker, &shared, &clock);
        assert_eq!(
            shared.stats.landing_estimate(),
            None,
            "tick {i}: still the same burst"
        );
        assert_eq!(tracker.estimate.current(), None);
    }
    assert_eq!(shared.stats.probe_arms.load(Ordering::Relaxed), 6);
    assert_eq!(
        shared.stats.landing_samples.load(Ordering::Relaxed),
        5,
        "the sixth is taken at the next tick"
    );
    // The window's animation is over now: this tick is the last of the burst.
    tracker.animator.retime(5, 0);
    clock.tick_at.store(qpc_100ns(), Ordering::SeqCst);
    tracker.on_tick();
    assert!(tracker.animator.is_empty());
    let est = shared
        .stats
        .landing_estimate()
        .expect("an estimate after the burst");
    assert_eq!(tracker.estimate.current(), Some(est));
    assert!((40_000..200_000).contains(&est), "about 5 ms: {est}");
    assert_eq!(shared.stats.landing_samples.load(Ordering::Relaxed), 6);
    assert_eq!(
        shared.stats.probe_arms.load(Ordering::Relaxed),
        6,
        "the last tick arms nothing"
    );
    assert!(!shared.probe.is_armed());
    // The product's lead is the fixed one: an estimate does not move it.
    assert_eq!(
        tracker.options.anim.lead,
        settings::Lead::Fixed {
            frames: settings::DEFAULT_LEAD_FRAMES
        }
    );
    assert_eq!(tracker.lead_100ns(), lead);
}

#[test]
fn a_burst_with_no_mirror_frames_gives_no_estimate_and_the_trace_records_the_ticks() {
    let (mut tracker, shared, clock) = animating();
    shared.probe.set_trace(true);
    for _ in 0..4 {
        clock.tick_at.store(qpc_100ns(), Ordering::SeqCst);
        tracker.on_tick();
    }
    tracker.animator.retime(5, 0);
    clock.tick_at.store(qpc_100ns(), Ordering::SeqCst);
    tracker.on_tick();
    assert_eq!(shared.stats.landing_estimate(), None);
    assert!(!shared.probe.is_armed());
    let trace = shared.probe.drain_trace();
    assert_eq!(
        trace.len(),
        4,
        "the arms of ticks 1 to 4 were looked at by the ticks after them"
    );
    assert!(trace
        .iter()
        .all(|r| r.landing.is_none() && r.posted_at >= r.tick_at));
}

#[test]
fn a_pause_ends_the_burst() {
    let (mut tracker, shared, clock) = animating();
    for _ in 0..5 {
        tick_and_land(&mut tracker, &shared, &clock);
    }
    assert_eq!(shared.stats.landing_estimate(), None);
    tracker.handle(Event::Command(Command::Pause.code()));
    assert!(
        shared.stats.landing_estimate().is_some(),
        "five samples fold in at the pause"
    );
    assert!(!shared.probe.is_armed());
}

#[test]
fn a_window_that_is_gone_never_starts_an_animation() {
    let region = Region {
        x: 0,
        y: 0,
        w: 100,
        h: 50,
    };
    let (mut tracker, shared) = tracker(vec![], region);
    // The handle 9 does not exist: it is not drawn, so its first show is not an open.
    tracker.handle(Event::Window {
        kind: Kind::Show,
        hwnd: 9,
        at: qpc_100ns(),
    });
    tracker.handle(Event::Window {
        kind: Kind::Destroy,
        hwnd: 9,
        at: qpc_100ns(),
    });
    assert_eq!(shared.stats.opens.load(Ordering::Relaxed), 0);
    assert!(tracker.animator.is_empty());
}

/// A window that is never shown, at `x`, `y`: its rectangle is what the tracker reads. The caller destroys it.
fn parked(x: i32, y: i32) -> isize {
    use super::super::{mirror_window::create_window, source::HideMode};
    create_window(Region { x, y, w: 50, h: 50 }, HideMode::Under)
        .expect("a window")
        .0 as isize
}

fn destroy(h: isize) {
    // SAFETY: the window was made by the test, on this thread.
    let _ = unsafe {
        windows::Win32::UI::WindowsAndMessaging::DestroyWindow(super::super::fidelity::hwnd(h))
    };
}

fn send(tracker: &mut ThumbTracker, kind: Kind, hwnd: isize) {
    tracker.handle(Event::Window {
        kind,
        hwnd,
        at: qpc_100ns(),
    });
}

#[test]
fn show_hide_and_cloak_of_a_window_that_misses_the_region_do_not_rebuild() {
    let region = Region {
        x: 0,
        y: 0,
        w: 100,
        h: 50,
    };
    let (mut tracker, shared) = tracker(vec![], region);
    let rebuilds = || shared.stats.rebuilds.load(Ordering::Relaxed);
    let (far, near) = (parked(20_000, 20_000), parked(10, 10));
    let start = rebuilds();
    for kind in [Kind::Show, Kind::Hide, Kind::Cloaked, Kind::Uncloaked] {
        send(&mut tracker, kind, far);
    }
    assert_eq!(rebuilds(), start, "nothing near the region changed");
    for (i, kind) in [Kind::Show, Kind::Hide, Kind::Cloaked, Kind::Uncloaked]
        .into_iter()
        .enumerate()
    {
        send(&mut tracker, kind, near);
        assert_eq!(
            rebuilds(),
            start + 1 + i as u64,
            "{kind:?} of a window on the region"
        );
    }
    // The structural events that name no window still rebuild.
    send(&mut tracker, Kind::Reorder, 8);
    assert_eq!(rebuilds(), start + 5);
    destroy(far);
    destroy(near);
}

#[test]
fn a_location_change_far_from_the_region_is_ignored_and_one_that_enters_it_is_picked_up() {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    };
    let region = Region {
        x: 0,
        y: 0,
        w: 100,
        h: 50,
    };
    let (mut tracker, shared) = tracker(vec![], region);
    let rebuilds = || shared.stats.rebuilds.load(Ordering::Relaxed);
    let ignored = || shared.stats.ignored_moves.load(Ordering::Relaxed);
    let far = parked(20_000, 20_000);
    let (start, ignored_before) = (rebuilds(), ignored());
    send(&mut tracker, Kind::Location, far);
    assert_eq!(rebuilds(), start);
    assert_eq!(ignored(), ignored_before + 1);
    let remembered = tracker
        .rects
        .get(&far)
        .copied()
        .expect("its rectangle is kept");
    assert_eq!((remembered.left, remembered.top), (20_000, 20_000));
    // It moves onto the region: the list is made again.
    // SAFETY: our own window, moved on this thread.
    unsafe {
        SetWindowPos(
            super::super::fidelity::hwnd(far),
            None,
            10,
            10,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    }
    .expect("moved");
    send(&mut tracker, Kind::Location, far);
    assert_eq!(
        rebuilds(),
        start + 1,
        "a window that reaches the region is picked up"
    );
    assert_eq!(ignored(), ignored_before + 1);
    destroy(far);
}

/// A plain opaque popup (no extended style) at `x`, `y`, never shown. The caller destroys it.
fn opaque_popup(x: i32, y: i32) -> isize {
    use windows::{
        core::{w, PCWSTR},
        Win32::UI::WindowsAndMessaging::{CreateWindowExW, WINDOW_EX_STYLE, WS_POPUP},
    };
    // SAFETY: a window of the system's STATIC class made on this thread.
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            PCWSTR::null(),
            WS_POPUP,
            x,
            y,
            50,
            50,
            None,
            None,
            None,
            None,
        )
    }
    .expect("a window")
    .0 as isize
}

fn move_to(h: isize, x: i32, y: i32) {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    };
    // SAFETY: our own window, moved on this thread.
    unsafe {
        SetWindowPos(
            super::super::fidelity::hwnd(h),
            None,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    }
    .expect("moved");
}

#[test]
fn only_a_cover_with_another_frame_or_a_style_that_is_not_opaque_may_uncover() {
    let region = Region {
        x: 0,
        y: 0,
        w: 100,
        h: 50,
    };
    let (mut tracker, _shared) = tracker(vec![], region);
    let (opaque, layered) = (opaque_popup(10, 10), parked(10, 10));
    let rect_of = |h| windows_set::window_rect(h).expect("a rectangle");
    let frame_of = |h| frame_bounds(h).unwrap_or_else(|| rect_of(h));
    tracker.cull = CullTrace {
        covers: vec![(opaque, frame_of(opaque)), (layered, frame_of(layered))],
        hidden: vec![region.rect()],
    };
    // A window that hid nothing never does.
    assert!(!tracker.may_uncover(77, rect_of(opaque)));
    // The cover is where it was, and opaque: no.
    assert!(!tracker.may_uncover(opaque, rect_of(opaque)));
    // It moved: yes.
    move_to(opaque, 30, 10);
    assert!(tracker.may_uncover(opaque, rect_of(opaque)));
    // A cover that is layered now hides nothing for sure, wherever it is.
    assert!(tracker.may_uncover(layered, rect_of(layered)));
    destroy(opaque);
    destroy(layered);
}

#[test]
fn a_window_in_a_move_size_loop_or_changing_zoom_is_not_a_cover() {
    let region = Region {
        x: 0,
        y: 0,
        w: 100,
        h: 50,
    };
    let (mut tracker, _shared) = tracker(vec![], region);
    assert!(!tracker.not_a_cover()(5));
    tracker.sizing.insert(5);
    assert!(tracker.not_a_cover()(5));
    tracker.sizing.clear();
    // Remembered as maximised, and not any more (handle 5 is gone: `IsZoomed` says no): a restore-down in flight.
    tracker.zoomed.insert(5);
    assert!(tracker.not_a_cover()(5));
}

#[test]
fn a_move_size_loop_of_a_cover_makes_a_new_list_at_its_start() {
    let region = Region {
        x: 0,
        y: 0,
        w: 100,
        h: 50,
    };
    let (mut tracker, shared) = tracker(vec![], region);
    let rebuilds = || shared.stats.rebuilds.load(Ordering::Relaxed);
    let start = rebuilds();
    // Nothing is culled: the loop of any window changes nothing in the list.
    send(&mut tracker, Kind::MoveSizeStart, 5);
    send(&mut tracker, Kind::MoveSizeEnd, 5);
    assert_eq!(rebuilds(), start);
    assert!(tracker.sizing.is_empty());
    // 5 hides a culled window: its loop shows what it hid before the first step.
    tracker.cull = CullTrace {
        covers: vec![(5, region.rect())],
        hidden: vec![region.rect()],
    };
    send(&mut tracker, Kind::MoveSizeStart, 6);
    assert_eq!(rebuilds(), start, "6 hid nothing");
    send(&mut tracker, Kind::MoveSizeStart, 5);
    assert_eq!(rebuilds(), start + 1);
    assert!(tracker.sizing.contains(&5));
    // A new list does not count it as a cover while the loop runs.
    assert!(tracker.not_a_cover()(5));
}
