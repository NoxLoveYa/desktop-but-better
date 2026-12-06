use super::*;
use crate::media::select::{
    is_candidate, pick_holds, ranked, select as select_id, Chooser, Pick, GRACE_MS, MAX_OTHERS,
};

#[test]
fn the_session_that_started_playing_last_wins() {
    let s = [playing(1, 10), playing(2, 30), playing(3, 20)];
    assert_eq!(select_id(&s, None, None), Some(2));
    assert_eq!(
        select_id(&s, Some(1), None),
        Some(2),
        "over the system's choice"
    );
    assert_eq!(ranked(&s, None, None), [2, 3, 1]);
}

#[test]
fn a_playing_session_beats_one_that_paused_later() {
    let s = [paused(1, 500), playing(2, 10)];
    assert_eq!(select_id(&s, None, None), Some(2));
}

#[test]
fn with_nothing_playing_the_one_that_played_last_stays() {
    let s = [paused(1, 100), paused(2, 300), paused(3, 200)];
    assert_eq!(select_id(&s, Some(1), None), Some(2));
    assert_eq!(ranked(&s, None, None), [2, 3, 1]);
}

#[test]
fn a_session_that_played_beats_the_system_current_one_that_did_not() {
    let s = [session(1, Status::Paused, "tab"), paused(2, 5)];
    assert_eq!(select_id(&s, Some(1), None), Some(2));
}

#[test]
fn without_a_play_the_system_current_session_wins_else_the_first() {
    let s = [
        session(1, Status::Paused, "a"),
        session(2, Status::Paused, "b"),
        session(3, Status::Paused, "c"),
    ];
    assert_eq!(select_id(&s, Some(2), None), Some(2));
    assert_eq!(select_id(&s, None, None), Some(1), "GSMTC's order");
    assert_eq!(
        select_id(&s, Some(99), None),
        Some(1),
        "a current one that is not in the list"
    );
    assert_eq!(ranked(&s, Some(3), None), [3, 1, 2]);
}

#[test]
fn closed_and_titleless_stopped_sessions_are_not_candidates() {
    let closed = session(1, Status::Closed, "gone");
    let stopped_empty = session(2, Status::Stopped, "");
    let opened_empty = session(3, Status::Opened, "");
    let stopped = session(4, Status::Stopped, "an album");
    let opened = session(5, Status::Opened, "a tab");
    let changing = session(6, Status::Changing, "");
    let playing_empty = session(7, Status::Playing, "");
    assert!(!is_candidate(&closed));
    assert!(!is_candidate(&stopped_empty));
    assert!(!is_candidate(&opened_empty));
    assert!(is_candidate(&stopped));
    assert!(
        is_candidate(&opened),
        "a session that never played and has a title"
    );
    assert!(is_candidate(&changing));
    assert!(is_candidate(&playing_empty), "Chromium between two videos");
    let all = [closed, stopped_empty, opened_empty];
    assert_eq!(select_id(&all, Some(2), None), None);
    assert_eq!(select_id(&[], None, None), None);
}

#[test]
fn a_pick_wins_over_a_session_that_started_earlier() {
    let s = [playing(1, 10), paused(2, 5)];
    let pick = Some(Pick { id: 2, at: 50 });
    assert_eq!(select_id(&s, None, pick), Some(2));
    assert_eq!(ranked(&s, None, pick), [2, 1]);
}

#[test]
fn a_pick_is_cleared_by_a_session_that_started_playing_after_it() {
    let pick = Pick { id: 2, at: 50 };
    assert!(pick_holds(&[playing(1, 10), paused(2, 5)], pick));
    assert!(!pick_holds(&[playing(1, 60), paused(2, 5)], pick));
    assert!(
        pick_holds(&[paused(1, 70), paused(2, 5)], pick),
        "a session that only paused later never started after the pick"
    );
    let started_then_paused = Session {
        playing_since: Some(60),
        ..paused(1, 70)
    };
    assert!(!pick_holds(&[started_then_paused, paused(2, 5)], pick));
    assert!(!pick_holds(&[playing(1, 10)], pick), "its session is gone");
    assert!(
        !pick_holds(&[session(2, Status::Closed, "x")], pick),
        "or can not be shown"
    );
    assert!(
        pick_holds(&[playing(2, 40)], pick),
        "the picked session itself may play"
    );
}

#[test]
fn the_chooser_forgets_a_pick_for_good_once_it_stops_holding() {
    let mut c = Chooser::default();
    let both = state(vec![playing(1, 10), paused(2, 5)], None);
    c.pick(2, 50);
    c.update(&both, 100);
    assert_eq!(c.live_id(), Some(2));
    // Session 1 starts playing after the pick: the pick is cleared and 1 is shown.
    c.update(&state(vec![playing(1, 60), paused(2, 5)], None), 200);
    assert_eq!(c.live_id(), Some(1));
    // It pauses again: the pick does not come back.
    let calm = state(vec![paused(1, 80), paused(2, 5)], None);
    c.update(&calm, 300);
    assert_eq!(c.live_id(), Some(1), "1 played last");
}

#[test]
fn the_chooser_reports_a_change_once() {
    let mut c = Chooser::default();
    let s = state(vec![playing(1, 10)], None);
    let first = c.update(&s, 0);
    assert!(first.changed && first.wake_in.is_none());
    assert!(!c.update(&s, 5).changed);
    let mut next = playing(1, 10);
    next.title = "another".into();
    assert!(c.update(&state(vec![next], None), 6).changed);
    assert_eq!(c.view().map(|v| v.session.title), Some("another".into()));
}

#[test]
fn a_session_that_left_keeps_its_content_for_the_grace() {
    let mut c = Chooser::default();
    c.update(&state(vec![playing(1, 10), paused(2, 5)], None), 1_000);
    assert_eq!(c.live_id(), Some(1));
    let step = c.update(&state(vec![paused(2, 5)], None), 2_000);
    assert!(step.changed);
    assert_eq!(step.wake_in, Some(GRACE_MS));
    let view = c.view().unwrap();
    assert!(!view.live);
    assert_eq!(
        view.session.id, 1,
        "the last content, though 2 is a candidate"
    );
    assert_eq!(c.live_id(), None);
    let mid = c.update(&state(vec![paused(2, 5)], None), 2_000 + 500);
    assert!(!mid.changed);
    assert_eq!(mid.wake_in, Some(GRACE_MS - 500));
    let end = c.update(&state(vec![paused(2, 5)], None), 2_000 + GRACE_MS);
    assert!(end.changed && end.wake_in.is_none());
    assert_eq!(c.live_id(), Some(2), "the rule picks again");
}

#[test]
fn a_session_of_the_same_app_that_comes_back_is_seamless() {
    let mut c = Chooser::default();
    c.update(&state(vec![playing(1, 10)], None), 0);
    // A browser tab navigated: its session is made again under a new id of the same AUMID.
    let back = Session {
        aumid: "App1.exe".into(),
        ..playing(7, 20)
    };
    let step = c.update(&state(vec![back], None), 400);
    let view = c.view().unwrap();
    assert!(view.live);
    assert_eq!(view.session.id, 7);
    assert!(step.wake_in.is_none());
    // Also when it comes back inside the grace after one read without it.
    let mut c = Chooser::default();
    c.update(&state(vec![playing(1, 10)], None), 0);
    c.update(&state(vec![], None), 100);
    let other_app = Session {
        aumid: "Other.exe".into(),
        ..playing(8, 30)
    };
    c.update(&state(vec![other_app.clone()], None), 200);
    assert!(!c.view().unwrap().live, "another app waits for the grace");
    let back = Session {
        aumid: "App1.exe".into(),
        ..playing(9, 40)
    };
    c.update(&state(vec![other_app, back], None), 300);
    assert_eq!(c.live_id(), Some(9));
}

#[test]
fn with_no_candidate_left_the_item_goes_after_the_grace() {
    let mut c = Chooser::default();
    c.update(&state(vec![playing(1, 10)], None), 0);
    c.update(&state(vec![], None), 10);
    assert!(c.view().is_some());
    c.update(&state(vec![], None), 10 + GRACE_MS);
    assert!(c.view().is_none());
}

#[test]
fn a_shown_session_that_can_no_longer_be_shown_gets_the_grace_too() {
    let mut c = Chooser::default();
    c.update(&state(vec![paused(1, 5)], None), 0);
    let stopped = Session {
        title: String::new(),
        status: Status::Stopped,
        ..paused(1, 5)
    };
    let step = c.update(&state(vec![stopped], None), 100);
    assert_eq!(step.wake_in, Some(GRACE_MS));
    assert!(!c.view().unwrap().live);
}

#[test]
fn an_empty_title_keeps_the_previous_one_for_the_grace() {
    let mut c = Chooser::default();
    c.update(&state(vec![playing(1, 10)], None), 0);
    let mut blank = playing(1, 10);
    blank.title.clear();
    let s = state(vec![blank], None);
    let step = c.update(&s, 1_000);
    assert_eq!(c.view().unwrap().session.title, "song 1");
    assert_eq!(step.wake_in, Some(GRACE_MS));
    assert!(!step.changed, "nothing is different yet");
    let mid = c.update(&s, 1_000 + 700);
    assert_eq!(c.view().unwrap().session.title, "song 1");
    assert_eq!(mid.wake_in, Some(GRACE_MS - 700));
    let end = c.update(&s, 1_000 + GRACE_MS);
    assert!(end.changed && end.wake_in.is_none());
    let view = c.view().unwrap();
    assert_eq!(view.session.title, "");
    assert_eq!(view.display_title("Spotify"), "Spotify");
    // It does not start again by itself.
    assert!(!c.update(&s, 1_000 + GRACE_MS + 50).changed);
    // A new title ends it at once.
    let back = state(vec![playing(1, 10)], None);
    c.update(&back, 5_000);
    assert_eq!(c.view().unwrap().display_title("Spotify"), "song 1");
}

#[test]
fn a_session_that_shows_with_no_title_has_nothing_to_keep() {
    let mut c = Chooser::default();
    let mut blank = playing(1, 10);
    blank.title.clear();
    let step = c.update(&state(vec![blank], None), 0);
    assert_eq!(step.wake_in, None);
    assert_eq!(c.view().unwrap().display_title("Firefox"), "Firefox");
}

#[test]
fn the_other_players_are_ranked_and_limited() {
    let mut c = Chooser::default();
    let mut all: Vec<Session> = (1..=7).map(|i| playing(i, i * 10)).collect();
    all.push(Session {
        status: Status::Closed,
        ..playing(8, 999)
    });
    let s = state(all, None);
    c.update(&s, 0);
    assert_eq!(c.live_id(), Some(7));
    let ids: Vec<u64> = c.others(&s).iter().map(|s| s.id).collect();
    assert_eq!(ids, [6, 5, 4, 3]);
    assert_eq!(ids.len(), MAX_OTHERS);
}
