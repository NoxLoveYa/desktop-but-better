//! Which session the bar and the popover show (`docs/media-player.md` 3): the rule ([`ranked`], [`select`]), and the
//! [`Chooser`] that keeps the user's pick and the two graces (a shown session that left, a shown title that went empty).
//!
//! Pure: the sessions and the clock come in as arguments, so the rules are unit-tested without a worker.

use dbb_win::media::{Session, State, Status};

/// How long the last content stays after the shown session left the list or its title went empty (a one-shot timer).
pub const GRACE_MS: u64 = 1500;
/// Most "Other players" rows of the popover.
pub const MAX_OTHERS: usize = 4;

/// The user's pick of a session (a click on a row of "Other players"). `at` is `dbb_win::media::now_ms()` when it was
/// made, which is comparable with [`Session::playing_since`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pick {
    pub id: u64,
    pub at: u64,
}

/// A session that can be shown: not Closed, and not a Stopped or Opened session without a title.
pub fn is_candidate(s: &Session) -> bool {
    match s.status {
        Status::Closed => false,
        Status::Stopped | Status::Opened => !s.title.is_empty(),
        Status::Changing | Status::Playing | Status::Paused => true,
    }
}

/// The pick still holds: its session exists (and can be shown) and no other session started playing after the pick.
pub fn pick_holds(sessions: &[Session], pick: Pick) -> bool {
    sessions.iter().any(|s| s.id == pick.id && is_candidate(s))
        && !sessions
            .iter()
            .any(|s| s.id != pick.id && s.playing_since.is_some_and(|t| t > pick.at))
}

/// The ids of the candidates, best first: the pick (while it holds); the Playing sessions, the one that started most
/// recently first; the others by when they played last; GSMTC's current session; the rest in GSMTC's order.
pub fn ranked(sessions: &[Session], system_current: Option<u64>, pick: Option<Pick>) -> Vec<u64> {
    let mut list: Vec<(usize, &Session)> = sessions
        .iter()
        .enumerate()
        .filter(|(_, s)| is_candidate(s))
        .collect();
    list.sort_by_key(|(i, s)| {
        let (group, recency) = if s.status == Status::Playing {
            (0, s.playing_since.unwrap_or(0))
        } else if let Some(last) = s.last_played {
            (1, last)
        } else if system_current == Some(s.id) {
            (2, 0)
        } else {
            (3, 0)
        };
        (group, std::cmp::Reverse(recency), *i)
    });
    let mut ids: Vec<u64> = list.into_iter().map(|(_, s)| s.id).collect();
    if let Some(p) = pick.filter(|p| pick_holds(sessions, *p)) {
        ids.retain(|id| *id != p.id);
        ids.insert(0, p.id);
    }
    ids
}

/// The session to show: the first of [`ranked`].
#[cfg(test)]
pub fn select(
    sessions: &[Session],
    system_current: Option<u64>,
    pick: Option<Pick>,
) -> Option<u64> {
    ranked(sessions, system_current, pick).first().copied()
}

/// What the bar and the popover show of the shown session.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    /// The session as last read; its title is the held one while the title is empty inside its grace.
    pub session: Session,
    /// `false`: the session left the list and this is what it had (the grace); commands go nowhere.
    pub live: bool,
}

impl View {
    /// The title to draw: the session's, else the source app's name.
    pub fn display_title<'a>(&'a self, app_name: &'a str) -> &'a str {
        if self.session.title.is_empty() {
            app_name
        } else {
            &self.session.title
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Held {
    title: String,
    since: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct Shown {
    session: Session,
    /// When the session left (the grace of a vanished session started).
    gone_since: Option<u64>,
    /// The title kept while the real one is empty.
    held: Option<Held>,
}

/// What [`Chooser::update`] found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Step {
    /// What is shown differs from before (a field, the session, or the item appeared or went).
    pub changed: bool,
    /// Milliseconds until a grace ends: the caller arms its one-shot and calls `update` again then.
    pub wake_in: Option<u64>,
}

/// Keeps the user's pick and the shown session between two reads of the state.
#[derive(Debug, Default)]
pub struct Chooser {
    pick: Option<Pick>,
    shown: Option<Shown>,
}

impl Chooser {
    /// The user picked session `id` (stamped `at`). The next [`Chooser::update`] shows it while the pick holds.
    pub fn pick(&mut self, id: u64, at: u64) {
        self.pick = Some(Pick { id, at });
    }

    pub fn view(&self) -> Option<View> {
        self.shown.as_ref().map(|s| View {
            session: s.session.clone(),
            live: s.gone_since.is_none(),
        })
    }

    /// The id the worker should give the timeline and the large cover: the shown session while it is in the list.
    pub fn live_id(&self) -> Option<u64> {
        self.shown
            .as_ref()
            .filter(|s| s.gone_since.is_none())
            .map(|s| s.session.id)
    }

    /// The candidates for "Other players": everything but the shown session, best first, at most [`MAX_OTHERS`].
    pub fn others(&self, state: &State) -> Vec<Session> {
        let shown = self.live_id();
        ranked(&state.sessions, state.system_current, self.pick)
            .into_iter()
            .filter(|id| Some(*id) != shown)
            .filter_map(|id| state.session(id).cloned())
            .take(MAX_OTHERS)
            .collect()
    }

    /// Reads `state` at time `now` (milliseconds, the clock of `now_ms`): drops a pick that no longer holds, applies the
    /// rule and the graces.
    pub fn update(&mut self, state: &State, now: u64) -> Step {
        if self.pick.is_some_and(|p| !pick_holds(&state.sessions, p)) {
            self.pick = None;
        }
        let order = ranked(&state.sessions, state.system_current, self.pick);
        let before = self.view();
        let (next, wake_in) = next_shown(self.shown.as_ref(), state, &order, now);
        self.shown = next;
        Step {
            changed: self.view() != before,
            wake_in,
        }
    }
}

fn next_shown(
    old: Option<&Shown>,
    state: &State,
    order: &[u64],
    now: u64,
) -> (Option<Shown>, Option<u64>) {
    let chosen = order.first().and_then(|id| state.session(*id));
    let Some(old) = old else {
        return (chosen.map(|s| live(s, None, now).0), None);
    };
    let present = state
        .session(old.session.id)
        .filter(|s| old.gone_since.is_none() && is_candidate(s));
    if present.is_some() {
        // The normal case: the rule may pick another session, or the same one with other content.
        return match chosen {
            Some(s) => {
                let (shown, wake) = live(s, Some(old), now);
                (Some(shown), wake)
            }
            None => (None, None),
        };
    }
    // The shown session left (or can no longer be shown): a session of the same app that came back takes over at once.
    let same_app = order
        .iter()
        .filter_map(|id| state.session(*id))
        .find(|s| s.aumid == old.session.aumid);
    if let Some(s) = same_app {
        let (shown, wake) = live(s, None, now);
        return (Some(shown), wake);
    }
    let since = old.gone_since.unwrap_or(now);
    let age = now.saturating_sub(since);
    if age >= GRACE_MS {
        return (chosen.map(|s| live(s, None, now).0), None);
    }
    let kept = Shown {
        gone_since: Some(since),
        ..old.clone()
    };
    (Some(kept), Some(GRACE_MS - age))
}

/// `session` as the shown one. `prev`: what was shown before when it is this very session (for the empty-title grace).
/// The wake is the end of the title grace, when one runs.
fn live(session: &Session, prev: Option<&Shown>, now: u64) -> (Shown, Option<u64>) {
    let mut shown = Shown {
        session: session.clone(),
        gone_since: None,
        held: None,
    };
    let prev = prev.filter(|p| p.gone_since.is_none() && p.session.id == session.id);
    if !session.title.is_empty() {
        return (shown, None);
    }
    let held = prev.and_then(|p| match &p.held {
        Some(h) => Some(h.clone()),
        None if !p.session.title.is_empty() => Some(Held {
            title: p.session.title.clone(),
            since: now,
        }),
        None => None,
    });
    let Some(held) = held else {
        return (shown, None);
    };
    let age = now.saturating_sub(held.since);
    if age >= GRACE_MS {
        return (shown, None);
    }
    shown.session.title.clone_from(&held.title);
    shown.held = Some(held);
    (shown, Some(GRACE_MS - age))
}
