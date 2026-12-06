//! The media worker: one MTA thread that owns the manager and every session, blocks on its job channel, and publishes a
//! [`State`] after each batch of jobs. Nothing here waits on another process: every call that can take time is async and
//! comes back as a job.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use windows::{
    core::Error,
    Media::Control::GlobalSystemMediaTransportControlsSessionManager as Manager,
    Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
};

use super::cover::{needs_read, Want};
use super::jobs::{coalesce, Job};
use super::session::{filetime_now, Tracked};
use super::state::{Session, State, Status};

/// The service is asked for again at most this often after it went away.
pub(super) const RETRY_AFTER: Duration = Duration::from_secs(5);

pub(super) struct Worker {
    pub(super) jobs: Sender<Job>,
    pub(super) manager: Option<Manager>,
    /// `SessionsChanged` and `CurrentSessionChanged`.
    pub(super) manager_tokens: Option<(i64, i64)>,
    /// A `RequestAsync` is in flight.
    pub(super) asking: bool,
    /// The failure of the manager request was logged already (until one succeeds).
    pub(super) warned: bool,
    /// The service went away: ask again at `retry_at`, and again at each failure, until it answers.
    pub(super) auto_retry: bool,
    pub(super) last_ask: Option<Instant>,
    pub(super) retry_at: Option<Instant>,
    pub(super) sessions: Vec<Tracked>,
    pub(super) next_id: u64,
    pub(super) system_current: Option<u64>,
    timeline_wanted: bool,
    shown: Option<u64>,
    want: Want,
}

/// `true` for the errors that mean the media service (or the object's server) is gone.
pub(super) fn service_gone(hresult: i32) -> bool {
    matches!(
        hresult as u32,
        0x8001_0108 // RPC_E_DISCONNECTED
        | 0x8001_0007 // RPC_E_SERVER_DIED
        | 0x8001_0012 // RPC_E_SERVER_DIED_DNE
        | 0x8001_0114 // RPC_E_INVALID_OBJECT
        | 0x8007_06BA // RPC_S_SERVER_UNAVAILABLE
        | 0x8007_06BE // RPC_S_CALL_FAILED
        | 0x8007_06BF // RPC_S_CALL_FAILED_DNE
    )
}

impl Worker {
    pub(super) fn new(jobs: Sender<Job>) -> Self {
        Self {
            jobs,
            manager: None,
            manager_tokens: None,
            asking: false,
            warned: false,
            auto_retry: false,
            last_ask: None,
            retry_at: None,
            sessions: Vec::new(),
            next_id: 1,
            system_current: None,
            timeline_wanted: false,
            shown: None,
            want: Want::default(),
        }
    }

    /// What is published: the sessions that answered once and are not Closed, in GSMTC's order.
    pub(super) fn state(&self) -> State {
        let sessions: Vec<Session> = self
            .sessions
            .iter()
            .filter(|t| t.ready && t.data.status != Status::Closed)
            .map(|t| t.data.clone())
            .collect();
        let system_current = self
            .system_current
            .filter(|id| sessions.iter().any(|s| s.id == *id));
        State {
            available: self.manager.is_some(),
            sessions,
            system_current,
        }
    }

    /// The sizes this session's cover is wanted in: the large one only for the shown session.
    fn want_for(&self, id: u64) -> Want {
        Want {
            small: self.want.small,
            big: self.want.big.filter(|_| self.shown == Some(id)),
        }
    }

    /// A call failed: when it means the service is gone, drop everything and ask again later.
    pub(super) fn failed(&mut self, what: &str, e: &Error) {
        if service_gone(e.code().0) {
            log::info!("media: the media service went away ({what}): {e}; asking again");
            self.lost();
        } else {
            log::debug!("media: {what}: {e}");
        }
    }

    fn session_mut(&mut self, id: u64) -> Option<&mut Tracked> {
        self.sessions.iter_mut().find(|t| t.id == id)
    }

    /// Registers or removes the timeline event so that only the shown session has it, and only while it is wanted.
    pub(super) fn sync_timeline(&mut self) {
        let (wanted, shown) = (self.timeline_wanted, self.shown);
        for t in &mut self.sessions {
            let on = wanted && shown == Some(t.id);
            let was = t.timeline_events();
            t.set_timeline_events(on, &self.jobs);
            if on && !was {
                // Read when the popover opens: the time of the read is the session's own.
                t.read_timeline(filetime_now(), false);
            }
        }
    }

    /// The wanted cover sizes or the shown session changed: the large images of the others go, and a cover that lacks a
    /// wanted size is read again.
    fn reconsider_covers(&mut self) {
        for i in 0..self.sessions.len() {
            let id = self.sessions[i].id;
            let want = self.want_for(id);
            let t = &mut self.sessions[i];
            if let Some(cover) = t
                .data
                .cover
                .clone()
                .filter(|c| c.big.is_some() && want.big.is_none() && self.shown != Some(id))
            {
                t.data.cover = Some(std::sync::Arc::new(cover.without_big()));
            }
            if t.thumb.is_some() && needs_read(t.data.cover.as_deref(), want) {
                t.start_cover(want, &self.jobs);
            }
        }
    }

    /// Acts on one job. `false` ends the worker.
    pub(super) fn handle(&mut self, job: Job) -> bool {
        match job {
            Job::Stop => return false,
            Job::Sessions => self.sync_sessions(),
            Job::Current => self.read_current(),
            Job::Props(id) => {
                let jobs = self.jobs.clone();
                if let Some(Err(e)) = self.session_mut(id).map(|t| t.request_props(&jobs)) {
                    self.failed("properties", &e);
                }
            }
            Job::Playback(id) => self.read_playback(id),
            Job::Timeline { id, arrived } => {
                if let Some(t) = self.session_mut(id).filter(|t| t.timeline_events()) {
                    t.read_timeline(arrived, true);
                }
            }
            Job::Command { id, command } => {
                let jobs = self.jobs.clone();
                if let Some(Err(e)) = self.session_mut(id).map(|t| t.run(command, &jobs)) {
                    self.failed("command", &e);
                    self.resync(id);
                }
            }
            Job::TimelineWanted(on) => {
                self.timeline_wanted = on;
                self.sync_timeline();
            }
            Job::Shown(id) => {
                self.shown = id;
                self.sync_timeline();
                self.reconsider_covers();
            }
            Job::CoverPx { small, big } => {
                self.want = Want { small, big };
                self.reconsider_covers();
            }
            Job::Refresh => self.refresh(),
            Job::Manager(manager) => self.on_manager(manager),
            Job::PropsReady { read, props } => self.on_props(read.id, read.seq, props),
            Job::CommandDone { id, what, ok } => {
                if !ok {
                    log::debug!("media: {what} was refused or failed");
                    self.resync(id);
                }
            }
            cover => self.on_cover_job(cover),
        }
        true
    }

    fn read_playback(&mut self, id: u64) {
        if let Some(Err(e)) = self.session_mut(id).map(|t| t.read_playback()) {
            self.failed("playback info", &e);
        }
    }

    /// Reads everything of one session again (a command that failed: some players change state without an event).
    fn resync(&mut self, id: u64) {
        self.read_playback(id);
        let jobs = self.jobs.clone();
        let timeline = self.timeline_wanted && self.shown == Some(id);
        if let Some(t) = self.session_mut(id) {
            if let Err(e) = t.request_props(&jobs) {
                log::debug!("media: properties: {e}");
            }
            if timeline {
                t.read_timeline(filetime_now(), false);
            }
        }
    }

    fn on_props(
        &mut self,
        id: u64,
        seq: u64,
        props: super::jobs::Res<
            windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties,
        >,
    ) {
        let (want, jobs) = (self.want_for(id), self.jobs.clone());
        let Some(t) = self.session_mut(id).filter(|t| t.props_seq == seq) else {
            return;
        };
        t.ready = true;
        match props {
            Ok(p) => {
                t.apply_props(&p);
                t.start_cover(want, &jobs);
            }
            Err(e) => log::debug!("media: properties of {}: {e}", t.data.aumid),
        }
    }

    /// The steps of the cover chain.
    fn on_cover_job(&mut self, job: Job) {
        let jobs = self.jobs.clone();
        match job {
            Job::CoverStream { read, stream } => {
                if let Some(t) = self.session_mut(read.id) {
                    t.on_cover_stream(read, stream, &jobs);
                }
            }
            Job::CoverBytes {
                read,
                stream,
                reader,
                loaded,
            } => {
                let want = self.want_for(read.id);
                if let Some(t) = self.session_mut(read.id) {
                    t.on_cover_bytes(read, stream, reader, loaded, want, &jobs);
                }
            }
            Job::CoverDecoder {
                read,
                hash,
                decoder,
            } => {
                let want = self.want_for(read.id);
                if let Some(t) = self.session_mut(read.id) {
                    t.on_cover_decoder(read, hash, decoder, want, &jobs);
                }
            }
            Job::CoverPixels {
                read,
                hash,
                size,
                side,
                fitted,
                pixels,
            } => {
                if let Some(t) = self.session_mut(read.id) {
                    t.on_cover_pixels(read, hash, size, side, fitted, pixels);
                }
            }
            _ => {}
        }
    }

    /// Drops every registration and object.
    pub(super) fn shutdown(&mut self) {
        for t in &mut self.sessions {
            t.detach();
        }
        self.sessions.clear();
        if let (Some(m), Some((sessions, current))) =
            (self.manager.take(), self.manager_tokens.take())
        {
            // A failure leaves nothing to undo: the objects go away with this thread.
            let _ = m.RemoveSessionsChanged(sessions);
            let _ = m.RemoveCurrentSessionChanged(current);
        }
    }
}

/// The worker thread. `current` says whether this worker is still the one that publishes; `publish` stores the state,
/// notifies when it differs from the last one and says whether the worker goes on.
pub(super) fn run(
    queue: Receiver<Job>,
    jobs: Sender<Job>,
    current: impl Fn() -> bool,
    publish: impl Fn(State) -> bool,
) {
    // SAFETY: balanced by the `RoUninitialize` below when it succeeded.
    let ro = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
    let mut worker = Worker::new(jobs);
    worker.connect();
    while current() {
        let first = match worker.retry_at {
            // A failed or lost service: the one timer of the worker, armed only then.
            Some(at) => match queue.recv_timeout(at.saturating_duration_since(Instant::now())) {
                Ok(job) => job,
                Err(RecvTimeoutError::Timeout) => {
                    worker.connect();
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            },
            // Blocks until a handler or the UI sends a job: no timer, no polling.
            None => match queue.recv() {
                Ok(job) => job,
                Err(_) => break,
            },
        };
        let mut batch = vec![first];
        batch.extend(queue.try_iter());
        let mut go = true;
        for job in coalesce(batch) {
            if !worker.handle(job) {
                go = false;
                break;
            }
        }
        if !go || !publish(worker.state()) {
            break;
        }
    }
    worker.shutdown();
    if ro {
        // SAFETY: balances the successful `RoInitialize`; every WinRT object of the worker is gone.
        unsafe { RoUninitialize() };
    }
}

#[cfg(test)]
mod tests;
