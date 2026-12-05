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
//! A job is made for a region: the feed it made is adopted only if the mirror still wants a session of that region
//! (a suspend followed by a resume while it ran changes nothing, a resize or a stop does), and dropped otherwise. The
//! capture device and the ring survive the sessions of one mirror ([`FeedKeep`]).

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
    fidelity::hwnd as hwnd_of,
    feed::{FeedKeep, FeedParams, Steps, WindowFeed},
    frame::BackdropFrame,
    geometry::Region,
    mirror_window::{create_window, position},
    options::MirrorOptions,
    share::{GpuHandles, RingStats},
    source::{BackdropSource, HideMode, SourceContext, SourceCounters, Wake},
    tap::FrameTap,
    tracker::{Command, ThumbTracker, TrackerShared, TrackerStats},
    win_events::WinEventWatcher,
};
use crate::{
    clock::dwm_flush,
    monitor::MonitorInfo,
    window::{hide, HideMethod},
};

/// How long a job waits for the tracker to finish a command.
const ACK_TIMEOUT: Duration = Duration::from_millis(500);

/// A change of size needs a new capture session; a pure move does not.
fn is_resize(old: Region, new: Region) -> bool {
    (old.w, old.h) != (new.w, new.h)
}
/// A finished job's feed is adopted when a session is still wanted, none runs and the ring of the job has the size of
/// the region now (a move needs no new session, a suspend followed by a resume while the job ran needs no second one).
fn job_is_current(job: Region, now: Region, want_feed: bool, has_feed: bool) -> bool {
    want_feed && !has_feed && !is_resize(job, now)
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
    cancelled: Arc<AtomicBool>,
}

/// What a worker thread made.
struct JobDone {
    /// The region the capture session was made for.
    region: Region,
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
}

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
    /// The capture session is wanted (false while suspended).
    want_feed: bool,
    job: Option<Job>,
    /// The capture device and ring between sessions; with the worker while a job runs.
    keep: Option<FeedKeep>,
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
            want_feed: false,
            job: None,
            keep: Some(FeedKeep::default()),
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

    /// The tracker's WinEvent callback counters; `None` before `start` or before the first job is done.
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

    /// Stops the capture session.
    fn stop_feed(&mut self) {
        if let Some(mut feed) = self.feed.take() {
            feed.stop();
        }
    }

    /// Posts an acknowledged command to the tracker without waiting for it. Nothing when the tracker does not exist
    /// yet: the job that makes it finds the facts as they are then (see `adopt_tracking`).
    fn post(&mut self, command: Command) {
        if let Some(t) = self.tracking.as_ref() {
            t.watcher.post(command.code());
            self.tracker_commands += 1;
        }
    }

    /// Starts a job that makes the capture session again, when one is wanted, none runs and the tracker exists.
    fn ensure_job(&mut self) {
        if self.job.is_some() || !self.want_feed || self.feed.is_some() || self.tracking.is_none() {
            return;
        }
        let (Some(hwnd), Some(cfg), Some(shared)) = (self.hwnd, self.feed_config.clone(), self.shared.clone()) else {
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
            cancelled: Arc::new(AtomicBool::new(false)),
        };
        self.spawn(spec);
    }

    fn spawn(&mut self, spec: JobSpec) {
        let (tx, rx) = mpsc::channel();
        let cancelled = spec.cancelled.clone();
        let wake = spec.cfg.wake.clone();
        let spawned = thread::Builder::new().name("mirror-start".into()).spawn(move || {
            let done = run_job(spec);
            // The receiver is gone when the mirror was stopped: the value is dropped here, on this thread.
            let _ = tx.send(done);
            wake.call();
        });
        match spawned {
            Ok(_) => self.job = Some(Job { rx, cancelled }),
            Err(e) => log::warn!("mirror: cannot start the worker thread: {e}"),
        }
    }

    /// Takes the result of a finished job, if one finished: the tracker thread, the capture session. `None` while
    /// nothing finished (also when nothing was started asynchronously). `Some(Err)` when the start failed: stop the
    /// source. Never blocks; call it when the wake-up of [`SourceContext::wake`] comes and at the owner's deadline.
    pub fn poll_start(&mut self) -> Option<Result<()>> {
        let received = self.job.as_ref()?.rx.try_recv();
        let done = match received {
            Ok(done) => done,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                self.job = None;
                return Some(Err(BackdropError::Missing("the start worker ended early")));
            }
        };
        self.job = None;
        Some(self.adopt(done))
    }

    /// Makes the first job and waits for it (what [`BackdropSource::start`] does).
    fn wait_start(&mut self) -> Result<()> {
        while let Some(job) = self.job.as_ref() {
            let done = job.rx.recv().map_err(|_| BackdropError::Missing("the start worker ended early"))?;
            self.job = None;
            self.adopt(done)?;
        }
        Ok(())
    }

    fn adopt(&mut self, done: JobDone) -> Result<()> {
        self.keep = Some(done.keep);
        let steps = done.steps;
        if !steps.0.is_empty() {
            log::info!("mirror start (worker thread): {}", steps.describe());
            self.last_steps = steps;
        }
        if let Some(tracking) = done.tracking {
            self.adopt_tracking(tracking.map(|w| w.0)?);
        }
        let current = job_is_current(done.region, self.region, self.want_feed, self.feed.is_some());
        match done.feed {
            Some(Ok(feed)) if current => self.feed = Some(feed.0),
            // Made for a state that is gone (suspended, resized, stopped meanwhile): dropped.
            Some(Ok(mut feed)) => feed.0.stop(),
            Some(Err(e)) if current => return Err(e),
            Some(Err(e)) => log::debug!("mirror: a capture start for a past state failed: {e}"),
            None => {}
        }
        self.ensure_job();
        Ok(())
    }

    /// The tracker thread exists now: tell it what changed since it was made.
    fn adopt_tracking(&mut self, watcher: WinEventWatcher) {
        let Some(shared) = self.shared.clone() else { return };
        self.tracking = Some(Tracking { watcher });
        let wanted = *shared.region.lock().unwrap_or_else(|p| p.into_inner());
        let laid = *shared.laid_out.lock().unwrap_or_else(|p| p.into_inner());
        if wanted != laid {
            self.post(Command::Region);
        }
        if !self.want_feed {
            // Suspended while the tracker was being made.
            self.post(Command::Pause);
        }
    }

    /// The part of a start that must run on the UI thread, and the first job.
    fn start_inner(&mut self, ctx: &SourceContext, region: Region) -> Result<()> {
        let hwnd = create_window(region, ctx.hide)?;
        self.hwnd = Some(hwnd);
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
            cancelled: Arc::new(AtomicBool::new(false)),
        };
        self.spawn(spec);
        if self.job.is_none() {
            return Err(BackdropError::Missing("the start worker could not be made"));
        }
        Ok(())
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

/// The worker: what a start costs, off the UI thread. The first job also makes the tracker thread (its first window
/// list is the slow part), the others wait for the tracker to have finished the commands the UI thread posted.
fn run_job(spec: JobSpec) -> JobDone {
    let JobSpec { hwnd, region, shared, tracker, ack, cfg, counters, mut keep, cancelled } = spec;
    let mut steps = Steps::default();
    let mut tracking = None;
    // A stopped mirror does not wait for its worker: every slow step checks the flag first.
    let stopped = || cancelled.load(Ordering::Acquire);
    // Thumbnails reach the mirror at the next DWM frame: a session that starts before that would deliver an empty
    // first frame.
    if let Some(t) = tracker {
        steps.time("dwm flush (window)", dwm_flush);
        if stopped() {
            return JobDone { region, tracking: None, feed: None, keep, steps };
        }
        let started = steps.time("tracker thread", || start_tracking(t, shared.clone()));
        match started {
            Ok(watcher) => tracking = Some(Ok(WatcherBox(watcher))),
            Err(e) => return JobDone { region, tracking: Some(Err(e)), feed: None, keep, steps },
        }
        if !stopped() {
            steps.time("dwm flush (thumbnails)", dwm_flush);
        }
    } else {
        if !steps.time("tracker ack", || shared.wait_ack(ack, ACK_TIMEOUT)) {
            log::warn!("mirror: the tracker did not finish its commands in time; the session starts anyway");
        }
        if !stopped() {
            steps.time("dwm flush (thumbnails)", dwm_flush);
        }
    }
    let feed = if stopped() {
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
        };
        Some(WindowFeed::start(params, counters, &mut keep, &mut steps).map(FeedBox))
    };
    JobDone { region, tracking, feed, keep, steps }
}

/// The tracker thread: WinEvent hooks and the thumbnails. It lays out for the region of `shared` as it is when the
/// thread builds its first list.
fn start_tracking(spec: TrackerSpec, shared: Arc<TrackerShared>) -> Result<WinEventWatcher> {
    let TrackerSpec { mirror, own, options, refresh_hz } = spec;
    WinEventWatcher::start(move || {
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
    /// * **New size**: a new capture session (the GPU ring's textures have the size of the
    ///   region), started by a job that waits for the tracker and one `DwmFlush`. The next frame has the new region.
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
        let flags = if resized {
            SWP_NOACTIVATE
        } else {
            SWP_NOACTIVATE | SWP_NOSIZE
        };
        // SAFETY: plain call with window handles by value.
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                Some(hwnd_of(self.glass)),
                x,
                y,
                region.w as i32,
                region.h as i32,
                flags,
            )
        };
        if let Some(shared) = self.shared.as_ref() {
            *shared.region.lock().unwrap_or_else(|p| p.into_inner()) = region;
        }
        self.post(Command::Region);
        if resized {
            // A running job (or session) was made for the old size (`job_is_current`).
            self.stop_feed();
            // Suspended: `resume` starts a session for `self.region`.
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
        // The capture session first (no more frames, the pool thread is gone when it returns),
        // then the thumbnails: with nothing registered DWM has nothing to update for the mirror. The tracker is not
        // waited for: its commands run in the order they were posted.
        if !self.want_feed && self.feed.is_none() {
            return;
        }
        self.want_feed = false;
        self.stop_feed();
        self.post(Command::Pause);
    }

    /// Posts `Resume` and makes the capture session again on a worker: the UI thread waits for nothing. The first
    /// frame arrives through the wake-up.
    fn resume(&mut self) -> Result<()> {
        if self.want_feed {
            return Ok(());
        }
        self.want_feed = true;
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
            t.watcher.stop();
        }
        if let Some(hwnd) = self.hwnd.take() {
            // SAFETY: the window was created by this source, on this thread.
            let _ = unsafe { DestroyWindow(hwnd) };
        }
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
    fn only_a_change_of_size_needs_a_new_session() {
        let a = Region { x: 0, y: 0, w: 300, h: 60 };
        assert!(!is_resize(a, Region { x: 50, y: -8, ..a }));
        assert!(is_resize(a, Region { w: 301, ..a }));
        assert!(is_resize(a, Region { h: 59, ..a }));
    }

    #[test]
    fn a_job_is_adopted_unless_its_session_is_no_longer_wanted() {
        let a = Region { x: 0, y: 0, w: 300, h: 60 };
        assert!(job_is_current(a, a, true, false));
        // A suspend and a resume while the job ran leave the same want: no wasted start.
        assert!(job_is_current(a, a, true, false));
        // Suspended (or stopped) at the end, a session already running, or another size: dropped.
        assert!(!job_is_current(a, a, false, false));
        assert!(!job_is_current(a, a, true, true));
        assert!(!job_is_current(a, Region { w: 301, ..a }, true, false));
        // A move keeps the size: the ring of the job still fits.
        assert!(job_is_current(a, Region { x: 40, y: -8, ..a }, true, false));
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
        let handles = GpuHandles { device: gpu.device.clone() };
        let monitor = crate::monitor::monitor_at(0, 0).expect("a monitor");
        let region = Region { x: monitor.x + 100, y: monitor.y + 100, w: 550, h: 225 };
        let glass = crate::backdrop::mirror_window::create_hidden_window(region).expect("a window to stack under");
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
            thread::sleep(Duration::from_millis(200));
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
        assert!(grown <= 4, "{grown} handles left behind by {rounds} mirrors");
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
        let region = Region { x: 1, y: 2, w: 3, h: 4 };
        assert!(mirror.set_region(region).is_ok());
        assert_eq!(mirror.region(), region);
        mirror.stop();
        mirror.stop();
    }
}
