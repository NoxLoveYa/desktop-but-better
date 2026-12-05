//! Live backdrop (opt-in): switching it on and off, the thumbnail mirror under the bubble
//! (`dbb_win::backdrop`), the 60 fps cap, and following the bubble. No window gets a display
//! affinity: the mirror is a window of ours directly under the bubble, so the bubble is never in
//! its pixels.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Instant,
};

use dbb_win::{
    backdrop::{
        BackdropSource, Decision, FrameCap, HideMode, MirrorOptions, Region as LiveRegion,
        SourceContext,
        ThumbnailMirror, Wake,
    },
    clock::qpc_100ns,
    monitor::MonitorInfo,
    window::hwnd_of,
};
use winit::{
    event_loop::{ActiveEventLoop, EventLoopProxy},
    window::Window,
};

use crate::{app::UserEvent, panel::LiveStats, running::Running};

/// The live preview presents at most this many backdrop frames per second.
const LIVE_FPS: u32 = 60;

/// A running live backdrop: the mirror and what the event loop keeps about it.
pub(super) struct Live {
    mirror: ThumbnailMirror,
    cap: FrameCap,
    /// Set by the wake-up, cleared when the frame is taken: the mirror's threads send one
    /// `UserEvent::CaptureReady` per waiting frame, however many frames arrive meanwhile.
    pending: Arc<AtomicBool>,
    /// The cap holds the waiting frame until then (one-shot wake-up of the event loop).
    pub(super) due: Option<Instant>,
    /// The monitor the mirror was started for (its edge is repeated where the region leaves it).
    monitor: MonitorInfo,
    /// The mirror is suspended (the "pause capture" switch): the last frame stays on the glass.
    paused: bool,
    drawn: u64,
    stale: u64,
    last_age_100ns: i64,
}

impl Live {
    /// Freezes or releases the backdrop (the "pause capture" switch).
    fn sync_pause(&mut self, want: bool) {
        if want == self.paused {
            return;
        }
        self.paused = want;
        if want {
            self.mirror.suspend();
        } else if let Err(e) = self.mirror.resume() {
            errln!("live backdrop: resume: {e}");
        }
    }

    /// The numbers the panel shows.
    pub(super) fn stats(&self) -> LiveStats {
        let c = self.mirror.counters();
        LiveStats {
            os_frames: c.os_frames(),
            published: c.published(),
            skipped: c.skipped.load(Ordering::Relaxed),
            clean: c.clean.load(Ordering::Relaxed),
            unchanged: c.unchanged(),
            drawn: self.drawn,
            stale: self.stale,
            last_age: std::time::Duration::from_nanos(self.last_age_100ns.max(0) as u64 * 100),
            paused: self.paused,
        }
    }
}

fn hwnd_int(window: &Window) -> Result<isize, String> {
    hwnd_of(window)
        .map(|h| h.0 as isize)
        .ok_or_else(|| "no Win32 window handle".to_string())
}

impl Running {
    /// The bubble window's rectangle on the virtual desktop: what the mirror delivers.
    fn live_region(&self) -> LiveRegion {
        let (x, y) = self.window_pos();
        let [w, h] = self.window_size();
        LiveRegion { x, y, w, h }
    }

    /// Switches the live backdrop on or off. On: starts the mirror under the bubble. Off:
    /// stops it and takes a fresh snapshot. No display affinity either way; the log shows
    /// `WDA_NONE` on both windows.
    pub(super) fn set_live(
        &mut self,
        on: bool,
        proxy: &EventLoopProxy<UserEvent>,
    ) -> Result<(), String> {
        if on == self.live.is_some() {
            return Ok(());
        }
        if on {
            self.start_live(proxy)?;
            outln!("{}", self.affinity_line("live backdrop on"));
            self.status = "live backdrop on: DWM thumbnail mirror, no display affinity".into();
        } else {
            self.live = None; // stops the mirror
            outln!("{}", self.affinity_line("live backdrop off"));
            if self.snap.monitor().is_none() {
                let monitor = self.monitor_now().ok_or("no monitor under the bubble")?;
                self.snap.grab(monitor)?;
            }
            self.refresh_backdrop("live backdrop switched off");
            self.status = "live backdrop off: snapshot mode".into();
        }
        self.panel.window.request_redraw();
        Ok(())
    }

    pub(super) fn start_live(&mut self, proxy: &EventLoopProxy<UserEvent>) -> Result<(), String> {
        self.live = None; // stops the previous mirror first
        let monitor = self.monitor_now().ok_or("no monitor under the bubble")?;
        let region = self.live_region();
        let pending = Arc::new(AtomicBool::new(false));
        let wake = {
            let (proxy, pending) = (proxy.clone(), pending.clone());
            Wake::new(move || {
                if !pending.swap(true, Ordering::AcqRel) {
                    let _ = proxy.send_event(UserEvent::CaptureReady);
                }
            })
        };
        let glass = hwnd_int(&self.bubble.window)?;
        let ctx = SourceContext {
            monitor,
            glass_hwnd: glass,
            own_windows: vec![
                glass,
                hwnd_int(self.input.window())?,
                hwnd_int(&self.panel.window)?,
            ],
            hide: HideMode::default(),
            wake,
            gpu: None,
            options: MirrorOptions::default(),
            tap: None,
        };
        let mut mirror = ThumbnailMirror::new();
        mirror
            .start(&ctx, region)
            .map_err(|e| format!("live backdrop: {e}"))?;
        outln!(
            "live backdrop: {} on monitor {}x{} at ({}, {}), region {}x{} at ({}, {}), CPU frames, {} fps cap",
            mirror.name(),
            monitor.w,
            monitor.h,
            monitor.x,
            monitor.y,
            region.w,
            region.h,
            region.x,
            region.y,
            LIVE_FPS
        );
        self.live = Some(Live {
            mirror,
            cap: FrameCap::new(LIVE_FPS),
            pending,
            due: None,
            monitor,
            paused: false,
            drawn: 0,
            stale: 0,
            last_age_100ns: 0,
        });
        Ok(())
    }

    /// Applies the "pause capture" switch to the running mirror.
    pub(super) fn live_sync_pause(&mut self) {
        let want = self.settings.pause_capture;
        if let Some(live) = self.live.as_mut() {
            live.sync_pause(want);
        }
    }

    /// Live mode: a frame is waiting in the mirror (or the cap's deadline came).
    pub(crate) fn on_capture(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        let expected = self.live_region();
        let Some(live) = self.live.as_mut() else {
            return Ok(());
        };
        if let Decision::WaitUntil(t) = live.cap.decide(Instant::now()) {
            // Too soon after the last present: one wake-up at the deadline. The frame stays in
            // the mailbox (newer ones replace it) and `pending` stays set, so no more events.
            live.due = Some(t);
            return Ok(());
        }
        live.due = None;
        live.pending.store(false, Ordering::Release);
        let Some(frame) = live.mirror.take() else {
            return Ok(());
        };
        let (region, captured_at) = (frame.region, frame.captured_at);
        let Some(bgra) = frame.into_bgra() else {
            return Ok(());
        };
        if region != expected {
            // Stale: the bubble moved on and a frame of the new region is on its way.
            live.stale += 1;
            live.mirror.recycle(bgra);
            return Ok(());
        }
        live.drawn += 1;
        live.last_age_100ns = qpc_100ns() - captured_at;
        live.cap.presented(Instant::now());
        self.install_backdrop(bgra, [region.w, region.h]);
        // Hand the buffer of the backdrop just replaced back to the mirror.
        let spare = std::mem::take(&mut self.spare);
        let want_pause = self.settings.pause_capture;
        if let Some(live) = self.live.as_mut() {
            live.mirror.recycle(spare);
            // "Pause capture" while the first frame was still on its way: freeze on that frame.
            live.sync_pause(want_pause);
        }
        if !self.shown {
            self.show_first_time();
            // Showing the bubble put it on top of its band: the mirror goes right under it again.
            if let Some(live) = self.live.as_mut() {
                live.mirror.glass_raised();
            }
        }
        self.snapshot_on_live_capture(el)
    }

    /// After a move or resize: read the new rect (snapshot) or point the mirror at it (live),
    /// following the bubble to another monitor.
    pub(super) fn follow_bubble(
        &mut self,
        proxy: &EventLoopProxy<UserEvent>,
    ) -> Result<(), String> {
        self.record_rect();
        if !self.shown {
            return Ok(());
        }
        let Some(monitor) = self.monitor_now() else {
            return Ok(());
        };
        if let Some(live) = &self.live {
            if live.monitor.handle != monitor.handle {
                return self.start_live(proxy);
            }
            let region = self.live_region();
            if let Some(live) = self.live.as_mut() {
                if let Err(e) = live.mirror.set_region(region) {
                    errln!("live backdrop: follow the bubble: {e}");
                    self.status = format!("live backdrop: could not follow the bubble: {e}");
                }
            }
            return Ok(());
        }
        if self.snap.monitor().map(|m| m.handle) != Some(monitor.handle) {
            // The bubble crossed to another monitor: that monitor needs its own snapshot.
            self.refresh_backdrop("monitor change");
        } else {
            self.read_snapshot_region(false);
        }
        Ok(())
    }
}
