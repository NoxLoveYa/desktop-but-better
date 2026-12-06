//! The session size policy and parking (`refraction::hold`): a margin change is not a new session.

use super::*;
use crate::glass_window::refraction::geometry::grow_for;
use crate::glass_window::refraction::hold::{
    bucket_grow, choose_grow, parked_fits, should_park, Grow, Parked, GROW_BUCKET, PARK_FOR,
    SHRINK_AFTER,
};
use dbb_win::backdrop::Region;

const BAR: [u32; 2] = [1920, 40];

/// Feeds `needs` one by one; returns the growth after each and the number of times it changed (new sessions).
fn run(start: u32, needs: &[u32], t0: Instant) -> (Vec<u32>, u32) {
    let (mut held, mut smaller, mut sessions) = (start, None, 0);
    let mut seen = Vec::new();
    for (i, &needed) in needs.iter().enumerate() {
        let now = t0 + Duration::from_millis(250 * i as u64);
        let Grow { grow, smaller: s } = choose_grow(held, needed, BAR, smaller, now);
        sessions += u32::from(grow != held);
        (held, smaller) = (grow, s);
        seen.push(held);
    }
    (seen, sessions)
}

#[test]
fn the_growth_a_session_starts_with_is_a_bucket() {
    assert_eq!(bucket_grow(0), 0);
    assert_eq!(bucket_grow(1), GROW_BUCKET);
    assert_eq!(bucket_grow(GROW_BUCKET), GROW_BUCKET);
    assert_eq!(bucket_grow(GROW_BUCKET + 1), 2 * GROW_BUCKET);
}

#[test]
fn blur_changes_up_and_down_make_at_most_one_new_session() {
    let t0 = Instant::now();
    // A slider dragged up and down: the need moves inside one bucket, then past it once, then back and forth below.
    let needs = [20, 24, 30, 36, 28, 22, 40, 33, 25, 40, 30, 21, 40];
    let (grows, sessions) = run(bucket_grow(needs[0]), &needs, t0);
    assert!(sessions <= 1, "{sessions} new sessions: {grows:?}");
    for (g, n) in grows.iter().zip(needs) {
        assert!(*g >= n, "the session covers the need: {g} for {n}");
    }
}

#[test]
fn a_need_that_only_falls_never_restarts() {
    let t0 = Instant::now();
    let (grows, sessions) = run(128, &[100, 80, 60, 40, 33, 20], t0);
    assert_eq!(sessions, 0, "{grows:?}");
}

#[test]
fn a_growth_past_the_session_restarts_with_room_for_the_next_steps() {
    let t0 = Instant::now();
    let c = choose_grow(32, 33, BAR, None, t0);
    assert!(c.grow > 33 && c.grow.is_multiple_of(GROW_BUCKET), "{c:?}");
    assert_eq!(c.smaller, None);
    // A slider dragged upward crosses few sessions: each growth leaves half as much again.
    let needs: Vec<u32> = (1..=96).collect();
    let (_, sessions) = run(bucket_grow(1), &needs, t0);
    assert!(sessions <= 4, "{sessions} sessions for a drag from 1 to 96");
    // Exactly the session: no restart.
    assert_eq!(choose_grow(32, 32, BAR, None, t0).grow, 32);
}

#[test]
fn a_large_shrink_restarts_only_after_it_has_been_the_same_for_a_while() {
    let t0 = Instant::now();
    let after = |d: Duration| t0 + d;
    // 192 px of growth against a need of 10: far below half the area.
    let first = choose_grow(192, 10, BAR, None, t0);
    assert_eq!(first.grow, 192, "not at once");
    let pending = first.smaller.expect("a shrink is pending");
    assert_eq!(pending.due_at(), after(SHRINK_AFTER));
    let early = choose_grow(192, 10, BAR, first.smaller, after(SHRINK_AFTER / 2));
    assert_eq!((early.grow, early.smaller), (192, first.smaller));
    // Still the same need (inside its bucket) when the time is up: the session shrinks to its bucket.
    let done = choose_grow(192, 12, BAR, first.smaller, after(SHRINK_AFTER));
    assert_eq!((done.grow, done.smaller), (bucket_grow(12), None));
}

#[test]
fn a_need_that_moves_again_starts_the_wait_over() {
    let t0 = Instant::now();
    let first = choose_grow(192, 10, BAR, None, t0);
    let later = t0 + SHRINK_AFTER;
    // Another bucket: the wait is not over; it runs again from now.
    let moved = choose_grow(192, 40, BAR, first.smaller, later);
    assert_eq!(moved.grow, 192);
    assert_eq!(moved.smaller.map(|s| s.since), Some(later));
    // A need that comes back to near the session drops the pending shrink.
    assert_eq!(
        choose_grow(192, 150, BAR, moved.smaller, later).smaller,
        None
    );
}

#[test]
fn a_moderate_shrink_never_restarts() {
    let t0 = Instant::now();
    // 64 against 32: the area is more than half of it, a session is not worth that.
    let c = choose_grow(64, 20, BAR, None, t0);
    assert_eq!((c.grow, c.smaller), (64, None));
    let c = choose_grow(64, 20, BAR, None, t0 + Duration::from_secs(3600));
    assert_eq!(c.grow, 64);
}

#[test]
fn real_blur_and_appearance_changes_fit_the_session_made_for_the_biggest() {
    let t0 = Instant::now();
    let p = piece(300.0, 60.0, None);
    let look = |blur: f32, appearance: f32| Look {
        blur,
        appearance,
        ..Look::default()
    };
    let need = |l: &Look| grow_for(l, std::slice::from_ref(&p), 96);
    let big = look(1.0, 1.0);
    let steps = [
        look(0.2, 0.0),
        look(0.6, 0.5),
        look(0.0, 1.0),
        look(0.9, 0.2),
    ];
    let needs: Vec<u32> = steps.iter().map(need).collect();
    let (grows, sessions) = run(bucket_grow(need(&big)), &needs, t0);
    assert_eq!(sessions, 0, "{grows:?} for {needs:?}");
}

// parking

#[test]
fn only_a_bar_that_left_refraction_parks_its_source() {
    assert!(
        should_park(false, false, true),
        "glass.mode left refraction"
    );
    assert!(
        !should_park(true, false, true),
        "a failure or no glass: for real"
    );
    assert!(
        !should_park(false, true, true),
        "a popup is pooled by its host"
    );
    assert!(
        !should_park(false, false, false),
        "no source: nothing to keep"
    );
}

fn monitor(handle: isize) -> MonitorInfo {
    MonitorInfo {
        handle,
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
        refresh_hz: 60,
    }
}

#[test]
fn a_parked_source_serves_the_same_monitor_only() {
    assert!(parked_fits(monitor(1), Some(monitor(1))));
    assert!(!parked_fits(monitor(1), Some(monitor(2))));
    assert!(!parked_fits(monitor(1), None));
}

fn parked_at(since: Instant) -> Parked {
    Parked {
        source: ThumbnailMirror::new(),
        monitor: monitor(1),
        region: Region {
            x: 0,
            y: 0,
            w: 100,
            h: 50,
        },
        grow: 32,
        since,
    }
}

#[test]
fn a_parked_source_waits_a_minute_then_ends_and_the_timer_knows() {
    let t0 = Instant::now();
    let mut r = Refraction::default();
    assert_eq!(r.deadline(), None);
    r.parked = Some(parked_at(t0));
    assert_eq!(r.deadline(), Some(t0 + PARK_FOR), "the one timer covers it");
    let p = r.parked.as_ref().unwrap();
    assert!(
        !p.due(t0 + PARK_FOR - Duration::from_secs(1)),
        "back within the minute: resumes"
    );
    assert!(p.due(t0 + PARK_FOR), "after it: stops for real");
    r.parked = None;
    assert_eq!(r.deadline(), None, "nothing parked, nothing waits");
}

#[test]
fn a_pending_shrink_arms_the_timer_only_for_a_source_that_is_looked_at() {
    let t0 = Instant::now();
    let mut r = Refraction {
        smaller: choose_grow(192, 10, BAR, None, t0).smaller,
        ..Refraction::default()
    };
    assert_eq!(r.deadline(), None, "no source: nothing to shrink");
    r.source = Some(ThumbnailMirror::new());
    r.region = Some(Region {
        x: 0,
        y: 0,
        w: 100,
        h: 50,
    });
    assert_eq!(r.deadline(), Some(t0 + SHRINK_AFTER), "a running source");
    let mut inputs = Inputs {
        setting: true,
        has_glass: true,
        env_ok: true,
        fullscreen: false,
        ready: true,
    };
    r.machine.set_inputs(inputs, t0);
    r.machine.first_frame();
    inputs.fullscreen = true;
    r.machine.set_inputs(inputs, t0);
    assert_eq!(r.phase(), Phase::Paused);
    assert_eq!(r.shrink_deadline(), None, "a paused source is not followed");
}
