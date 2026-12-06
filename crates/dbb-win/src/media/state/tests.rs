use super::*;
use crate::media::cover::Image;

fn session(id: u64, status: Status) -> Session {
    let mut s = Session::new(id, "Spotify.exe".into());
    s.title = "Song".into();
    s.status = status;
    s
}

fn state_of(sessions: Vec<Session>) -> State {
    State {
        available: true,
        sessions,
        system_current: None,
    }
}

fn cover(hash: u64, small: u32) -> Arc<Cover> {
    Arc::new(Cover {
        hash,
        source: (small, small),
        small: Some(Image {
            size: small,
            width: small,
            height: small,
            rgba: vec![0; 4].into(),
        }),
        big: None,
    })
}

#[test]
fn a_repeated_state_does_not_notify_and_a_change_does() {
    let mut slot = State::default();
    let first = state_of(vec![session(1, Status::Playing)]);
    assert!(
        replace_if_changed(&mut slot, first.clone()),
        "the first state differs from the empty one"
    );
    assert!(
        !replace_if_changed(&mut slot, first.clone()),
        "the same state is not news"
    );
    let mut paused = first.clone();
    paused.sessions[0].status = Status::Paused;
    assert!(replace_if_changed(&mut slot, paused.clone()));
    let mut titled = paused.clone();
    titled.sessions[0].title = "Other".into();
    assert!(replace_if_changed(&mut slot, titled.clone()));
    let mut current = titled.clone();
    current.system_current = Some(1);
    assert!(replace_if_changed(&mut slot, current));
    let mut gone = titled;
    gone.sessions.clear();
    assert!(
        replace_if_changed(&mut slot, gone),
        "a session that left is a change"
    );
    assert!(
        replace_if_changed(&mut slot, State::default()),
        "so is the manager going away"
    );
}

#[test]
fn the_same_cover_read_again_is_not_a_change_but_a_new_picture_or_size_is() {
    let mut slot = state_of(vec![Session {
        cover: Some(cover(7, 40)),
        ..session(1, Status::Playing)
    }]);
    let again = state_of(vec![Session {
        cover: Some(cover(7, 40)),
        ..session(1, Status::Playing)
    }]);
    assert!(
        !replace_if_changed(&mut slot, again),
        "another Arc of the same picture"
    );
    let other = state_of(vec![Session {
        cover: Some(cover(8, 40)),
        ..session(1, Status::Playing)
    }]);
    assert!(replace_if_changed(&mut slot, other));
    let bigger = state_of(vec![Session {
        cover: Some(cover(8, 56)),
        ..session(1, Status::Playing)
    }]);
    assert!(
        replace_if_changed(&mut slot, bigger),
        "the bar moved to a bigger DPI"
    );
    let none = state_of(vec![session(1, Status::Playing)]);
    assert!(replace_if_changed(&mut slot, none), "the cover went");
}

#[test]
fn a_timeline_change_is_a_change() {
    let t = Timeline {
        start: 0,
        end: 100,
        position: 10,
        min_seek: 0,
        max_seek: 100,
        base_utc: 5,
    };
    let mut slot = state_of(vec![Session {
        timeline: Some(t),
        ..session(1, Status::Playing)
    }]);
    let same = slot.clone();
    assert!(!replace_if_changed(&mut slot, same));
    let moved = state_of(vec![Session {
        timeline: Some(Timeline { position: 20, ..t }),
        ..session(1, Status::Playing)
    }]);
    assert!(replace_if_changed(&mut slot, moved), "a seek");
}

#[test]
fn play_pause_uses_the_toggle_when_enabled_else_pause_while_playing_and_play_otherwise() {
    let with_toggle = Controls::PLAY | Controls::PAUSE | Controls::TOGGLE;
    for status in [Status::Playing, Status::Paused, Status::Stopped] {
        assert_eq!(play_pause_call(with_toggle, status), PlayPause::Toggle);
    }
    let plain = Controls::PLAY | Controls::PAUSE;
    assert_eq!(play_pause_call(plain, Status::Playing), PlayPause::Pause);
    assert_eq!(play_pause_call(plain, Status::Paused), PlayPause::Play);
    assert_eq!(play_pause_call(plain, Status::Stopped), PlayPause::Play);
    assert_eq!(
        play_pause_call(Controls::NONE, Status::Changing),
        PlayPause::Play
    );
}

#[test]
fn repeat_cycles_none_list_track_none() {
    assert_eq!(Repeat::None.next(), Repeat::List);
    assert_eq!(Repeat::List.next(), Repeat::Track);
    assert_eq!(Repeat::Track.next(), Repeat::None);
}

#[test]
fn controls_are_a_bit_set() {
    let c = Controls::PLAY | Controls::NEXT;
    assert!(c.contains(Controls::PLAY) && c.contains(Controls::NEXT) && c.contains(Controls::NONE));
    assert!(!c.contains(Controls::PREVIOUS) && !c.contains(Controls::PLAY | Controls::PREVIOUS));
}

#[test]
fn a_seek_is_clamped_to_the_seek_range() {
    let t = Timeline {
        start: 0,
        end: 1000,
        position: 0,
        min_seek: 100,
        max_seek: 900,
        base_utc: 0,
    };
    assert_eq!(
        (t.clamp_seek(-5), t.clamp_seek(500), t.clamp_seek(5000)),
        (100, 500, 900)
    );
    // An empty or reversed range gives the minimum and never panics.
    let empty = Timeline {
        min_seek: 300,
        max_seek: 200,
        ..t
    };
    assert_eq!(
        (
            empty.clamp_seek(0),
            empty.clamp_seek(250),
            empty.clamp_seek(9999)
        ),
        (300, 300, 300)
    );
}

#[test]
fn text_from_other_processes_is_made_safe() {
    assert_eq!(tidy("  Song \t\n title\u{0}  ", 512), "Song title");
    assert_eq!(
        tidy("a\u{7}b", 512),
        "a b",
        "a control character is a blank"
    );
    assert_eq!(tidy("", 512), "");
    assert_eq!(tidy(" \n ", 512), "");
    assert_eq!(tidy("abcdef", 4), "abcd");
    assert_eq!(
        tidy("ab cd ef", 4),
        "ab c",
        "the cap counts the blanks kept"
    );
    assert_eq!(
        tidy("ab  cd", 3),
        "ab",
        "a blank at the cap is not kept alone"
    );
    assert_eq!(tidy(&"é".repeat(600), TEXT_MAX).chars().count(), TEXT_MAX);
}

#[test]
fn the_clock_never_gives_a_value_twice() {
    let last = AtomicU64::new(0);
    assert_eq!(strictly_after(&last, 5), 5);
    assert_eq!(strictly_after(&last, 5), 6, "the same millisecond again");
    assert_eq!(strictly_after(&last, 3), 7, "a clock that went back");
    assert_eq!(strictly_after(&last, 100), 100);
    let (a, b, c) = (now_ms(), now_ms(), now_ms());
    assert!(a < b && b < c);
}

#[test]
fn playing_and_last_played_are_stamped_on_the_transitions_only() {
    let mut s = Session::new(1, String::new());
    let mut t = 0;
    let mut stamp = || {
        t += 10;
        t
    };
    track_status(&mut s, Status::Paused, &mut stamp);
    assert_eq!(
        (s.playing_since, s.last_played),
        (None, None),
        "never played"
    );
    track_status(&mut s, Status::Playing, &mut stamp);
    assert_eq!((s.playing_since, s.last_played), (Some(10), None));
    track_status(&mut s, Status::Playing, &mut stamp);
    assert_eq!(s.playing_since, Some(10), "a repeat keeps the first stamp");
    track_status(&mut s, Status::Paused, &mut stamp);
    assert_eq!((s.playing_since, s.last_played), (Some(10), Some(20)));
    track_status(&mut s, Status::Changing, &mut stamp);
    assert_eq!(
        s.last_played,
        Some(20),
        "paused to changing is not a transition out of Playing"
    );
    track_status(&mut s, Status::Playing, &mut stamp);
    assert_eq!(s.playing_since, Some(30));
    track_status(&mut s, Status::Closed, &mut stamp);
    assert_eq!((s.status, s.last_played), (Status::Closed, Some(40)));
}

#[test]
fn the_base_time_of_a_timeline_read() {
    let sec = 10_000_000;
    let arrived = 100 * sec;
    // Opening the popover: the session's own time is used as it is.
    assert_eq!(base_time(0, arrived, false), 0);
    assert_eq!(
        base_time(arrived - 50 * sec, arrived, false),
        arrived - 50 * sec
    );
    // A change event: a fresh time stands.
    assert_eq!(base_time(arrived - sec, arrived, true), arrived - sec);
    assert_eq!(
        base_time(arrived - 2 * sec, arrived, true),
        arrived - 2 * sec,
        "2 s old is the limit"
    );
    // A time that is stale, 0 or in the future is replaced by the arrival.
    assert_eq!(base_time(arrived - 2 * sec - 1, arrived, true), arrived);
    assert_eq!(base_time(0, arrived, true), arrived);
    assert_eq!(base_time(arrived + 1, arrived, true), arrived);
}

#[test]
fn raw_statuses_map_and_unknown_ones_are_closed() {
    let all: Vec<_> = (0..6).map(Status::from_raw).collect();
    assert_eq!(
        all,
        [
            Status::Closed,
            Status::Opened,
            Status::Changing,
            Status::Stopped,
            Status::Playing,
            Status::Paused
        ]
    );
    assert_eq!(
        (Status::from_raw(-1), Status::from_raw(99)),
        (Status::Closed, Status::Closed)
    );
}
