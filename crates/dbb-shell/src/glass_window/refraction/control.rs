//! `impl GlassWindow`: what the app tells the window about refraction (setters and getters), and how the window follows
//! the facts (mode inputs, the source's region).

use std::time::Instant;

use dbb_win::{
    backdrop::{BackdropSource, Region},
    monitor::MonitorInfo,
};

use super::geometry::{clamp_to_strip, grow_for, region_of};
use crate::glass_window::{
    mode::{Failure, Phase},
    GlassWindow,
};

impl GlassWindow {
    // --- what the app tells the window ------------------------------------------------------------------------------

    /// `glass.mode` and the environment: `setting` is "refraction is on", `env_ok` is false under transparency off, high
    /// contrast or energy saver.
    pub fn set_refraction(&mut self, setting: bool, env_ok: bool) {
        if (self.refraction.setting, self.refraction.env_ok) != (setting, env_ok) {
            self.refraction.setting = setting;
            self.refraction.env_ok = env_ok;
            self.refraction_sync();
        }
    }

    /// A fullscreen app covers (or stops covering) the monitor of this window: option B while it runs.
    pub fn set_fullscreen(&mut self, on: bool) {
        if self.refraction.fullscreen != on {
            self.refraction.fullscreen = on;
            self.refraction_sync();
        }
    }

    /// A source exists, running or suspended: its session is what a pool keeps for the next popup.
    pub fn has_source(&self) -> bool {
        self.refraction.source.is_some()
    }

    /// The monitor the window is on, for the source. A running source for another monitor is started again.
    pub fn set_monitor(&mut self, monitor: Option<MonitorInfo>) {
        if self.refraction.monitor == monitor {
            return;
        }
        self.refraction.monitor = monitor;
        self.restart_for_monitor();
        self.refraction_sync();
    }

    /// The window is a strip along the top of its monitor (the top bar): the source takes the monitor cut to it
    /// ([`clamp_to_strip`]).
    pub fn set_strip_only(&mut self, on: bool) {
        if self.refraction.strip_only != on {
            self.refraction.strip_only = on;
            self.restart_for_monitor();
            self.refraction_sync();
        }
    }

    /// The monitor the source is made for: the window's, cut to the strip for a top bar.
    pub(super) fn source_monitor_for(&self) -> Option<MonitorInfo> {
        let m = self.refraction.monitor?;
        Some(if self.refraction.strip_only {
            clamp_to_strip(m, self.rect)
        } else {
            m
        })
    }

    /// Makes a running source again when the monitor it was started for is not the one wanted now. Without a monitor
    /// there is nothing to start for: `refraction_sync` stops the source (`ready` goes false). With one, the source is
    /// made again for it: stopped without a failure, started at once when still wanted.
    fn restart_for_monitor(&mut self) {
        let wanted = self.source_monitor_for();
        if self.refraction.source.is_some()
            && self.refraction.source_monitor != wanted
            && wanted.is_some()
        {
            log::info!(
                "refraction {:#x}: the monitor changed, the source starts again",
                self.hwnd()
            );
            let now = Instant::now();
            let actions = self.refraction.machine.restart(now);
            self.run(actions, now);
        }
    }

    /// A dock animation draws a frame at every compositor frame while it runs (`on`): a backdrop frame that arrives
    /// then is only uploaded, and the animation's frame presents it. `false` when it ended.
    pub fn set_animating(&mut self, on: bool) {
        self.refraction.animating.set(on, Instant::now());
    }

    /// A retry trigger (unlock, display change, a system change): a failed source starts again.
    pub fn retry_refraction(&mut self) {
        // A lost device cannot take a source (its textures would live on it and hold it): the render of it goes, and the
        // retry that follows the new device (`refresh`) starts the source.
        self.check_device();
        if crate::glass_window::device_lost() {
            return;
        }
        let now = Instant::now();
        let actions = self.refraction.machine.retry(now);
        self.run(actions, now);
        self.refraction_sync();
    }

    /// The scheme in use changed because the backdrop did (the app redraws what depends on it). Cleared by the call.
    pub fn take_look_changed(&mut self) -> bool {
        std::mem::take(&mut self.refraction.look_changed)
    }

    /// The next instant [`on_backdrop_deadline`](Self::on_backdrop_deadline) must run; `None` while nothing waits.
    pub fn backdrop_deadline(&self) -> Option<Instant> {
        self.refraction.deadline()
    }

    // --- following the facts ----------------------------------------------------------------------------------------

    /// The growth of the region for the pieces now, and for the piece the window keeps its source for (`keep_glass`).
    pub(super) fn grow_now(&self) -> u32 {
        grow_for(
            &self.look,
            self.content.pieces.iter().chain(self.keep.as_ref()),
            self.dpi,
        )
    }

    /// The region the source should deliver now, from the window and the pieces; `None` without a source. Its growth is
    /// the running session's unless the glass needs more or far less ([`session_grow`](Self::session_grow)): a margin
    /// change from the blur or the appearance is not a new session.
    pub(super) fn wanted_region(&mut self, now: Instant) -> Option<(Region, u32)> {
        if !self.refraction.machine.has_source() {
            return None;
        }
        let grow = self.session_grow(now);
        Some((region_of(self.rect, grow), grow))
    }

    /// Keeps the source's region on the window: a move retargets it, a new size makes refraction hand over again.
    pub(super) fn follow_region(&mut self, now: Instant) {
        // A paused source (a fullscreen app, a dock slide) is not moved: it follows the window when it resumes.
        if matches!(self.refraction.machine.phase(), Phase::Paused) {
            return;
        }
        // A top bar that changed height: the strip the source treats as the backdrop changed with it.
        self.restart_for_monitor();
        let Some((region, grow)) = self.wanted_region(now) else {
            return;
        };
        let Some(old) = self.refraction.region else {
            return;
        };
        if old == region {
            return;
        }
        let resized = (old.w, old.h) != (region.w, region.h);
        self.refraction.region = Some(region);
        self.refraction.grow = grow;
        let Some(source) = self.refraction.source.as_mut() else {
            return;
        };
        if let Err(e) = source.set_region(region) {
            log::warn!(
                "refraction {:#x}: the source cannot follow the window: {e}",
                self.hwnd()
            );
            let actions = self.refraction.machine.fail(Failure::SourceError);
            self.run(actions, now);
            return;
        }
        if resized {
            self.note_session(1);
            let actions = self.refraction.machine.region_resized(now);
            self.run(actions, now);
            self.note_worker(now);
        }
    }
}
