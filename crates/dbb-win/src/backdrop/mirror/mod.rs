//! [`ThumbnailMirror`], the live backdrop source: the DWM-thumbnail mirror (M2 in
//! `docs/live-backdrop.md`).
//!
//! A window of ours sits directly under the glass, covers the region (glass + draw margin + blur
//! reach), is filled by DWM with one thumbnail per window behind the region
//! ([`ThumbTracker`], kept in z-order by WinEvents) and is captured alone with `CreateForWindow`
//! ([`WindowFeed`]). The glass is above the mirror, so it is never in the mirror's pixels: no
//! feedback, no display affinity.
//!
//! This file owns the source's life: the window ([`mirror_window`](super::mirror_window) makes it)
//! in its place in the z-order and hidden as [`HideMode`] says, the tracker thread and the capture
//! session.
//!
//! # The UI thread never waits
//!
//! Only the mirror window is made on the UI thread (it is the thread that pumps its messages). Everything slow
//! about a start runs on a short-lived worker thread (a *job*): the two `DwmFlush`es, the tracker thread and its
//! first window list, the capture device, the shared ring, the capture item and session. The same job restarts the
//! capture session after a resume or a change of size. The worker calls the owner's [`Wake`] when it is done and the
//! owner adopts the result with [`ThumbnailMirror::poll_start`]. A command to the tracker (a new region, pause,
//! resume) is posted and not waited for; a job that needs the tracker to have finished one waits itself.
//!
//! # The capture session survives a fullscreen app
//!
//! Every `CreateCaptureSession` + `StartCapture` leaves about 0.56 MB of non-local GPU memory behind inside Windows
//! (measured with a bare frame pool and session: nothing gives it back; a `Recreate` of the pool for another size
//! leaves as much, so a new size gets a new session), and a fullscreen app that comes and goes would pay it every
//! time. The [`WindowFeed`] therefore stays while the mirror is suspended, parked:
//!
//! * **Suspend**: the feed stops handling frames, the tracker drops its thumbnails and its WinEvent hooks go (nothing
//!   wakes the hook thread), and the mirror window shrinks to one pixel. An empty window produces no frame: nothing
//!   wakes anyone.
//! * **Resume**: the hooks are on again and the tracker lays the thumbnails out (they are clipped by the one pixel
//!   window, so nothing shows yet); a *settle job* waits for it and one `DwmFlush`; then the UI thread lets the feed
//!   handle frames again and gives the window its size back. That change of size is what makes the next frame (a
//!   frame pool delivers nothing while its window does not change), so the first frame after a resume always comes,
//!   also over an empty desktop.
//! * **A new size of the region** needs a new session (the pool's buffers and the ring's slots have the size of the
//!   region): the old one ends and a job makes the next, as at the start; the capture device and the ring come along
//!   ([`FeedKeep`]).
//!
//! A state that changed while a job ran (suspended again, resized) is settled when the job is adopted.
use std::{
    sync::{atomic::AtomicBool, mpsc, Arc},
    time::Duration,
};

use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{SetWindowPos, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE},
};

use super::{
    error::Result,
    feed::{FeedKeep, Steps, WindowFeed},
    fidelity::hwnd as hwnd_of,
    geometry::Region,
    options::MirrorOptions,
    share::{GpuHandles, RingStats},
    source::{HideMode, SourceCounters, Wake},
    tap::FrameTap,
    tracker::{Command, TrackerShared, TrackerStats},
    win_events::WinEventWatcher,
};
use crate::monitor::MonitorInfo;

mod source;
mod start;

/// How long a job waits for the tracker to finish a command.
const ACK_TIMEOUT: Duration = Duration::from_millis(500);

/// The size of the mirror window while the feed is parked: a window of one pixel is composed to nothing.
const PARKED_SIZE: (u32, u32) = (1, 1);

/// A change of size needs a new capture session; a pure move does not.
fn is_resize(old: Region, new: Region) -> bool {
    (old.w, old.h) != (new.w, new.h)
}

/// What the mirror asks of a worker thread to have its feed serve the region.
#[derive(Debug, PartialEq, Eq)]
enum Need {
    /// The feed is live for the region, or no feed is wanted.
    Nothing,
    /// There is no session: a job makes it.
    Session,
    /// A parked session of the right size: a job waits for the thumbnails (a tracker acknowledgement and a `DwmFlush`).
    Settle,
}

/// `feed` is the mirror's session, if it has one: whether it handles frames and its size.
fn need_of(want_feed: bool, feed: Option<(bool, (u32, u32))>, region: Region) -> Need {
    match feed {
        _ if !want_feed => Need::Nothing,
        Some((true, size)) if size == (region.w, region.h) => Need::Nothing,
        Some((false, size)) if size == (region.w, region.h) => Need::Settle,
        _ => Need::Session,
    }
}
/// The thumbnail mirror's tracker thread and what it shares.
struct Tracking {
    watcher: WinEventWatcher,
}

/// What a capture session needs again when it is restarted.
#[derive(Clone)]
struct FeedConfig {
    monitor: MonitorInfo,
    wake: Wake,
    gpu: Option<GpuHandles>,
    tap: Option<Arc<dyn FrameTap>>,
    interval_100ns: i64,
    pixel_gate: bool,
    recheck_100ns: i64,
}

/// What a job makes the tracker with (only the first job of a mirror).
struct TrackerSpec {
    mirror: isize,
    own: Vec<isize>,
    options: MirrorOptions,
    refresh_hz: u32,
}

/// What a worker thread is asked to do.
struct JobSpec {
    hwnd: isize,
    /// The size of the capture session's ring.
    region: Region,
    shared: Arc<TrackerShared>,
    /// Make the tracker first (the first job).
    tracker: Option<TrackerSpec>,
    /// Wait until the tracker finished this many acknowledged commands (a job that restarts the session).
    ack: u64,
    cfg: FeedConfig,
    counters: Arc<SourceCounters>,
    keep: FeedKeep,
    /// Make the capture session; otherwise the mirror has a parked one and the job only waits for the thumbnails.
    session: bool,
    cancelled: Arc<AtomicBool>,
}

/// What a worker thread made.
struct JobDone {
    tracking: Option<Result<WatcherBox>>,
    feed: Option<Result<FeedBox>>,
    keep: FeedKeep,
    steps: Steps,
}

/// A value made on a worker thread and handed to the UI thread.
///
/// SAFETY: it holds a [`WindowFeed`] (a free-threaded WinRT frame pool and capture session, a D3D11 device made with
/// multithread protection, wgpu textures) or a [`WinEventWatcher`] (a join handle and an atomics-only counter). None
/// of them is tied to the thread that made it; the capture pool already calls its handler from threads of its own.
struct FeedBox(WindowFeed);
struct WatcherBox(WinEventWatcher);
// SAFETY: see `FeedBox`.
unsafe impl Send for FeedBox {}
// SAFETY: see `FeedBox`.
unsafe impl Send for WatcherBox {}

/// The job in flight.
struct Job {
    rx: mpsc::Receiver<JobDone>,
    cancelled: Arc<AtomicBool>,
    /// The acknowledged commands the job waited for (or, for the first job, 0): a `Pause` or `Resume` posted after
    /// that is not applied by the tracker when the job's feed goes live.
    ack: u64,
}

/// Whether a feed a job made or settled may handle frames: it is wanted and the tracker had applied the last `Pause` /
/// `Resume` when the job's wait ended (`gate_ack` is the count of acknowledged commands after the last of them,
/// `job_ack` what the job waited for). Otherwise the thumbnails behind the window are not the ones the job waited for,
/// and the first frame would be empty.
fn feed_may_go_live(want_feed: bool, gate_ack: u64, job_ack: u64) -> bool {
    want_feed && gate_ack <= job_ack
}

/// Acknowledged commands the tracker's message queue refused (it is full: the tracker is stuck or far behind), to be
/// posted again at the next chance. Only the latest state matters for each: a `Region` is read from the shared region
/// when it runs, and a later `Pause` / `Resume` replaces an earlier one.
#[derive(Debug, Default, PartialEq, Eq)]
struct Unposted {
    region: bool,
    gate: Option<Command>,
}

impl Unposted {
    /// Notes the outcome of posting `command`.
    fn note(&mut self, command: Command, posted: bool) {
        match command {
            Command::Region => self.region = !posted,
            Command::Pause | Command::Resume => self.gate = (!posted).then_some(command),
            Command::Rebuild | Command::Tick => {}
        }
    }

    /// What is to be posted again before `next` (everything `next` replaces is left out), in the order it was needed.
    fn pending(&self, next: Option<Command>) -> Vec<Command> {
        let is_gate = |c: Command| matches!(c, Command::Pause | Command::Resume);
        let mut out = Vec::new();
        if let Some(gate) = self.gate.filter(|_| !next.is_some_and(is_gate)) {
            out.push(gate);
        }
        if self.region && next != Some(Command::Region) {
            out.push(Command::Region);
        }
        out
    }
}

/// How long the UI thread waits for a tracker thread to end before the rest is done on a thread of its own.
const STOP_UI_WAIT: Duration = Duration::from_millis(100);

/// The thumbnail mirror: mirror window + thumbnails + window capture.
pub struct ThumbnailMirror {
    hide: HideMode,
    hwnd: Option<HWND>,
    glass: isize,
    region: Region,
    tracking: Option<Tracking>,
    /// Shared with the tracker from the first moment (before its thread exists).
    shared: Option<Arc<TrackerShared>>,
    feed: Option<WindowFeed>,
    feed_config: Option<FeedConfig>,
    counters: Arc<SourceCounters>,
    /// Acknowledged commands (`Region`, `Pause`, `Resume`) posted to the tracker so far.
    tracker_commands: u64,
    /// `tracker_commands` after the last `Pause` or `Resume` posted (see [`feed_may_go_live`]).
    gate_ack: u64,
    /// Commands the tracker's queue refused; posted again by `post` and `ensure_job`.
    unposted: Unposted,
    /// The capture session is wanted (false while suspended).
    want_feed: bool,
    job: Option<Job>,
    /// What the first session starts from (a device of the pool); with the worker while a job runs.
    keep: Option<FeedKeep>,
    /// The size the mirror window has now (it is [`PARKED_SIZE`] while the feed is parked).
    window_size: (u32, u32),
    /// The steps of the last job.
    last_steps: Steps,
}

impl Default for ThumbnailMirror {
    fn default() -> Self {
        Self::new()
    }
}

impl ThumbnailMirror {
    /// A mirror that is not started yet.
    pub fn new() -> Self {
        Self {
            hide: HideMode::default(),
            hwnd: None,
            glass: 0,
            region: Region {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            },
            tracking: None,
            shared: None,
            feed: None,
            feed_config: None,
            counters: Arc::new(SourceCounters::default()),
            tracker_commands: 0,
            gate_ack: 0,
            unposted: Unposted::default(),
            want_feed: false,
            job: None,
            keep: Some(FeedKeep::default()),
            window_size: (0, 0),
            last_steps: Steps::default(),
        }
    }

    /// What the GPU ring counted; `None` on the CPU path or while no session runs.
    pub fn ring_stats(&self) -> Option<RingStats> {
        self.feed.as_ref()?.ring_stats()
    }

    /// The tracker's counters; `None` before `start`.
    pub fn tracker_stats(&self) -> Option<&TrackerStats> {
        self.shared.as_ref().map(|s| &s.stats)
    }

    /// What the tracker shares with the source (counters, the window list, the animation clock);
    /// `None` before `start`.
    pub fn tracker(&self) -> Option<Arc<TrackerShared>> {
        self.shared.clone()
    }

    /// The mirror window (`HWND` as an integer); `None` before `start` and after `stop`.
    pub fn window(&self) -> Option<isize> {
        self.hwnd.map(|h| h.0 as isize)
    }

    /// The tracker's event counters; `None` before `start` or before the first job is done. The tracker listens to the
    /// process's shared hook thread, so these are the window events that *reached it* (after the hub's filter), not
    /// system callbacks: those are counted once for the process in `win_events::callback_counts`, however many mirrors
    /// there are. See [`EventStats`](super::win_events::EventStats).
    pub fn event_stats(&self) -> Option<Arc<super::win_events::EventStats>> {
        self.tracking.as_ref().map(|t| t.watcher.stats.clone())
    }

    /// How long the steps of the last job took (the worker's time, not the UI thread's), for the log.
    pub fn last_steps(&self) -> &Steps {
        &self.last_steps
    }

    /// A frame waits for `take`: a window woken by someone else's frame has nothing to do. Never blocks.
    pub fn has_frame(&self) -> bool {
        self.feed.as_ref().is_some_and(WindowFeed::has_frame)
    }

    /// A job runs: the start (or a restart of the capture session) is not finished.
    pub fn is_starting(&self) -> bool {
        self.job.is_some()
    }

    /// Ends the capture session (the mirror is stopping).
    fn stop_feed(&mut self) {
        if let Some(mut feed) = self.feed.take() {
            feed.stop();
        }
    }

    /// Ends the capture session of another size and keeps its device and ring for the next one.
    fn end_feed_keeping_device(&mut self) {
        if let Some(feed) = self.feed.take() {
            self.keep = Some(feed.finish());
        }
    }

    /// Gives the mirror window `size`, keeping it under the glass. A session is made for the size the window has, and
    /// the change of size is what makes a parked session deliver a frame again.
    fn set_window_size(&mut self, size: (u32, u32)) {
        let Some(hwnd) = self.hwnd else { return };
        if self.window_size == size {
            return;
        }
        self.window_size = size;
        // SAFETY: plain call with window handles by value.
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                Some(hwnd_of(self.glass)),
                0,
                0,
                size.0 as i32,
                size.1 as i32,
                SWP_NOACTIVATE | SWP_NOMOVE,
            )
        };
    }

    /// Puts the tracker's window events on or off. The tracker's thread is a [`Scope::Shared`] watcher: it is put in or
    /// out of the hub's hearing at once, *not* in order with its commands (that holds for a `Scope::All` watcher
    /// only). What this leaves to the tracker and the hub: the tracker ignores window events while it is paused, and
    /// the hub tells every active tracker to list the windows again (`Event::Resync`) once its hooks are back, so a
    /// list the tracker made on `Resume` before that is made up for.
    fn hooks(&self, on: bool) {
        if let Some(t) = self.tracking.as_ref() {
            t.watcher.set_hooks(on);
        }
    }

    /// Posts an acknowledged command to the tracker without waiting for it. Nothing when the tracker does not exist
    /// yet: the job that makes it finds the facts as they are then (see `adopt_tracking`). A command the tracker's
    /// queue refuses is not counted as sent (a job would wait for its acknowledgement); it is posted again with the
    /// next command or job (`unposted`).
    fn post(&mut self, command: Command) {
        if self.tracking.is_none() {
            return;
        }
        for earlier in self.unposted.pending(Some(command)) {
            self.post_now(earlier);
        }
        self.post_now(command);
    }

    /// Posts what an earlier `post` could not.
    fn retry_unposted(&mut self) {
        if self.tracking.is_none() {
            return;
        }
        for command in self.unposted.pending(None) {
            self.post_now(command);
        }
    }

    fn post_now(&mut self, command: Command) {
        let Some(t) = self.tracking.as_ref() else {
            return;
        };
        let posted = t.watcher.post(command.code());
        self.unposted.note(command, posted);
        if !posted {
            log::warn!("mirror: {command:?} could not be posted to the tracker; it is tried again with the next one");
            return;
        }
        self.tracker_commands += 1;
        if matches!(command, Command::Pause | Command::Resume) {
            self.gate_ack = self.tracker_commands;
        }
    }

    /// Stacks the mirror directly below the glass without moving or activating either.
    fn stack_under_glass(&self) {
        let Some(hwnd) = self.hwnd else {
            return;
        };
        // SAFETY: plain call with window handles by value; a stale handle makes it fail.
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                Some(hwnd_of(self.glass)),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        };
    }
}

#[cfg(test)]
mod tests;
