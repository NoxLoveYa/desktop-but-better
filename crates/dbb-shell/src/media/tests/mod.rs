use super::*;
use crate::media::select::GRACE_MS;

mod select;
mod source;
mod timeline;

/// A session as the worker publishes it: no controls, no cover, never played.
pub(super) fn session(id: u64, status: Status, title: &str) -> Session {
    Session {
        id,
        aumid: format!("App{id}.exe"),
        title: title.to_string(),
        artist: String::new(),
        album: String::new(),
        status,
        controls: Controls::NONE,
        shuffle: None,
        repeat: None,
        rate: 1.0,
        playing_since: None,
        last_played: None,
        cover: None,
        timeline: None,
    }
}

pub(super) fn playing(id: u64, since: u64) -> Session {
    Session {
        playing_since: Some(since),
        ..session(id, Status::Playing, &format!("song {id}"))
    }
}

pub(super) fn paused(id: u64, last: u64) -> Session {
    Session {
        last_played: Some(last),
        ..session(id, Status::Paused, &format!("song {id}"))
    }
}

pub(super) fn state(sessions: Vec<Session>, system_current: Option<u64>) -> State {
    State {
        available: true,
        sessions,
        system_current,
    }
}

fn media() -> Media {
    Media {
        sources: Sources::new(|_| true),
        ..Media::default()
    }
}

#[test]
fn the_worker_is_told_the_shown_session_once_per_change() {
    let mut m = media();
    let s = state(vec![playing(1, 10)], None);
    let first = m.update(s.clone(), 100);
    assert!(first.update.changed);
    assert_eq!(first.shown, Some(Some(1)));
    let again = m.update(s, 200);
    assert!(!again.update.changed, "the same state changes nothing");
    assert_eq!(again.shown, None, "and the worker is not told again");
    let other = m.update(state(vec![playing(1, 10), playing(2, 50)], None), 300);
    assert!(other.update.changed);
    assert_eq!(other.shown, Some(Some(2)));
}

#[test]
fn a_change_of_the_running_apps_is_reported_once_by_the_next_update() {
    let mut m = media();
    let app = RunningApp {
        id: AppId::from_path("c:\\a.exe").unwrap(),
    };
    m.update(state(vec![], None), 0);
    m.set_apps(vec![app.clone()]);
    assert!(m.update(state(vec![], None), 10).update.changed);
    m.set_apps(vec![app]);
    assert!(
        !m.update(state(vec![], None), 20).update.changed,
        "the same apps change nothing"
    );
}

#[test]
fn a_session_that_left_is_not_shown_to_the_worker_but_stays_on_the_bar_for_the_grace() {
    let mut m = media();
    m.update(state(vec![playing(1, 10)], None), 100);
    let gone = m.update(state(vec![], None), 200);
    assert_eq!(gone.shown, Some(None), "no timeline or large cover for it");
    assert_eq!(gone.update.wake_in, Some(GRACE_MS as u32));
    assert!(gone.update.changed);
    assert!(m.chooser.view().is_some_and(|v| !v.live));
    let later = m.update(state(vec![], None), 200 + GRACE_MS);
    assert!(later.update.changed);
    assert!(m.chooser.view().is_none(), "the item goes");
}

#[test]
fn an_unavailable_service_shows_nothing_after_the_grace() {
    let mut m = media();
    m.update(state(vec![playing(1, 10)], None), 0);
    m.update(State::default(), 10);
    m.update(State::default(), 10 + GRACE_MS);
    assert!(m.chooser.view().is_none());
    assert!(m.others_of_state().is_empty());
}

#[test]
fn the_other_players_are_everything_but_the_shown_one() {
    let mut m = media();
    let s = state(vec![playing(1, 10), paused(2, 5), playing(3, 20)], None);
    m.update(s, 100);
    let ids: Vec<u64> = m.others_of_state().iter().map(|s| s.id).collect();
    assert_eq!(ids, [1, 2], "3 is shown; 1 plays, 2 played earlier");
}

#[test]
fn a_resolved_name_replaces_the_plain_one() {
    let mut m = media();
    m.update(state(vec![playing(1, 10)], None), 0);
    let before = m.sources.source("App1.exe");
    assert_eq!(before.name, "App1");
    m.sources
        .store("App1.exe".to_string(), Some("Spotify".to_string()));
    assert_eq!(m.sources.source("App1.exe").name, "Spotify");
}

#[test]
fn the_bar_and_the_popover_share_one_small_cover_and_neither_clobbers_the_others_part() {
    let ask = CoverAsk {
        bar: Some(20),
        popover: Some(28),
        big: Some(272),
    };
    assert_eq!(ask.small(), Some(28), "the larger of the two");
    assert_eq!(
        CoverAsk {
            bar: Some(30),
            ..ask
        }
        .small(),
        Some(30)
    );
    assert_eq!(
        CoverAsk {
            popover: None,
            ..ask
        }
        .small(),
        Some(20)
    );
    assert_eq!(
        CoverAsk::default().small(),
        None,
        "no box: no cover is read"
    );
    // The bar's call keeps what the popover asked for, and the popover's keeps the bar's box.
    set_cover_px(Some(28), Some(272));
    set_bar_cover_px(Some(40));
    assert_eq!(
        COVER_ASK.with(Cell::get),
        CoverAsk {
            bar: Some(40),
            popover: Some(28),
            big: Some(272)
        }
    );
    set_cover_px(Some(28), None);
    assert_eq!(
        COVER_ASK.with(Cell::get),
        CoverAsk {
            bar: Some(40),
            popover: Some(28),
            big: None
        }
    );
    set_bar_cover_px(None);
    assert_eq!(COVER_ASK.with(Cell::get).small(), Some(28));
}

#[test]
fn an_app_that_only_starts_is_found_by_the_identities_of_its_launch() {
    let id = AppId::from_path(r"c:\spotify\spotify.exe").unwrap();
    let starting = AppInfo {
        id: id.clone(),
        windows: Vec::new(),
        foreground: false,
        attention: false,
        starting: true,
    };
    set_apps(Vec::new(), vec![starting.clone()]);
    assert_eq!(app_in(&[id]), Some(starting));
    let other = AppId::from_path(r"c:\other.exe").unwrap();
    assert_eq!(app_in(&[other]), None);
    assert_eq!(app_in(&[]), None);
    // Not running (no `Source::running`): `app_of` knows nothing of it.
    assert_eq!(app_of(None), None);
}

impl Media {
    fn others_of_state(&self) -> Vec<Session> {
        self.chooser.others(&self.state)
    }
}
