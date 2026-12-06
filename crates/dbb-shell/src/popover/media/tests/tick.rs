use super::*;
use crate::media::timeline::tick_delay_ms;
use crate::popover::VK_ESCAPE;

/// The delay the model gives for the session shown, at `BASE`.
fn model_delay(m: &Media) -> Option<u32> {
    let s = m.snap.as_ref()?.session();
    tick_delay_ms(&s.timeline?, s.status, s.rate, BASE, m.layout.track.w)
}

#[test]
fn opening_a_playing_track_arms_the_one_shot_with_the_models_interval() {
    show(snap(session(1, Status::Playing), vec![]));
    let mut m = popover(96);
    let expect = model_delay(&m).expect("a playing track ticks");
    // 60 s exactly: one second to the next whole second, plus the 15 ms margin.
    assert_eq!(expect, 1015);
    assert_eq!(m.opened(), TimerRequest::Arm(expect));
}

#[test]
fn nothing_ticks_while_paused_stopped_or_without_a_length() {
    for edit in [
        |s: &mut Session| s.status = Status::Paused,
        |s: &mut Session| s.status = Status::Stopped,
        |s: &mut Session| s.timeline = None,
        |s: &mut Session| s.rate = 0.0,
        |s: &mut Session| {
            if let Some(t) = s.timeline.as_mut() {
                t.end = t.start;
            }
        },
    ] {
        let mut s = session(1, Status::Playing);
        edit(&mut s);
        show(snap(s, vec![]));
        let mut m = popover(96);
        assert_eq!(m.opened(), TimerRequest::Keep, "no timer was armed");
        assert_eq!(m.tick_delay(), None);
    }
}

#[test]
fn nothing_ticks_while_closed() {
    show(snap(session(1, Status::Playing), vec![]));
    let mut m = popover(96);
    assert_eq!(m.tick_delay(), None, "not opened yet");
    assert_eq!(m.timer(true), TimerRequest::Keep);
    m.opened();
    assert!(m.tick_delay().is_some());
    m.closed(CloseReason::Content);
    assert_eq!(m.tick_delay(), None);
    assert_eq!(m.timer(true), TimerRequest::Keep);
}

#[test]
fn a_tick_redraws_counts_and_arms_the_next_one_shot() {
    let mut m = opened(96);
    m.armed = true;
    set_clock(2000, BASE + SEC / 2 * 3);
    let r = m.event(Event::Timer);
    assert!(r.redraw && !r.close);
    assert_eq!(acts(), [Act::Tick]);
    // 61.5 s: half a second to the next whole second (+ 15 ms margin).
    assert_eq!(r.timer, TimerRequest::Arm(515));
    assert_eq!(
        m.shown_ticks().map(|(_, p)| p),
        Some(60 * SEC + SEC / 2 * 3),
        "the position follows the clock"
    );
}

#[test]
fn the_state_changing_to_paused_cancels_the_timer_and_playing_arms_it() {
    let mut m = opened(96);
    assert!(m.timer(true) != TimerRequest::Keep);
    show(snap(session(1, Status::Paused), vec![]));
    let r = m.external_changed();
    assert_eq!(r.timer, TimerRequest::Cancel);
    // Nothing is armed any more: the next unrelated event does not cancel again.
    let (x, y) = centre(&m, m.layout.cover);
    assert_eq!(m.event(Event::MouseMove { x, y }).timer, TimerRequest::Keep);
    show(snap(session(1, Status::Playing), vec![]));
    assert!(matches!(m.external_changed().timer, TimerRequest::Arm(_)));
}

#[test]
fn events_that_change_nothing_do_not_restart_the_timer() {
    let mut m = opened(96);
    m.timer(true);
    // Over the cover nothing lights; over a button the plate fades in and asks for its frames (`tests::buttons`).
    let (x, y) = centre(&m, m.layout.cover);
    assert_eq!(m.event(Event::MouseMove { x, y }).timer, TimerRequest::Keep);
}

#[test]
fn a_seek_drag_stops_the_tick_and_the_release_starts_it_again() {
    let mut m = opened(96);
    m.timer(true);
    let t = m.layout.track;
    let (x, y) = (m.glass.left + t.x + t.w / 2, m.glass.top + t.y);
    let down = press(&mut m, x, y);
    assert_eq!(
        down.timer,
        TimerRequest::Cancel,
        "no tick while the knob is held"
    );
    assert_eq!(m.tick_delay(), None);
    let up = release(&mut m, x, y);
    // The seek is pending: shown until the player answers; the tick runs again.
    assert!(matches!(up.timer, TimerRequest::Arm(_)));
    // A cancelled drag also starts it again.
    let mut m = opened(96);
    press(&mut m, x, y);
    assert_eq!(key(&mut m, VK_ESCAPE).timer, TimerRequest::Arm(1015));
}

#[test]
fn a_pending_seek_ends_after_two_seconds_even_when_paused() {
    show(snap(session(1, Status::Paused), vec![]));
    let mut m = opened(96);
    let t = m.layout.track;
    let (x, y) = (m.glass.left + t.x + t.w / 2, m.glass.top + t.y);
    press(&mut m, x, y);
    let up = release(&mut m, x, y);
    assert_eq!(acts(), [command(Command::Seek(100 * SEC))]);
    // Paused: the timer is for the end of the pending seek only.
    assert_eq!(up.timer, TimerRequest::Arm(2000));
    set_clock(1000 + 2000, BASE);
    let r = m.event(Event::Timer);
    assert!(r.redraw && m.pending.is_none());
    assert_eq!(r.timer, TimerRequest::Cancel);
    assert_eq!(m.shown_ticks().map(|(_, p)| p), Some(60 * SEC));
}

#[test]
fn the_players_answer_ends_a_pending_seek_at_once() {
    let mut m = opened(96);
    key(&mut m, crate::popover::VK_RIGHT);
    assert!(m.pending.is_some());
    let mut answer = session(1, Status::Playing);
    if let Some(t) = answer.timeline.as_mut() {
        (t.position, t.base_utc) = (65 * SEC, BASE + 1);
    }
    show(snap(answer, vec![]));
    m.external_changed();
    assert!(m.pending.is_none());
    assert_eq!(m.shown_ticks().map(|(_, p)| p), Some(65 * SEC));
}

#[test]
fn another_player_being_shown_ends_a_drag() {
    let mut m = opened(96);
    let t = m.layout.track;
    let (x, y) = (m.glass.left + t.x + 5, m.glass.top + t.y);
    press(&mut m, x, y);
    assert!(m.drag.is_some());
    show(snap(session(2, Status::Playing), vec![]));
    m.external_changed();
    assert!(m.drag.is_none());
}

#[test]
fn off_the_screen_the_timeline_the_cover_and_the_tick_stop_and_come_back_with_it() {
    let mut m = opened(96);
    assert_eq!(m.timer(true), TimerRequest::Arm(1015));
    assert_eq!(m.visibility(false), TimerRequest::Cancel, "the tick stops");
    assert_eq!(
        acts(),
        [Act::Timeline(false), Act::CoverPx(None), Act::Volume(None)]
    );
    assert_eq!(m.tick_delay(), None);
    assert_eq!(
        m.timer(true),
        TimerRequest::Keep,
        "nothing re-arms it hidden"
    );
    assert_eq!(m.visibility(false), TimerRequest::Keep, "once");
    assert!(acts().is_empty());
    // A change while hidden (a new track) does not start the tick.
    let mut next = session(1, Status::Playing);
    next.title = "Another".into();
    show(snap(next, vec![]));
    assert_eq!(m.external_changed().timer, TimerRequest::Keep);
    assert_eq!(m.visibility(true), TimerRequest::Arm(1015));
    assert_eq!(
        acts(),
        [
            Act::Timeline(true),
            Act::CoverPx(Some(m.cover_px())),
            Act::Volume(Some(snap_target(&m)))
        ]
    );
    assert_eq!(m.visibility(true), TimerRequest::Keep, "once");
}

#[test]
fn a_popover_opened_hidden_is_told_so_and_a_closed_one_ignores_visibility() {
    let mut m = playing_alone();
    assert_eq!(m.visibility(true), TimerRequest::Keep, "not open yet");
    assert_eq!(m.visibility(false), TimerRequest::Keep);
    assert!(acts().is_empty());
    // The host calls `opened`, then `visibility(false)` when the popup starts under a fullscreen app.
    assert!(matches!(m.opened(), TimerRequest::Arm(_)));
    assert_eq!(m.visibility(false), TimerRequest::Cancel);
    assert_eq!(
        acts(),
        [
            Act::Timeline(true),
            Act::CoverPx(Some(m.cover_px())),
            Act::Volume(Some(snap_target(&m))),
            Act::Timeline(false),
            Act::CoverPx(None),
            Act::Volume(None)
        ]
    );
}
