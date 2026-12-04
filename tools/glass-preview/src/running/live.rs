//! Live backdrop (opt-in): switching it on and off, the capture session, and following the bubble.

use winit::event_loop::{ActiveEventLoop, EventLoopProxy};

use crate::{app::UserEvent, capture::Capture, running::Running, win};

impl Running {
    /// Switches the live backdrop on or off. On: sets the display affinity and starts a
    /// capture session. Off: removes the affinity at once, stops the session, takes a
    /// fresh snapshot.
    pub(super) fn set_live(
        &mut self,
        on: bool,
        proxy: &EventLoopProxy<UserEvent>,
    ) -> Result<(), String> {
        if on == self.live.is_some() {
            return Ok(());
        }
        if on {
            if !self.no_exclude {
                win::set_capture_exclusion(&self.bubble.window, true)
                    .map_err(|e| format!("SetWindowDisplayAffinity: {e}"))?;
            }
            outln!("{}", self.affinity_line("live backdrop on"));
            self.start_live(proxy)?;
            self.status = "live backdrop on: the bubble has WDA_EXCLUDEFROMCAPTURE".into();
        } else {
            self.live = None; // stops the session
            if let Err(e) = win::set_capture_exclusion(&self.bubble.window, false) {
                self.status = format!("could not remove the display affinity: {e}");
            }
            outln!("{}", self.affinity_line("live backdrop off"));
            if self.snap.monitor().is_none() {
                let monitor = self.monitor_now().ok_or("no monitor under the bubble")?;
                self.snap.grab(monitor)?;
            }
            self.refresh_backdrop("live backdrop switched off");
            self.status = "live backdrop off: snapshot mode, display affinity removed".into();
        }
        self.panel.window.request_redraw();
        Ok(())
    }

    pub(super) fn start_live(&mut self, proxy: &EventLoopProxy<UserEvent>) -> Result<(), String> {
        self.live = None; // stops the previous session first
        let monitor = self.monitor_now().ok_or("no monitor under the bubble")?;
        let region = self.region_on(&monitor);
        let proxy = proxy.clone();
        let capture = Capture::start(monitor, region, self.settings.pause_capture, move || {
            let _ = proxy.send_event(UserEvent::CaptureReady);
        })?;
        outln!(
            "live capture: monitor {}x{} at ({}, {}) | border hidden: {} | cursor hidden: {} | dirty regions: {}",
            monitor.w,
            monitor.h,
            monitor.x,
            monitor.y,
            capture.info.border_hidden,
            capture.info.cursor_hidden,
            capture.info.dirty_regions
        );
        self.live = Some(capture);
        Ok(())
    }

    /// Live mode: a new rect arrived.
    pub(crate) fn on_capture(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        let Some(live) = &self.live else {
            return Ok(());
        };
        let Some(captured) = live.take() else {
            return Ok(());
        };
        let expected = self.region_on(&live.info.monitor);
        if captured.region != expected {
            // Stale: the bubble moved on and a fresh rect is on its way.
            live.recycle(captured.bgra);
            return Ok(());
        }
        let size = [captured.region.w, captured.region.h];
        self.install_backdrop(captured.bgra, size);
        if !self.shown {
            self.show_first_time();
        }
        self.snapshot_on_live_capture(el)
    }

    /// After a move or resize: read the new rect (snapshot) or point the capture at it
    /// (live), following the bubble to another monitor.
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
            if live.info.monitor.handle == monitor.handle {
                live.set_region(self.region_on(&monitor));
                return Ok(());
            }
            return self.start_live(proxy);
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
