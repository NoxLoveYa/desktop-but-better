use super::geometry::{frame_delay_for, pinned_blur};
use super::throttle::{Go, Throttle};
use super::*;
use crate::glass_window::mode::Phase;
use dbb_glass::RectF;

mod geometry;
mod hold;
mod scheme_hold;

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
