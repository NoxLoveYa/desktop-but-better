//! The start of a mirror: the jobs on worker threads, adopting what they made, and the stop in the background.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, TryRecvError},
        Arc,
    },
    thread,
};

use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, SetLayeredWindowAttributes, ShowWindow, LWA_ALPHA, SW_SHOWNOACTIVATE,
};

use super::{
    feed_may_go_live, need_of, FeedBox, FeedConfig, Job, JobDone, JobSpec, Need, ThumbnailMirror,
    TrackerSpec, Tracking, WatcherBox, ACK_TIMEOUT, PARKED_SIZE,
};
use crate::{
    backdrop::{
        error::{win32, BackdropError, Result},
        feed::{FeedKeep, FeedParams, Steps, WindowFeed},
        geometry::Region,
        holders::WorkerGuard,
        mirror_window::create_window,
        source::{BackdropSource, HideMode, SourceContext},
        tracker::{Command, ThumbTracker, TrackerShared},
        win_events::{Scope, WinEventWatcher},
    },
    clock::dwm_flush,
    window::{hide, HideMethod},
};

impl ThumbnailMirror {
    /// Starts the job the feed needs for the region (a session, or the wait for the thumbnails of a parked one), when
    /// none runs, a session is wanted and the tracker exists.
    pub(super) fn ensure_job(&mut self) {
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
        // The job (also a cancelled one, which nobody waits for) may hold the glass device until it ends: counted, and
        // the app told when it is over (`holders`).
        let counted = WorkerGuard::new();
        let spawned = thread::Builder::new()
            .name("mirror-start".into())
            .spawn(move || {
                let _counted = counted;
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
    pub(super) fn wait_start(&mut self) -> Result<()> {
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
    /// made. The thread's handle comes back (`None` when there was nothing to end, or no thread): a process that ends
    /// joins it for a short time, so it does not unload DLLs under a thread that still runs.
    pub fn stop_in_background(&mut self) -> Option<thread::JoinHandle<()>> {
        self.want_feed = false;
        if let Some(job) = self.job.take() {
            job.cancelled.store(true, Ordering::Release);
        }
        let feed = self.feed.take().map(FeedBox);
        let tracking = self.tracking.take().map(|t| WatcherBox(t.watcher));
        let mut handle = None;
        if feed.is_some() || tracking.is_some() {
            // The pieces travel in a cell the closure owns, so a failed spawn can still end them here.
            let cell = Arc::new(std::sync::Mutex::new(Some((feed, tracking))));
            let thread_cell = cell.clone();
            let counted = WorkerGuard::new();
            let spawned = thread::Builder::new()
                .name("mirror-stop".into())
                .spawn(move || {
                    let _counted = counted;
                    let taken = thread_cell.lock().unwrap_or_else(|p| p.into_inner()).take();
                    if let Some((feed, tracking)) = taken {
                        end_pieces(feed, tracking);
                    }
                });
            match spawned {
                Ok(h) => handle = Some(h),
                Err(_) => {
                    let taken = cell.lock().unwrap_or_else(|p| p.into_inner()).take();
                    if let Some((feed, tracking)) = taken {
                        end_pieces(feed, tracking);
                    }
                }
            }
        }
        if let Some(hwnd) = self.hwnd.take() {
            // SAFETY: the window was created by this source, on this thread.
            let _ = unsafe { DestroyWindow(hwnd) };
        }
        handle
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
            cancelled: cancelled.clone(),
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

/// Ends a tracker thread that `stop_within` could not end in time, on a thread of its own (the `WinEventWatcher::stop` of
/// that thread waits for the tracker at most a few seconds and lets go of it after that).
pub(super) fn finish_stop_in_background(watcher: WinEventWatcher) {
    // The watcher travels in a cell the closure owns, so a failed spawn can still end it here.
    let cell = Arc::new(std::sync::Mutex::new(Some(WatcherBox(watcher))));
    let thread_cell = cell.clone();
    // Not a `WorkerGuard`: this thread holds the watcher only, no GPU object, so the device does not wait for it.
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
