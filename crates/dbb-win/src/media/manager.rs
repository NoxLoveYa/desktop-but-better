//! The worker's link to the system's session manager: asking for it, losing and asking again, and keeping the list of
//! tracked sessions equal to the manager's.

use std::time::Instant;

use windows::Media::Control::{
    CurrentSessionChangedEventArgs, GlobalSystemMediaTransportControlsSession as Gsmtc,
    GlobalSystemMediaTransportControlsSessionManager as Manager, SessionsChangedEventArgs,
};

use super::flight::{cancel_all, canceller, Finish};
use super::jobs::{on_complete, on_event, Job, Res};
use super::rebind::{pair, Known, Match};
use super::session::{identity, Tracked};
use super::state::{tidy, TEXT_MAX};
use super::worker::{retry_delay, Worker, RETRY_AFTER};

fn aumid_of(session: &Gsmtc) -> String {
    let raw = session
        .SourceAppUserModelId()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    tidy(&raw, TEXT_MAX)
}

impl Worker {
    /// Asks for the manager (async). Does nothing while it is there or being asked for; a request that has not answered
    /// after [`STALL`](super::flight::STALL) is cancelled and made again (this runs from `refresh` and the retry).
    pub(super) fn connect(&mut self) {
        if self.manager.is_some() {
            return;
        }
        let now = Instant::now();
        let Some(seq) = self.ask.begin(now) else {
            return;
        };
        cancel_all(&mut self.ask_ops);
        self.retry_at = None;
        self.last_ask = Some(now);
        let jobs = &self.jobs;
        let started = Manager::RequestAsync().and_then(|op| {
            let handle = canceller(&op);
            on_complete(&op, jobs, move |manager| Job::Manager { seq, manager })?;
            Ok(handle)
        });
        match started {
            Ok(handle) => self.ask_ops.extend(handle),
            Err(e) => {
                self.ask.finish(seq);
                self.request_failed(&e);
            }
        }
    }

    fn request_failed(&mut self, e: &windows::core::Error) {
        if !self.warned {
            self.warned = true;
            log::warn!("media: the media session manager is not available: {e}");
        }
        if self.auto_retry {
            let wait = retry_delay(self.failures);
            self.failures = self.failures.saturating_add(1);
            let after = self
                .last_ask
                .map_or(wait, |t| wait.saturating_sub(t.elapsed()));
            self.retry_at = Some(Instant::now() + after);
        }
    }

    /// The answer of `RequestAsync` number `seq`.
    pub(super) fn on_manager(&mut self, seq: u64, manager: Res<Manager>) {
        if self.ask.finish(seq) == Finish::Stale {
            return;
        }
        self.ask_ops.clear();
        let installed = manager.and_then(|m| {
            let sessions = m.SessionsChanged(&on_event::<Manager, SessionsChangedEventArgs>(
                &self.jobs,
                || Job::Sessions,
            ))?;
            let current = m.CurrentSessionChanged(&on_event::<
                Manager,
                CurrentSessionChangedEventArgs,
            >(&self.jobs, || Job::Current));
            match current {
                Ok(current) => Ok((m, sessions, current)),
                Err(e) => {
                    let _ = m.RemoveSessionsChanged(sessions);
                    Err(e)
                }
            }
        });
        match installed {
            Ok((m, sessions, current)) => {
                log::info!("media: session manager ready");
                self.manager = Some(m);
                self.manager_tokens = Some((sessions, current));
                self.warned = false;
                self.auto_retry = false;
                self.failures = 0;
                self.retry_at = None;
                self.sync_sessions();
            }
            Err(e) => self.request_failed(&e),
        }
    }

    /// The service went away: every object is dropped, the manager is asked for again in 5 s (and again at each failure,
    /// after a longer wait each time, up to 60 s).
    pub(super) fn lost(&mut self) {
        self.shutdown();
        self.system_current = None;
        self.auto_retry = true;
        self.failures = 0;
        let after = self.last_ask.map_or(std::time::Duration::ZERO, |t| {
            RETRY_AFTER.saturating_sub(t.elapsed())
        });
        self.retry_at = Some(Instant::now() + after);
    }

    /// The explorer restarted or the session unlocked.
    pub(super) fn refresh(&mut self) {
        if self.manager.is_none() {
            self.connect();
            return;
        }
        self.sync_sessions();
        for i in 0..self.sessions.len() {
            let id = self.sessions[i].id;
            let jobs = self.jobs.clone();
            let _ = jobs.send(Job::Playback(id));
            let _ = jobs.send(Job::Props(id));
        }
    }

    /// Makes `sessions` equal to the manager's list: a session is found again by its COM identity, else by its AUMID
    /// among the ones that went (the manager may hand out a new object for the same session; `rebind::pair`), else it is
    /// new.
    pub(super) fn sync_sessions(&mut self) {
        let Some(manager) = self.manager.clone() else {
            return;
        };
        let fresh: Vec<Gsmtc> = match manager.GetSessions() {
            Ok(list) => list.into_iter().collect(),
            Err(e) => return self.failed("GetSessions", &e),
        };
        let old = std::mem::take(&mut self.sessions);
        let matches = {
            let known: Vec<Known<'_>> = old
                .iter()
                .map(|t| Known {
                    id: t.id,
                    ident: t.ident,
                    aumid: &t.data.aumid,
                })
                .collect();
            let idents: Vec<usize> = fresh.iter().map(identity).collect();
            pair(&known, &idents, |i| aumid_of(&fresh[i]))
        };
        let mut old: Vec<Option<Tracked>> = old.into_iter().map(Some).collect();
        let slots: Vec<Option<Tracked>> = fresh
            .iter()
            .zip(matches)
            .map(|(session, found)| match found {
                Some(Match::Same(p)) => old[p].take(),
                Some(Match::Rebind(p)) => old[p].take().and_then(|t| self.rebind_one(t, session)),
                None => self.attach_new(session),
            })
            .collect();
        for mut gone in old.into_iter().flatten() {
            log::info!("media: session {} of {} ended", gone.id, gone.data.aumid);
            gone.detach();
        }
        self.sessions = slots.into_iter().flatten().collect();
        self.read_current();
        self.sync_timeline();
        self.rank_covers();
    }

    /// `t` continues as `session`, which is another object of the same session. `None`: it could not be bound, and the
    /// session is not followed.
    fn rebind_one(&mut self, mut t: Tracked, session: &Gsmtc) -> Option<Tracked> {
        if t.rebind(session.clone(), &self.jobs).is_err() {
            t.detach();
            return None;
        }
        // The new object may say something else than the old one did.
        let _ = self.jobs.send(Job::Playback(t.id));
        let _ = self.jobs.send(Job::Props(t.id));
        Some(t)
    }

    /// A session nobody tracked: follows it from now on.
    fn attach_new(&mut self, session: &Gsmtc) -> Option<Tracked> {
        let id = self.next_id;
        self.next_id += 1;
        match Tracked::attach(id, session.clone(), &self.jobs) {
            Ok(mut t) => {
                log::info!("media: session {id} of {}", t.data.aumid);
                if let Err(e) = t.read_playback() {
                    log::debug!("media: playback info of {}: {e}", t.data.aumid);
                }
                if let Err(e) = t.request_props(&self.jobs) {
                    log::debug!("media: properties of {}: {e}", t.data.aumid);
                }
                Some(t)
            }
            Err(e) => {
                log::debug!("media: cannot follow a session: {e}");
                None
            }
        }
    }

    /// `GetCurrentSession` as one of our ids.
    pub(super) fn read_current(&mut self) {
        let Some(manager) = &self.manager else { return };
        self.system_current = manager.GetCurrentSession().ok().and_then(|s| {
            let ident = identity(&s);
            let found = self
                .sessions
                .iter()
                .find(|t| ident != 0 && t.ident == ident);
            found
                .or_else(|| self.sessions.iter().find(|t| t.data.aumid == aumid_of(&s)))
                .map(|t| t.id)
        });
    }
}
