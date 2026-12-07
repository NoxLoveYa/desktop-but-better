//! `impl GlassWindow`: the source's wake-ups and deadlines, and making, resuming and stopping the source.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

use dbb_win::backdrop::{
    BackdropSource, HideMode, MirrorOptions, SourceContext, ThumbnailMirror, Wake,
};

use super::{geometry::region_of, hold::bucket_grow, throttle::Go, SLACK};
use crate::glass_window::{
    mode::{Failure, Phase},
    GlassWindow,
};
use dbb_glass::SchemeState;

/// The removal of a capture device was logged and its retry has not run yet: every window's source is told, one line.
static CAPTURE_REMOVAL_LOGGED: AtomicBool = AtomicBool::new(false);

/// The retry that follows a capture device removal ran: the next removal is logged again.
pub fn rearm_removal_log() {
    CAPTURE_REMOVAL_LOGGED.store(false, Ordering::Release);
}

impl GlassWindow {
    // --- the source wakes the thread ---------------------------------------------------------------------------------

    /// The source has a frame (or its capture closed). Draws it now, or leaves it in the source's mailbox for the one
    /// deadline of the 60 fps cap.
    pub fn on_backdrop_wake(&mut self) {
        let now = Instant::now();
        if !self.poll_source_start(now) {
            return;
        }
        let Some(source) = self.refraction.source.as_ref() else {
            return;
        };
        if source.counters().is_closed() {
            // A removed capture device is not a closed capture: the driver reset, so nothing waits for an unlock. The
            // app is asked for a retry (the source starts on a new capture device) once the source is stopped. The
            // glass device is not touched: its own watch tells when that one goes.
            let counters = source.counters();
            let removed = counters.device_removed.load(Ordering::Acquire);
            let reason = counters.removed_reason.load(Ordering::Acquire);
            if removed {
                // All the sources of the device are told at once: said once, until the retry has run.
                if !CAPTURE_REMOVAL_LOGGED.swap(true, Ordering::AcqRel) {
                    log::warn!(
                        "GPU device removed (capture device, reason {}): the sources start again on a new one",
                        dbb_win::gpu_watch::reason_text(windows::core::HRESULT(reason))
                    );
                }
            } else {
                log::warn!("refraction {:#x}: the capture closed (secure desktop or the mirror window went away)", self.hwnd());
            }
            let actions = self.refraction.machine.fail(Failure::CaptureClosed);
            self.run(actions, now);
            if removed {
                crate::msgs::post_retry_refraction();
            }
            return;
        }
        // The wake-up is the process's, not this window's: a window whose source has no frame waiting has nothing to do
        // (and must not start a frame-cap deadline for one).
        if !source.has_frame() {
            return;
        }
        match self.refraction.machine.phase() {
            Phase::Starting { .. } => self.take_and_draw(now),
            Phase::Live => {
                if self.refraction.pace.request(now) == Go::Now {
                    self.take_and_draw(now);
                }
            }
            // A suspended or absent source delivers nothing; a frame that raced the suspension is dropped.
            Phase::Paused | Phase::Dwm => {}
        }
    }

    /// Adopts what the source's start worker made. `false` when the start failed (the source is stopped, option B stays).
    fn poll_source_start(&mut self, now: Instant) -> bool {
        let Some(source) = self.refraction.source.as_mut() else {
            return true;
        };
        let polled = source.poll_start();
        let again = source.is_starting();
        match polled {
            Some(Err(e)) => {
                log::warn!("refraction {:#x}: the source did not start: {e}; option B stays until the next trigger", self.hwnd());
                let actions = self.refraction.machine.fail(Failure::SourceError);
                self.run(actions, now);
                false
            }
            // The worker is done (another one may have followed it): the wait for a first frame runs from here.
            Some(Ok(())) => {
                if again {
                    self.refraction.machine.worker_started(now);
                } else {
                    self.refraction.machine.worker_done(now);
                }
                true
            }
            None => true,
        }
    }

    /// A start, a resume or a new region size made the source start a worker: the first-frame wait is for it.
    pub(super) fn note_worker(&mut self, now: Instant) {
        if self
            .refraction
            .source
            .as_ref()
            .is_some_and(ThumbnailMirror::is_starting)
        {
            self.refraction.machine.worker_started(now);
        }
    }

    /// A deadline of [`backdrop_deadline`](Self::backdrop_deadline) passed.
    pub fn on_backdrop_deadline(&mut self) {
        let now = Instant::now();
        if !self.poll_source_start(now) {
            return;
        }
        self.expire_parked(now);
        if self
            .refraction
            .shrink_deadline()
            .is_some_and(|d| now + SLACK >= d)
        {
            self.follow_region(now);
        }
        let actions = self.refraction.machine.tick(now);
        if !actions.is_empty() {
            log::warn!(
                "refraction {:#x}: no frame from the source in time; option B stays",
                self.hwnd()
            );
            self.run(actions, now);
        }
        if self.refraction.pace.take_due(now) {
            self.take_and_draw(now);
        }
        // A frame uploaded during a dock animation whose next tick never came.
        if self.refraction.animating.take_due(now) && self.refraction.live() {
            self.draw_frame();
        }
        if self.refraction.fade_due.is_some_and(|d| now + SLACK >= d) {
            self.step_fade(now);
        }
        if self.refraction.luma_gate.take_due(now) {
            self.refraction.luma_gate.done(now);
            self.measure_scheme(now);
        }
        if self.refraction.read_due.is_some_and(|d| now + SLACK >= d) {
            self.poll_luma(now);
        }
        if self.refraction.hide_due.is_some_and(|d| now + SLACK >= d) {
            self.hide_sprites();
        }
        if self.refraction.leave_due.is_some_and(|d| now + SLACK >= d) {
            self.leave_overlay();
        }
    }

    /// Makes the mirror under this window and starts it; the window keeps showing option B.
    pub(super) fn start_source(&mut self, now: Instant) {
        // A bar's source parked when `glass.mode` left refraction is resumed, not made again.
        if self.adopt_parked(now) {
            return;
        }
        // A render on a lost device is no place for a source either: it would hold the old device (the replacement waits
        // for every holder) and its textures are dead.
        let (Some(monitor), Some(render)) = (
            self.source_monitor_for(),
            self.render.as_ref().filter(|r| !r.is_lost()),
        ) else {
            let actions = self.refraction.machine.fail(Failure::SourceError);
            self.run(actions, now);
            return;
        };
        // In buckets, so a later change of the blur or appearance mostly fits the session it has.
        let grow = bucket_grow(self.grow_now());
        let region = region_of(self.rect, grow);
        let ctx = SourceContext {
            monitor,
            glass_hwnd: self.hwnd(),
            own_windows: self.hwnds().to_vec(),
            hide: HideMode::Cloak,
            wake: Wake::new(crate::msgs::post_backdrop),
            gpu: Some(render.gpu_handles()),
            // The capture keeps its default `MinUpdateInterval` (1 ms): any interval near the refresh period drops about
            // one frame in five (LB2, `dbb_win::backdrop::feed`), and one longer than it beats against the display
            // (1/60 s on a 120 or 144 Hz monitor delivered about 48 fps). The 60 fps pace is `pace` (`FrameCap`); the
            // frames the source delivers beyond it coalesce in its mailbox and share one wake-up.
            options: MirrorOptions {
                skip_own_process: self.refraction.popup,
                ..MirrorOptions::default()
            },
            tap: None,
        };
        let mut mirror = ThumbnailMirror::new();
        // Only the mirror window is made here; the tracker, the capture device, the ring and the session are made on a
        // worker, which wakes the app when it is done (`poll_source_start`). The first-frame deadline covers a worker
        // that never answers.
        let hwnd = self.hwnd();
        let started = crate::trace::timed_with(
            || format!("refraction {hwnd:#x}: source start (UI thread)"),
            || mirror.start_async(&ctx, region),
        );
        match started {
            Ok(()) => {
                log::info!(
                    "refraction {:#x}: source starting, region {}x{} (grow {grow})",
                    self.hwnd(),
                    region.w,
                    region.h
                );
                if crate::trace::enabled() {
                    crate::trace::gpu::watch_source(self.hwnd(), &mirror.counters());
                }
                self.refraction.source = Some(mirror);
                self.refraction.source_monitor = Some(monitor);
                self.refraction.region = Some(region);
                self.refraction.grow = grow;
                self.refraction.smaller = None;
                self.refraction.stats.started += 1;
                self.note_session(0);
                self.refraction.scheme = SchemeState::new(self.app_look.scheme);
                self.note_worker(now);
            }
            Err(e) => {
                log::warn!("refraction {:#x}: the source did not start: {e}; option B stays until the next trigger", self.hwnd());
                let actions = self.refraction.machine.fail(Failure::SourceError);
                self.run(actions, now);
            }
        }
    }

    pub(super) fn resume_source(&mut self, now: Instant) {
        // The window may have moved or changed size while the source was suspended (a fullscreen app, a dock slide): the
        // session starts for the region it has now, not for the old one and then again.
        let wanted = self.wanted_region(now);
        let old = self.refraction.region;
        let Some(source) = self.refraction.source.as_mut() else {
            let actions = self.refraction.machine.fail(Failure::SourceError);
            self.run(actions, now);
            return;
        };
        if let Some((region, grow)) = wanted {
            if let Err(e) = source.set_region(region) {
                log::warn!(
                    "refraction {:#x}: the source cannot follow the window: {e}",
                    self.hwnd()
                );
            }
            self.refraction.region = Some(region);
            self.refraction.grow = grow;
            if old.is_some_and(|o| (o.w, o.h) != (region.w, region.h)) {
                self.note_session(1);
            }
        }
        let Some(source) = self.refraction.source.as_mut() else {
            return;
        };
        if let Err(e) = source.resume() {
            log::warn!(
                "refraction {:#x}: the source did not resume: {e}",
                self.hwnd()
            );
            let actions = self.refraction.machine.fail(Failure::SourceError);
            self.run(actions, now);
            return;
        }
        self.note_worker(now);
    }

    /// What the source counted, for the log when it ends. Which windows were behind the glass is not logged at info
    /// (class names and rectangles say what the user was doing): [`describe_windows`](Self::describe_windows) at debug.
    pub(super) fn describe_source(&self) -> String {
        let Some(source) = self.refraction.source.as_ref() else {
            return String::new();
        };
        let c = source.counters();
        let o = std::sync::atomic::Ordering::Relaxed;
        let behind = source
            .tracker()
            .and_then(|t| t.last_list.lock().ok().map(|list| list.len()))
            .unwrap_or(0);
        format!(
            "os frames {}, published {}, clean {} (same pixels {}, {} unchecked), skipped {}, size mismatches {}; drawn {}, stale {}; {behind} windows behind",
            c.os_frames.load(o),
            c.published.load(o),
            c.clean.load(o),
            c.unchanged.load(o),
            c.recheck_skipped.load(o),
            c.skipped.load(o),
            c.size_mismatch.load(o),
            self.refraction.stats.drawn,
            self.refraction.stats.stale,
        )
    }

    /// The windows the source shows behind the glass (class, size, place): debug level only, for a developer who asks.
    pub(super) fn describe_windows(&self) -> String {
        use dbb_win::backdrop::windows_set::class_name;
        self.refraction
            .source
            .as_ref()
            .and_then(ThumbnailMirror::tracker)
            .and_then(|t| {
                t.last_list.lock().ok().map(|list| {
                    list.iter()
                        .map(|w| {
                            format!(
                                "{:#x} {} {}x{} at {},{}",
                                w.hwnd,
                                class_name(w.hwnd),
                                w.rect.width(),
                                w.rect.height(),
                                w.rect.left,
                                w.rect.top
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("; ")
                })
            })
            .unwrap_or_default()
    }
}
