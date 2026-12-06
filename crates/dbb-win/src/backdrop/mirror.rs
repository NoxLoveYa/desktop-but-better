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
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, TryRecvError},
        Arc,
    },
    thread,
    time::Duration,
};

use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{
        DestroyWindow, SetLayeredWindowAttributes, SetWindowPos, ShowWindow, LWA_ALPHA,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_SHOWNOACTIVATE,
    },
};

use super::{
    error::{win32, BackdropError, Result},
    feed::{FeedKeep, FeedParams, Steps, WindowFeed},
    fidelity::hwnd as hwnd_of,
    frame::BackdropFrame,
    geometry::Region,
    mirror_window::{create_window, position},
    options::MirrorOptions,
    share::{GpuHandles, RingStats},
    source::{BackdropSource, HideMode, SourceContext, SourceCounters, Wake},
    tap::FrameTap,
    tracker::{Command, ThumbTracker, TrackerShared, TrackerStats},
    win_events::{Scope, WinEventWatcher},
};
use crate::{
    clock::dwm_flush,
    monitor::MonitorInfo,
    window::{hide, HideMethod},
};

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

    /// Starts the job the feed needs for the region (a session, or the wait for the thumbnails of a parked one), when
    /// none runs, a session is wanted and the tracker exists.
    fn ensure_job(&mut self) {
        if self.job.is_some() || self.tracking.is_none() {
            return;
        }
        // A job waits for what was posted: post what the queue refused before, so that it counts.
        self.retry_unposted();
        let feed = self.feed.as_ref().map(|f| (f.is_live(), f.size()));
        let session = match need_of(self.want_feed, feed, self.region) {
            Need::Nothing => return,
            Need::Session => true,
            Need::Settle => false,
        };
        // A session is made for the size the window has.
        if session {
            self.end_feed_keeping_device();
            self.set_window_size((self.region.w, self.region.h));
        }
        let (Some(hwnd), Some(cfg), Some(shared)) =
            (self.hwnd, self.feed_config.clone(), self.shared.clone())
        else {
            return;
        };
        let spec = JobSpec {
            hwnd: hwnd.0 as isize,
            region: self.region,
            shared,
            tracker: None,
            ack: self.tracker_commands,
            cfg,
            counters: self.counters.clone(),
            keep: self.keep.take().unwrap_or_default(),
            session,
            cancelled: Arc::new(AtomicBool::new(false)),
        };
        self.spawn(spec);
    }

    fn spawn(&mut self, spec: JobSpec) {
        let (tx, rx) = mpsc::channel();
        let cancelled = spec.cancelled.clone();
        let ack = spec.ack;
        let wake = spec.cfg.wake.clone();
        let spawned = thread::Builder::new()
            .name("mirror-start".into())
            .spawn(move || {
                let done = run_job(spec);
                // The receiver is gone when the mirror was stopped: the value is dropped here, on this thread.
                let _ = tx.send(done);
                wake.call();
            });
        match spawned {
            Ok(_) => self.job = Some(Job { rx, cancelled, ack }),
            Err(e) => log::warn!("mirror: cannot start the worker thread: {e}"),
        }
    }

    /// Takes the result of a finished job, if one finished: the tracker thread, the capture session. `None` while
    /// nothing finished (also when nothing was started asynchronously). `Some(Err)` when the start failed: stop the
    /// source. Never blocks; call it when the wake-up of [`SourceContext::wake`] comes and at the owner's deadline.
    pub fn poll_start(&mut self) -> Option<Result<()>> {
        let job = self.job.as_ref()?;
        let (received, ack) = (job.rx.try_recv(), job.ack);
        let done = match received {
            Ok(done) => done,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                self.job = None;
                return Some(Err(BackdropError::Missing("the start worker ended early")));
            }
        };
        self.job = None;
        Some(self.adopt(done, ack))
    }

    /// Makes the first job and waits for it (what [`BackdropSource::start`] does).
    fn wait_start(&mut self) -> Result<()> {
        while let Some(job) = self.job.as_ref() {
            let ack = job.ack;
            let done = job
                .rx
                .recv()
                .map_err(|_| BackdropError::Missing("the start worker ended early"))?;
            self.job = None;
            self.adopt(done, ack)?;
        }
        Ok(())
    }

    /// `ack` is what the job waited for.
    fn adopt(&mut self, done: JobDone, ack: u64) -> Result<()> {
        // A keep saved while the job ran (a resize ended the feed) is newer than what the job hands back.
        if self.keep.as_ref().is_none_or(FeedKeep::is_empty) {
            self.keep = Some(done.keep);
        }
        let steps = done.steps;
        if !steps.0.is_empty() {
            log::info!("mirror start (worker thread): {}", steps.describe());
            self.last_steps = steps;
        }
        if let Some(tracking) = done.tracking {
            self.adopt_tracking(tracking.map(|w| w.0)?);
        }
        match done.feed {
            Some(Ok(feed)) => self.adopt_feed(feed.0, ack),
            // A session that could not be made for the state of the mirror now is of no use when it is suspended: `resume`
            // asks again.
            Some(Err(e)) if self.want_feed => return Err(e),
            Some(Err(e)) => log::debug!("mirror: a capture start for a past state failed: {e}"),
            None => self.settle_parked_feed(ack),
        }
        self.ensure_job();
        Ok(())
    }

    /// Settles a session a job made with the state of the mirror now: it is live (its window has the size) when a
    /// session is still wanted for the size it was made for and the tracker applied every `Pause` / `Resume` before
    /// the job's wait ended; parked when the mirror was suspended meanwhile (or, when a `Pause` / `Resume` came after
    /// the wait, until `ensure_job` has a new settle job wait for it); ended (its device and ring come along to the
    /// next) when the region changed size meanwhile.
    fn adopt_feed(&mut self, mut feed: WindowFeed, ack: u64) {
        if feed.size() != (self.region.w, self.region.h) {
            self.keep = Some(feed.finish());
        } else if feed_may_go_live(self.want_feed, self.gate_ack, ack) {
            self.feed = Some(feed);
        } else {
            feed.pause();
            self.feed = Some(feed);
            self.set_window_size(PARKED_SIZE);
        }
    }

    /// A settle job is done (the tracker laid the thumbnails out, DWM composed them into the one pixel window): the
    /// parked session handles frames again and the window takes its size, which makes the first frame. A `Pause` or
    /// `Resume` posted after the job's wait leaves it parked: `ensure_job` starts another settle job.
    fn settle_parked_feed(&mut self, ack: u64) {
        let size = (self.region.w, self.region.h);
        if !feed_may_go_live(self.want_feed, self.gate_ack, ack) {
            return;
        }
        if let Some(feed) = self
            .feed
            .as_mut()
            .filter(|f| !f.is_live() && f.size() == size)
        {
            feed.resume();
            self.set_window_size(size);
        }
    }
    /// The tracker thread exists now: tell it what changed since it was made.
    fn adopt_tracking(&mut self, watcher: WinEventWatcher) {
        let Some(shared) = self.shared.clone() else {
            return;
        };
        self.tracking = Some(Tracking { watcher });
        let wanted = *shared.region.lock().unwrap_or_else(|p| p.into_inner());
        let laid = *shared.laid_out.lock().unwrap_or_else(|p| p.into_inner());
        if wanted != laid {
            self.post(Command::Region);
        }
        if !self.want_feed {
            // Suspended while the tracker was being made.
            self.post(Command::Pause);
            self.hooks(false);
        }
    }

    /// The part of a start that must run on the UI thread, and the first job.
    fn start_inner(&mut self, ctx: &SourceContext, region: Region) -> Result<()> {
        let hwnd = create_window(region, ctx.hide)?;
        self.hwnd = Some(hwnd);
        self.window_size = (region.w, region.h);
        // Show it below the glass (which is still hidden), full opacity: the layered attribute
        // is what makes the window drawn at all.
        self.stack_under_glass();
        // SAFETY: plain calls on the window just created.
        unsafe { SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA) }
            .map_err(win32("SetLayeredWindowAttributes"))?;
        // SAFETY: as above; the return value is the previous visibility, not an error.
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        self.stack_under_glass();
        if ctx.hide == HideMode::Cloak {
            hide(hwnd, HideMethod::Cloak).map_err(|_| BackdropError::Unsupported("DWMWA_CLOAK"))?;
        }
        let cfg = FeedConfig {
            monitor: ctx.monitor,
            wake: ctx.wake.clone(),
            gpu: ctx.gpu.clone(),
            tap: ctx.tap.clone(),
            interval_100ns: ctx.options.capture_interval_100ns,
            pixel_gate: ctx.options.pixel_gate,
            recheck_100ns: ctx.options.pixel_recheck_100ns(),
        };
        self.feed_config = Some(cfg.clone());
        let shared = Arc::new(TrackerShared::new(region));
        self.shared = Some(shared.clone());
        self.want_feed = true;
        let mut own = ctx.own_windows.clone();
        own.push(ctx.glass_hwnd);
        own.push(hwnd.0 as isize);
        let spec = JobSpec {
            hwnd: hwnd.0 as isize,
            region,
            shared,
            tracker: Some(TrackerSpec {
                mirror: hwnd.0 as isize,
                own,
                options: ctx.options.clone(),
                refresh_hz: ctx.monitor.refresh_hz,
            }),
            ack: 0,
            cfg,
            counters: self.counters.clone(),
            keep: self.keep.take().unwrap_or_default(),
            session: true,
            cancelled: Arc::new(AtomicBool::new(false)),
        };
        self.spawn(spec);
        if self.job.is_none() {
            return Err(BackdropError::Missing("the start worker could not be made"));
        }
        Ok(())
    }

    /// Ends the mirror like [`BackdropSource::stop`], without making the UI thread wait: the capture session and the
    /// tracker's hook thread (unhooked and joined, which waits for the thread to wake) are ended on a short-lived thread
    /// of their own; only the mirror window is destroyed here, on the thread that made it. For a mirror that stops while
    /// the user is working (a popup's, after its pool time ran out). Falls back to a plain `stop` when no thread can be
    /// made.
    pub fn stop_in_background(&mut self) {
        self.want_feed = false;
        if let Some(job) = self.job.take() {
            job.cancelled.store(true, Ordering::Release);
        }
        let feed = self.feed.take().map(FeedBox);
        let tracking = self.tracking.take().map(|t| WatcherBox(t.watcher));
        if feed.is_some() || tracking.is_some() {
            // The pieces travel in a cell the closure owns, so a failed spawn can still end them here.
            let cell = Arc::new(std::sync::Mutex::new(Some((feed, tracking))));
            let thread_cell = cell.clone();
            let spawned = thread::Builder::new()
                .name("mirror-stop".into())
                .spawn(move || {
                    let taken = thread_cell.lock().unwrap_or_else(|p| p.into_inner()).take();
                    if let Some((feed, tracking)) = taken {
                        end_pieces(feed, tracking);
                    }
                });
            if spawned.is_err() {
                let taken = cell.lock().unwrap_or_else(|p| p.into_inner()).take();
                if let Some((feed, tracking)) = taken {
                    end_pieces(feed, tracking);
                }
            }
        }
        if let Some(hwnd) = self.hwnd.take() {
            // SAFETY: the window was created by this source, on this thread.
            let _ = unsafe { DestroyWindow(hwnd) };
        }
    }

    /// Starts like [`BackdropSource::start`] but returns once the mirror window exists: the tracker and the capture
    /// session are made on a worker thread. The owner's wake-up comes when it is done; [`poll_start`](Self::poll_start)
    /// adopts the result.
    pub fn start_async(&mut self, ctx: &SourceContext, region: Region) -> Result<()> {
        self.hide = ctx.hide;
        self.glass = ctx.glass_hwnd;
        self.region = region;
        let started = self.start_inner(ctx, region);
        if started.is_err() {
            // Do not leave a half-made mirror window or hook thread behind.
            self.stop();
        }
        started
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

/// Ends a capture session and a tracker thread (in this order, as [`ThumbnailMirror::stop`] does).
fn end_pieces(feed: Option<FeedBox>, tracking: Option<WatcherBox>) {
    if let Some(mut feed) = feed {
        feed.0.stop();
    }
    if let Some(mut t) = tracking {
        t.0.stop();
    }
}

/// The worker: what a start costs, off the UI thread. The first job also makes the tracker thread (its first window
/// list is the slow part), the others wait for the tracker to have finished the commands the UI thread posted.
fn run_job(spec: JobSpec) -> JobDone {
    let JobSpec {
        hwnd,
        region,
        shared,
        tracker,
        ack,
        cfg,
        counters,
        mut keep,
        session,
        cancelled,
    } = spec;
    let mut steps = Steps::default();
    let mut tracking = None;
    // A stopped mirror does not wait for its worker: every slow step checks the flag first.
    let stopped = || cancelled.load(Ordering::Acquire);
    // Thumbnails reach the mirror at the next DWM frame: a session that starts before that would deliver an empty
    // first frame.
    if let Some(t) = tracker {
        steps.time("dwm flush (window)", dwm_flush);
        if stopped() {
            return JobDone {
                tracking: None,
                feed: None,
                keep,
                steps,
            };
        }
        let started = steps.time("tracker thread", || start_tracking(t, shared.clone()));
        match started {
            Ok(watcher) => tracking = Some(Ok(WatcherBox(watcher))),
            Err(e) => {
                return JobDone {
                    tracking: Some(Err(e)),
                    feed: None,
                    keep,
                    steps,
                }
            }
        }
        if !stopped() {
            steps.time("dwm flush (thumbnails)", dwm_flush);
        }
    } else if !stopped() {
        if !steps.time("tracker ack", || shared.wait_ack(ack, ACK_TIMEOUT)) {
            log::warn!("mirror: the tracker did not finish its commands in time; the session starts anyway");
        }
        if !stopped() {
            steps.time("dwm flush (thumbnails)", dwm_flush);
        }
    }
    // A parked session needs nothing else; a stopped mirror has nobody to take a new one.
    let feed = if !session || stopped() {
        None
    } else {
        let params = FeedParams {
            hwnd,
            region,
            tag: shared.laid_out.clone(),
            monitor: cfg.monitor,
            wake: cfg.wake.clone(),
            gpu: cfg.gpu.clone(),
            tap: cfg.tap.clone(),
            interval_100ns: cfg.interval_100ns,
            pixel_gate: cfg.pixel_gate,
            recheck_100ns: cfg.recheck_100ns,
            probe: Some(shared.probe.clone()),
        };
        Some(WindowFeed::start(params, counters, &mut keep, &mut steps).map(FeedBox))
    };
    JobDone {
        tracking,
        feed,
        keep,
        steps,
    }
}

/// The tracker thread: WinEvent hooks and the thumbnails. It lays out for the region of `shared` as it is when the
/// thread builds its first list.
fn start_tracking(spec: TrackerSpec, shared: Arc<TrackerShared>) -> Result<WinEventWatcher> {
    let TrackerSpec {
        mirror,
        own,
        options,
        refresh_hz,
    } = spec;
    // The window events come from the process's one hook thread (`win_event_hub`), not from hooks of this tracker's own:
    // another source does not make the system call one more hook thread for every window event of the desktop.
    let scope = Scope::Shared {
        skip_process: options.skip_own_process.then(std::process::id),
    };
    WinEventWatcher::start_scoped(scope, move || {
        let region = *shared.region.lock().unwrap_or_else(|p| p.into_inner());
        let mut tracker = ThumbTracker::new(mirror, own, region, shared, options, refresh_hz);
        Ok(move |event| tracker.handle(event))
    })
}

impl BackdropSource for ThumbnailMirror {
    fn name(&self) -> &'static str {
        "mirror-thumbs"
    }

    fn start(&mut self, ctx: &SourceContext, region: Region) -> Result<()> {
        self.start_async(ctx, region)?;
        let finished = self.wait_start();
        if finished.is_err() {
            self.stop();
        }
        finished
    }

    fn region(&self) -> Region {
        self.region
    }

    /// Moves (and resizes) the mirror window and tells the tracker, which lays the thumbnails out
    /// for the new region. Nothing here waits for the tracker or for DWM.
    ///
    /// * **Same size (a move)**: the capture session and the ring stay (the capture is of the
    ///   mirror window, so its content follows the window). Frames carry the region
    ///   they were captured for: frames captured before the thumbnails were laid out keep the old
    ///   region (the owner drops them as stale), later ones get the new one (the tracker's `laid_out`).
    /// * **New size**: a new capture session (the GPU ring's textures and the frame pool's buffers have the size of
    ///   the region), started by a job that waits for the tracker and one `DwmFlush`, on a window that has the new
    ///   size by then. The next frame has the new region. While suspended nothing is made: `resume` does.
    fn set_region(&mut self, region: Region) -> Result<()> {
        if region == self.region {
            return Ok(());
        }
        let resized = is_resize(self.region, region);
        self.region = region;
        let Some(hwnd) = self.hwnd else {
            return Ok(());
        };
        let (x, y) = position(region, self.hide);
        // The size of the window is set when a session is made for it (`ensure_job`) or, for a parked one, when it
        // is resumed (`settle_parked_feed`).
        // SAFETY: plain call with window handles by value.
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                Some(hwnd_of(self.glass)),
                x,
                y,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE,
            )
        };
        if let Some(shared) = self.shared.as_ref() {
            *shared.region.lock().unwrap_or_else(|p| p.into_inner()) = region;
        }
        self.post(Command::Region);
        if resized {
            // The session has the old size (a running job made one for it too: `adopt_feed` sees that). Its device
            // and ring go to the next one.
            self.end_feed_keeping_device();
            self.ensure_job();
        }
        Ok(())
    }

    fn take(&mut self) -> Option<BackdropFrame> {
        self.feed.as_mut()?.take()
    }

    fn recycle(&mut self, bgra: Vec<u8>) {
        if let Some(feed) = self.feed.as_mut() {
            feed.recycle(bgra);
        }
    }

    fn frame_dropped(&mut self) {
        if let Some(feed) = self.feed.as_ref() {
            feed.forget_published();
        }
    }

    fn suspend(&mut self) {
        // The feed first (no frame is handled from here on), then the thumbnails: with nothing registered DWM has nothing
        // to update for the mirror, and a window of one pixel is composed to nothing, so no frame comes and nobody wakes.
        // The session stays. The tracker is not waited for: its commands run in the order they were posted, the hooks
        // go after its `Pause`. A feed that a job holds is parked when the job is adopted.
        if !self.want_feed {
            return;
        }
        self.want_feed = false;
        if let Some(feed) = self.feed.as_mut() {
            feed.pause();
            self.set_window_size(PARKED_SIZE);
        }
        self.post(Command::Pause);
        self.hooks(false);
    }

    /// Hooks on, posts `Resume` and has a worker wait for the thumbnails (a new session, if there is none): the UI
    /// thread waits for nothing. The first frame arrives through the wake-up, once the window has taken its size back.
    fn resume(&mut self) -> Result<()> {
        if self.want_feed {
            return Ok(());
        }
        self.want_feed = true;
        // The hooks are the hub's to put in again and that is not in order with the `Resume` (the tracker may seed its
        // window list before they are in): once they are, the hub has the tracker list the windows again.
        self.hooks(true);
        self.post(Command::Resume);
        self.ensure_job();
        Ok(())
    }

    fn counters(&self) -> Arc<SourceCounters> {
        self.counters.clone()
    }

    fn glass_raised(&mut self) {
        self.stack_under_glass();
        if let Some(t) = self.tracking.as_ref() {
            // Which windows are below the mirror may have changed.
            t.watcher.post(Command::Rebuild.code());
        }
    }

    fn stop(&mut self) {
        self.want_feed = false;
        if let Some(job) = self.job.take() {
            // The worker is not waited for (it would block the UI thread for the rest of a start): it sees the flag,
            // drops what it made on its own thread and finds nobody listening.
            job.cancelled.store(true, Ordering::Release);
        }
        self.stop_feed();
        if let Some(mut t) = self.tracking.take() {
            // A tracker that does not end at once (its handler is busy, its queue full) is not waited for here: the
            // UI thread gives it a moment and a thread of its own finishes the stop.
            if !t.watcher.stop_within(STOP_UI_WAIT) {
                finish_stop_in_background(t.watcher);
            }
        }
        if let Some(hwnd) = self.hwnd.take() {
            // SAFETY: the window was created by this source, on this thread.
            let _ = unsafe { DestroyWindow(hwnd) };
        }
    }
}

/// Ends a tracker thread that `stop_within` could not end in time, on a thread of its own (the `WinEventWatcher::stop` of
/// that thread waits for the tracker at most a few seconds and lets go of it after that).
fn finish_stop_in_background(watcher: WinEventWatcher) {
    // The watcher travels in a cell the closure owns, so a failed spawn can still end it here.
    let cell = Arc::new(std::sync::Mutex::new(Some(WatcherBox(watcher))));
    let thread_cell = cell.clone();
    let spawned = thread::Builder::new()
        .name("mirror-stop".into())
        .spawn(move || {
            let taken = thread_cell.lock().unwrap_or_else(|p| p.into_inner()).take();
            if let Some(mut w) = taken {
                w.0.stop();
            }
        });
    if spawned.is_err() {
        // No thread to spare: `Drop` ends it, waiting a bounded time.
        drop(cell.lock().unwrap_or_else(|p| p.into_inner()).take());
    }
}

impl Drop for ThumbnailMirror {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_command_is_posted_again_with_the_next_and_a_newer_one_replaces_the_older() {
        let mut u = Unposted::default();
        assert!(u.pending(None).is_empty());
        // Resume and Region were refused.
        u.note(Command::Resume, false);
        u.note(Command::Region, false);
        assert_eq!(u.pending(None), vec![Command::Resume, Command::Region]);
        // The next command replaces what it supersedes.
        assert_eq!(u.pending(Some(Command::Region)), vec![Command::Resume]);
        assert_eq!(u.pending(Some(Command::Pause)), vec![Command::Region]);
        assert_eq!(
            u.pending(Some(Command::Rebuild)),
            vec![Command::Resume, Command::Region]
        );
        // A newer gate command that was posted ends the old one; a Region that was posted ends the owed one.
        u.note(Command::Pause, true);
        assert_eq!(u.pending(None), vec![Command::Region]);
        u.note(Command::Region, true);
        assert_eq!(u, Unposted::default());
        // A refused Pause is owed, and a refused Rebuild or Tick is not (the tracker makes it up itself).
        u.note(Command::Pause, false);
        u.note(Command::Tick, false);
        u.note(Command::Rebuild, false);
        assert_eq!(u.pending(None), vec![Command::Pause]);
    }

    #[test]
    fn only_a_change_of_size_needs_a_new_session() {
        let a = Region {
            x: 0,
            y: 0,
            w: 300,
            h: 60,
        };
        assert!(!is_resize(a, Region { x: 50, y: -8, ..a }));
        assert!(is_resize(a, Region { w: 301, ..a }));
        assert!(is_resize(a, Region { h: 59, ..a }));
    }

    #[test]
    fn a_session_is_made_only_when_there_is_none_for_the_size_and_a_parked_one_waits_for_the_thumbnails(
    ) {
        let a = Region {
            x: 0,
            y: 0,
            w: 300,
            h: 60,
        };
        let size = (300, 60);
        // Nothing wanted (suspended): nothing to do, whatever the feed is.
        assert_eq!(need_of(false, None, a), Need::Nothing);
        assert_eq!(need_of(false, Some((false, size)), a), Need::Nothing);
        // Live for the size, also after a move: nothing.
        assert_eq!(need_of(true, Some((true, size)), a), Need::Nothing);
        assert_eq!(
            need_of(true, Some((true, size)), Region { x: 40, y: -8, ..a }),
            Need::Nothing
        );
        // Parked for the size (a resume): wait for the thumbnails, no new session.
        assert_eq!(need_of(true, Some((false, size)), a), Need::Settle);
        // No session, or one of another size (live or parked): a new one.
        assert_eq!(need_of(true, None, a), Need::Session);
        assert_eq!(
            need_of(true, Some((true, size)), Region { w: 301, ..a }),
            Need::Session
        );
        assert_eq!(
            need_of(true, Some((false, size)), Region { h: 59, ..a }),
            Need::Session
        );
    }
    #[test]
    fn a_feed_goes_live_only_when_the_tracker_applied_every_pause_and_resume_the_job_did_not_wait_for(
    ) {
        // The job waited for 3 acknowledged commands; the last Pause / Resume was number 3 (a Region posted after the
        // wait does not move the gate).
        assert!(feed_may_go_live(true, 3, 3));
        // Pause (4) and Resume (5) posted while the job waited for 3: the feed stays parked for a new settle job.
        assert!(!feed_may_go_live(true, 5, 3));
        assert!(!feed_may_go_live(true, 4, 3));
        // The new job waits for everything posted so far.
        assert!(feed_may_go_live(true, 5, 5));
        // Suspended meanwhile: never live.
        assert!(!feed_may_go_live(false, 3, 3));
        // The first job (nothing acknowledged yet, no gate command before the tracker existed).
        assert!(feed_may_go_live(true, 0, 0));
    }

    fn process_handles() -> u32 {
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
        let mut n = 0;
        // SAFETY: plain call with the pseudo handle and a live out pointer.
        let _ = unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n) };
        n
    }

    /// `cargo test -p dbb-win --lib -- --ignored --nocapture starting_and_stopping`: a mirror made and stopped again and
    /// again (what a switch of the glass mode does) leaves no handles behind once its first rounds have made what the
    /// process keeps (the capture device, the thread pools, the window class). The display driver leaks two handles for
    /// every capture device that made a shared texture, so a device per mirror grew this by two per round.
    ///
    /// Not measured here: every capture session (`StartCapture`) leaves about 0.56 MB of non-local GPU memory behind
    /// that no `Close` or release gives back (a bare frame pool and session of ten lines show it too).
    #[test]
    #[ignore = "measurement; needs a DX12 adapter and the desktop compositor"]
    fn starting_and_stopping_a_mirror_again_and_again_leaks_no_handles() {
        let Ok(gpu) = dbb_glass::Gpu::new(wgpu::Backends::DX12) else {
            eprintln!("no DX12 adapter: skipped");
            return;
        };
        let handles = GpuHandles {
            device: gpu.device.clone(),
        };
        let monitor = crate::monitor::monitor_at(0, 0).expect("a monitor");
        let region = Region {
            x: monitor.x + 100,
            y: monitor.y + 100,
            w: 550,
            h: 225,
        };
        let glass = crate::backdrop::mirror_window::create_hidden_window(region)
            .expect("a window to stack under");
        let round = || {
            let mut mirror = ThumbnailMirror::new();
            let ctx = SourceContext {
                monitor,
                glass_hwnd: glass.0 as isize,
                own_windows: vec![glass.0 as isize],
                hide: HideMode::Cloak,
                wake: Wake::new(|| {}),
                gpu: Some(handles.clone()),
                options: MirrorOptions::default(),
                tap: None,
            };
            mirror.start(&ctx, region).expect("start");
            thread::sleep(Duration::from_millis(100));
            // The glass finds its region a little different right after the start (the dock's content is laid out).
            mirror
                .set_region(Region {
                    w: region.w - 80,
                    h: region.h - 80,
                    ..region
                })
                .expect("resize");
            let until = std::time::Instant::now() + Duration::from_millis(300);
            while std::time::Instant::now() < until {
                let _ = mirror.poll_start();
                thread::sleep(Duration::from_millis(5));
            }
            mirror.stop();
        };
        let settle = || {
            let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
            thread::sleep(Duration::from_millis(300));
        };
        for _ in 0..5 {
            round();
        }
        settle();
        let base = process_handles();
        let rounds = 30;
        for _ in 0..rounds {
            round();
        }
        settle();
        let grown = i64::from(process_handles()) - i64::from(base);
        // SAFETY: made above on this thread.
        let _ = unsafe { DestroyWindow(glass) };
        eprintln!("handles after {rounds} more rounds: {grown:+}");
        assert!(
            grown <= 4,
            "{grown} handles left behind by {rounds} mirrors"
        );
    }
    /// `cargo test -p dbb-win --lib -- --ignored --nocapture one_session`: a mirror keeps its one capture session
    /// across suspensions and a new size of the region. Every resume and every resize delivers a first frame of the right
    /// region (also over an empty desktop: the window's change of size is what makes it), nothing is delivered while
    /// suspended, and no handle is left behind.
    #[test]
    #[ignore = "measurement; needs a DX12 adapter and the desktop compositor"]
    fn one_session_serves_suspensions_and_resizes() {
        let Ok(gpu) = dbb_glass::Gpu::new(wgpu::Backends::DX12) else {
            eprintln!("no DX12 adapter: skipped");
            return;
        };
        let handles = GpuHandles {
            device: gpu.device.clone(),
        };
        let monitor = crate::monitor::monitor_at(0, 0).expect("a monitor");
        let region = Region {
            x: monitor.x + 100,
            y: monitor.y + 100,
            w: 550,
            h: 225,
        };
        let glass = crate::backdrop::mirror_window::create_hidden_window(region)
            .expect("a window to stack under");
        let ctx = SourceContext {
            monitor,
            glass_hwnd: glass.0 as isize,
            own_windows: vec![glass.0 as isize],
            hide: HideMode::Cloak,
            wake: Wake::new(|| {}),
            gpu: Some(handles),
            options: MirrorOptions::default(),
            tap: None,
        };
        let mut mirror = ThumbnailMirror::new();
        mirror.start(&ctx, region).expect("start");
        // The first frame whose region is `want`, taken; `None` after two seconds.
        let frame_for = |mirror: &mut ThumbnailMirror, want: Region| -> Option<Region> {
            let until = std::time::Instant::now() + Duration::from_secs(2);
            while std::time::Instant::now() < until {
                let _ = mirror.poll_start();
                if let Some(frame) = mirror.take() {
                    if frame.region == want {
                        return Some(frame.region);
                    }
                }
                thread::sleep(Duration::from_millis(5));
            }
            None
        };
        assert!(frame_for(&mut mirror, region).is_some(), "the first frame");
        let rounds = 10;
        let mut handles_before = 0;
        for round in 0..rounds {
            if round == 2 {
                handles_before = process_handles();
            }
            mirror.suspend();
            // The change to the one pixel window may deliver one frame to the parked handler; after that nothing may come.
            thread::sleep(Duration::from_millis(400));
            let (os_frames, parked) = (
                mirror.counters().os_frames(),
                mirror.counters().parked_frames(),
            );
            thread::sleep(Duration::from_millis(600));
            assert_eq!(
                mirror.counters().os_frames(),
                os_frames,
                "round {round}: a frame was handled while suspended"
            );
            let parked_now = mirror.counters().parked_frames();
            assert_eq!(
                parked_now,
                parked,
                "round {round}: {} frames reached the parked session while suspended",
                parked_now - parked
            );
            assert!(
                mirror.take().is_none(),
                "round {round}: nothing to take while suspended"
            );
            mirror.resume().expect("resume");
            assert!(
                frame_for(&mut mirror, region).is_some(),
                "round {round}: no frame after the resume"
            );
        }
        let grown = i64::from(process_handles()) - i64::from(handles_before);
        eprintln!(
            "handles after {} suspend/resume rounds: {grown:+}",
            rounds - 2
        );
        assert!(grown <= 2, "{grown} handles left behind");
        // A new size, then a suspension that ends with another new size.
        let wider = Region {
            w: region.w + 40,
            ..region
        };
        mirror.set_region(wider).expect("resize");
        assert!(
            frame_for(&mut mirror, wider).is_some(),
            "no frame after the resize"
        );
        mirror.suspend();
        mirror.set_region(region).expect("resize while suspended");
        mirror.resume().expect("resume");
        assert!(
            frame_for(&mut mirror, region).is_some(),
            "no frame after resuming into another size"
        );
        // Two resizes in a row while the first job runs: the last one wins.
        mirror.set_region(wider).expect("resize");
        mirror
            .set_region(Region {
                h: region.h + 30,
                ..region
            })
            .expect("resize again");
        assert!(
            frame_for(
                &mut mirror,
                Region {
                    h: region.h + 30,
                    ..region
                }
            )
            .is_some(),
            "no frame after two resizes"
        );
        mirror.stop();
        // SAFETY: made above on this thread.
        let _ = unsafe { DestroyWindow(glass) };
    }

    #[test]
    fn a_mirror_stopped_in_the_background_gives_up_its_tracker_at_once_and_the_thread_ends_by_itself(
    ) {
        /// The handler of a hook thread; its drop says the thread ended it.
        struct Probe(mpsc::Sender<()>);
        impl Drop for Probe {
            fn drop(&mut self) {
                let _ = self.0.send(());
            }
        }
        let (tx, rx) = mpsc::channel();
        let probe = Probe(tx);
        let watcher = WinEventWatcher::start(move || {
            Ok(move |_event: super::super::win_events::Event| {
                let _ = &probe;
            })
        })
        .expect("hook thread");
        let mut mirror = ThumbnailMirror::new();
        mirror.tracking = Some(Tracking { watcher });
        mirror.want_feed = true;
        mirror.stop_in_background();
        assert!(
            mirror.tracking.is_none() && !mirror.want_feed && mirror.window().is_none(),
            "nothing is left in the mirror"
        );
        rx.recv_timeout(Duration::from_secs(5))
            .expect("the tracker thread ended");
        // Stopping again, either way, finds nothing to do.
        mirror.stop_in_background();
        mirror.stop();
    }

    #[test]
    fn a_source_that_is_not_started_has_nothing_to_deliver_or_stop() {
        let mut mirror = ThumbnailMirror::new();
        assert_eq!(mirror.name(), "mirror-thumbs");
        assert!(mirror.take().is_none());
        assert!(mirror.ring_stats().is_none() && mirror.tracker_stats().is_none());
        assert!(mirror.poll_start().is_none() && !mirror.is_starting());
        // Suspending and resuming what never started does no harm and starts nothing (no window, no tracker).
        mirror.suspend();
        assert!(mirror.resume().is_ok());
        assert!(!mirror.is_starting(), "no window, no tracker, no job");
        // Without a window a region change only remembers the region; stopping twice is fine.
        let region = Region {
            x: 1,
            y: 2,
            w: 3,
            h: 4,
        };
        assert!(mirror.set_region(region).is_ok());
        assert_eq!(mirror.region(), region);
        mirror.stop();
        mirror.stop();
    }
}
