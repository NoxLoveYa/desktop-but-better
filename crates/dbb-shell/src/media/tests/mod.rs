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
    let first = m.update(s.clone(), vec![], 100);
    assert!(first.update.changed);
    assert_eq!(first.shown, Some(Some(1)));
    let again = m.update(s, vec![], 200);
    assert!(!again.update.changed, "the same state changes nothing");
    assert_eq!(again.shown, None, "and the worker is not told again");
    let other = m.update(
        state(vec![playing(1, 10), playing(2, 50)], None),
        vec![],
        300,
    );
    assert!(other.update.changed);
    assert_eq!(other.shown, Some(Some(2)));
}

#[test]
fn a_session_that_left_is_not_shown_to_the_worker_but_stays_on_the_bar_for_the_grace() {
    let mut m = media();
    m.update(state(vec![playing(1, 10)], None), vec![], 100);
    let gone = m.update(state(vec![], None), vec![], 200);
    assert_eq!(gone.shown, Some(None), "no timeline or large cover for it");
    assert_eq!(gone.update.wake_in, Some(GRACE_MS as u32));
    assert!(gone.update.changed);
    assert!(m.chooser.view().is_some_and(|v| !v.live));
    let later = m.update(state(vec![], None), vec![], 200 + GRACE_MS);
    assert!(later.update.changed);
    assert!(m.chooser.view().is_none(), "the item goes");
}

#[test]
fn an_unavailable_service_shows_nothing_after_the_grace() {
    let mut m = media();
    m.update(state(vec![playing(1, 10)], None), vec![], 0);
    m.update(State::default(), vec![], 10);
    m.update(State::default(), vec![], 10 + GRACE_MS);
    assert!(m.chooser.view().is_none());
    assert!(m.others_of_state().is_empty());
}

#[test]
fn the_other_players_are_everything_but_the_shown_one() {
    let mut m = media();
    let s = state(vec![playing(1, 10), paused(2, 5), playing(3, 20)], None);
    m.update(s, vec![], 100);
    let ids: Vec<u64> = m.others_of_state().iter().map(|s| s.id).collect();
    assert_eq!(ids, [1, 2], "3 is shown; 1 plays, 2 played earlier");
}

#[test]
fn a_resolved_name_replaces_the_plain_one() {
    let mut m = media();
    m.update(state(vec![playing(1, 10)], None), vec![], 0);
    let before = m.sources.source("App1.exe");
    assert_eq!(before.name, "App1");
    m.sources
        .store("App1.exe".to_string(), Some("Spotify".to_string()));
    assert_eq!(m.sources.source("App1.exe").name, "Spotify");
}

impl Media {
    fn others_of_state(&self) -> Vec<Session> {
        self.chooser.others(&self.state)
    }
}
