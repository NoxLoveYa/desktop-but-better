//! Applying settings: the scheme (light/dark veil) that follows the backdrop, `apply_settings` after
//! any change, the window resize around the glass centre, the panel's actions and the frame export.

use std::{path::PathBuf, time::Instant};

use dbb_glass::{scheme, Shape};
use winit::event_loop::EventLoopProxy;

use crate::{
    app::UserEvent,
    gfx::{self, window_size},
    panel::Action,
    pixels::save_png,
    report::utc_stamp,
    running::Running,
    settings::{self, Card},
};

impl Running {
    /// Measures the backdrop under the glass and lets the scheme follow. Called when the
    /// backdrop, the test card or the glass shape changed, never per frame. A flat test card
    /// is its own backdrop; the probe is not a backdrop at all.
    pub(super) fn scheme_measure(&mut self) {
        let card = self.settings.card;
        if card == Card::Probe {
            return;
        }
        let luma = match card.level() {
            Some(level) => Some(level),
            None => self.backdrop.as_ref().and_then(|b| {
                scheme::mean_luma(&b.bgra, b.size, Shape::from_params(&self.settings.glass))
            }),
        };
        if let Some(luma) = luma {
            self.scheme.measure(luma);
        }
        self.scheme_retarget();
    }

    /// Points the scheme at what the mode asks for (a flip starts a cross-fade) and mirrors
    /// the value into the glass parameters. No GPU write: returns `(fade started, value
    /// changed)` and the caller writes the uniforms once.
    fn scheme_follow_mode(&mut self) -> (bool, bool) {
        let started = self
            .scheme
            .retarget(self.settings.scheme_mode, Instant::now());
        (started, self.mirror_scheme_value())
    }

    /// Copies the scheme being drawn into the glass parameters; true when it differed.
    fn mirror_scheme_value(&mut self) -> bool {
        let value = self.scheme.value();
        if (self.settings.glass.scheme - value).abs() > 1e-6 {
            self.settings.glass.scheme = value;
            return true;
        }
        false
    }

    /// `scheme_follow_mode` plus the uniform write and the redraw it calls for.
    pub(super) fn scheme_retarget(&mut self) {
        let (started, changed) = self.scheme_follow_mode();
        if changed {
            self.bubble.scene.sync(&self.gfx, &self.settings);
            self.panel_stats_changed();
        }
        if started {
            self.bubble.window.request_redraw();
        }
    }

    /// Advances a running cross-fade to now and writes the new value (one uniform write).
    /// Called at the start of every bubble frame attempt, drawn or not.
    pub(super) fn advance_scheme_fade(&mut self) {
        if !self.scheme.animating() {
            return;
        }
        self.scheme.advance(Instant::now());
        if self.mirror_scheme_value() {
            self.bubble.scene.sync(&self.gfx, &self.settings);
            self.panel_stats_changed();
        }
    }

    /// Applies `self.settings` after any change (panel, wheel, load, reset).
    pub(super) fn apply_settings(
        &mut self,
        proxy: &EventLoopProxy<UserEvent>,
    ) -> Result<(), String> {
        // The window is the glass plus the stage; the stage follows the resolved blur, so
        // the window changes size with Appearance as well as with the glass size.
        let size = window_size(&self.settings);
        let resized = size != self.applied.window_size;
        if resized {
            self.resize_bubble(size);
            self.applied.window_size = size;
            outln!("{}", self.stage_line());
        }
        let shape = Shape::from_params(&self.settings.glass);
        // The input window takes the new glass shape (also without a resize).
        self.follow_input_window();
        self.sync_bubble_size();
        // The scheme the glass is drawn with: a mode change takes effect here (a cross-fade
        // starts), then the uniforms are written once.
        self.scheme_follow_mode();
        self.bubble.scene.sync(&self.gfx, &self.settings);
        let card_changed = self.settings.card != self.applied.card;
        if card_changed {
            self.applied.card = self.settings.card;
            self.restore_backdrop();
        }
        if card_changed || shape != self.applied.shape {
            self.applied.shape = shape;
            // The luma is taken under the glass shape from the card or the capture. A capture
            // of the old window size is not measured: the new one is read below
            // (`follow_bubble`) and measured when it is installed.
            let backdrop_fits = self
                .backdrop
                .as_ref()
                .is_some_and(|b| b.size == self.window_size());
            if self.settings.card.level().is_some() || backdrop_fits {
                self.scheme_measure();
            }
        }
        if self.settings.pause_capture != self.applied.paused {
            self.applied.paused = self.settings.pause_capture;
            if let Some(c) = &self.live {
                c.set_paused(self.settings.pause_capture);
            }
        }
        self.follow_bubble(proxy)?;
        if resized {
            // Draw the new size now, so the resized window never shows an old or empty frame.
            self.render_bubble();
        } else {
            self.bubble.window.request_redraw();
        }
        self.panel.window.request_redraw();
        Ok(())
    }

    /// Resizes the window around its centre (which is the glass centre) to `window` pixels:
    /// new position and new size in one call.
    fn resize_bubble(&mut self, window: [u32; 2]) {
        let origin = resized_origin(self.window_pos(), self.window_size(), window);
        self.place_bubble(origin, Some(window));
    }

    pub(super) fn run_action(
        &mut self,
        action: Action,
        proxy: &EventLoopProxy<UserEvent>,
    ) -> Result<(), String> {
        match action {
            Action::ResetAll => {
                self.settings = self.defaults.clone();
                self.status = "all settings reset to defaults".into();
                self.apply_settings(proxy)?;
            }
            Action::SaveSettings => {
                let path = settings::settings_path();
                self.status = match settings::save_file(&path, &self.settings) {
                    Ok(()) => format!("saved {}", path.display()),
                    Err(e) => e,
                };
            }
            Action::LoadSettings => {
                let path = settings::settings_path();
                match settings::load_file(&path, &self.defaults) {
                    Ok(s) => {
                        self.settings = s;
                        self.status = format!("loaded {}", path.display());
                        self.apply_settings(proxy)?;
                    }
                    Err(e) => self.status = e,
                }
            }
            Action::SaveFrame => {
                self.status = match self.save_frame() {
                    Ok(path) => format!("saved {}", path.display()),
                    Err(e) => e,
                };
            }
            Action::RefreshBackdrop => {
                self.refresh_backdrop("button");
            }
        }
        self.panel.window.request_redraw();
        Ok(())
    }

    /// The bubble composited over its backdrop, to `out/frame-<timestamp>.png`.
    fn save_frame(&mut self) -> Result<PathBuf, String> {
        let backdrop = self
            .backdrop
            .as_ref()
            .filter(|b| b.size == self.bubble.scene.size)
            .ok_or("no backdrop captured yet")?;
        let [w, h] = self.bubble.scene.size;
        let layer = gfx::render_offscreen(&self.gfx, &mut self.bubble.scene, &self.settings)?;
        let rgba = gfx::composite_over(&layer, &backdrop.bgra);
        let dir = settings::out_dir();
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = dir.join(format!("frame-{}.png", utc_stamp()));
        save_png(&path, &rgba, w, h)?;
        Ok(path)
    }
}

/// Top-left of a window that is resized from `old_size` to `new_size` around its centre, the
/// centre being `pos + size / 2` (integer division, as `Running::glass_centre`). The centre
/// stays exactly where it was, so the glass does not move.
fn resized_origin(pos: (i32, i32), old_size: [u32; 2], new_size: [u32; 2]) -> (i32, i32) {
    let centre = (
        pos.0 + (old_size[0] / 2) as i32,
        pos.1 + (old_size[1] / 2) as i32,
    );
    (
        centre.0 - (new_size[0] / 2) as i32,
        centre.1 - (new_size[1] / 2) as i32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizing_keeps_the_centre_where_it_was() {
        let centre = |pos: (i32, i32), size: [u32; 2]| {
            (pos.0 + (size[0] / 2) as i32, pos.1 + (size[1] / 2) as i32)
        };
        // 496x256 -> 678x438 (appearance 1): 91 px more on every side.
        assert_eq!(resized_origin((100, 50), [496, 256], [678, 438]), (9, -41));
        // Any chain of sizes, odd ones included, leaves the centre exactly where it started.
        let mut pos = (-300, 700); // a monitor to the left of the primary one
        let mut size = [496u32, 256];
        let start = centre(pos, size);
        for next in [
            [678, 438],
            [497, 257],
            [411, 301],
            [1202, 802],
            [496, 256],
            [51, 25],
        ] {
            pos = resized_origin(pos, size, next);
            size = next;
            assert_eq!(centre(pos, size), start, "{next:?}");
        }
        // The same size changes nothing.
        assert_eq!(resized_origin((7, 9), [100, 80], [100, 80]), (7, 9));
        // Back and forth with even sizes returns to the exact start.
        let there = resized_origin((100, 50), [496, 256], [678, 438]);
        assert_eq!(resized_origin(there, [678, 438], [496, 256]), (100, 50));
    }
}
