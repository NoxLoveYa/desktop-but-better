//! `GlassWindow` drawing: the frame tick (overlay, sprites, commit), refresh after a system change and the lost-device check.

use dbb_win::comp::RectMode;

use super::{
    gpu::{self, Outcome, Render},
    look::{sprite_look, Paint},
    GlassWindow,
};

impl GlassWindow {
    // --- drawing ----------------------------------------------------------------------------------------------

    /// Brings the screen up to date with the model, in the order of the frame tick (see the module docs). Returns
    /// `true` when a frame was presented. Does nothing, and costs no GPU work, when nothing changed. Failures are
    /// logged (once per distinct message); the sprites are updated whatever the GPU side did.
    pub fn draw(&mut self) -> bool {
        self.refraction_sync();
        let presented = self.draw_frame();
        // The GPU side may exist now (the first draw makes it), or the pieces changed: start, move or stop the source.
        self.refraction_sync();
        presented
    }

    /// The frame of [`draw`](Self::draw) without the mode bookkeeping around it (the mode machine's own actions draw
    /// through this). Draws when the model changed or a new backdrop frame arrived.
    pub(super) fn draw_frame(&mut self) -> bool {
        self.check_device();
        // The hand-over waits for the first luma: nothing presents before it, so the first refraction frame is drawn
        // once, with the right scheme (`finish_first`). The flags stay set for that frame.
        if self.refraction.blocks_present() {
            return false;
        }
        if !self.dirty && !self.backdrop_new && !self.sprites_stale {
            return false;
        }
        let model_changed = self.dirty || self.sprites_stale;
        self.dirty = false;
        self.backdrop_new = false;
        let presented = self.draw_overlay();
        // The first refraction frame is on screen: the DWM sprites go one compositor frame later, not in this commit
        // (`hide_sprites`), so a frame DWM composes before the overlay's one is not left without glass.
        if presented
            && self
                .refraction
                .schedule_hide(std::time::Instant::now(), self.frame_delay())
        {
            crate::msgs::post_backdrop();
        }
        // Hidden sprites need nothing while refraction runs: no composition work per frame.
        let sprites_matter = !self.refraction.hides_sprites() || self.sprites_stale;
        if model_changed && sprites_matter {
            self.commit_sprites();
        }
        self.show_when_ready();
        presented
    }

    /// Steps 2 and 3 of the tick: the sprites follow the model, and the glass tree and the overlay's visual are committed.
    pub(super) fn commit_sprites(&mut self) {
        self.sprites_stale = false;
        let result = self.sync_sprites();
        if let Some(t) = &self.target {
            if let Err(e) = t.commit() {
                self.report(format!("glass commit: {e}"));
            }
        }
        if let Some(r) = &self.render {
            r.commit_visual();
        }
        if let Err(e) = result {
            self.report(e);
        }
    }

    /// A system change (theme, transparency, high contrast, a lost device): redraw everything, and try the GPU side
    /// again if it failed before. A failed refraction source is a retry trigger.
    pub fn refresh(&mut self) -> bool {
        self.check_device();
        self.render_failed = false;
        self.dirty = true;
        // The facts as they are now (a lost device has no GPU side), then the retry: a source that failed starts again
        // once the GPU side exists.
        self.refraction_sync();
        let now = std::time::Instant::now();
        let actions = self.refraction.retry_actions(now);
        self.run(actions, now);
        self.draw()
    }

    /// A render that belongs to a lost device is dropped; the next `draw` builds a new one from the model. Refraction
    /// ends with it: the source's textures live on the old device, and the new render starts in option B.
    pub(super) fn check_device(&mut self) {
        if self.render.as_ref().is_some_and(Render::is_lost) {
            self.drop_lost_render();
        }
    }

    /// The device was lost: the app calls this on every window (placed or not, shown or not), because the new device is
    /// made only when no render holds the old one any more (`gpu::rebuild_lost_device`). A window with nothing on the
    /// GPU costs a flag test.
    pub fn drop_gpu(&mut self) {
        if self.render.is_some() || self.holds_gpu_source() {
            self.drop_lost_render();
        }
    }

    /// The render goes, and with it the source and the parked source of the old device. When the driver removed the
    /// device the overlay shows nothing (its dead swap chain would show white) and the DWM glass alone shows until the
    /// worker has made the new device; a display that moved to another adapter leaves the last frame on screen. The
    /// new device is not started here: other windows may still hold the old one (the app starts it after all dropped).
    fn drop_lost_render(&mut self) {
        let removed = self.render.as_ref().is_some_and(Render::is_removed);
        if removed {
            log::warn!(
                "glass window {:#x}: the GPU device was removed: dropping its GPU side",
                self.hwnd()
            );
        } else {
            log::info!(
                "glass window {:#x}: the GPU device is replaced: dropping its GPU side",
                self.hwnd()
            );
        }
        self.refraction_device_gone();
        self.render = None;
        if removed {
            if let Some(Err(e)) = self.overlay.as_ref().map(|o| o.clear_content()) {
                self.report(format!(
                    "glass overlay: could not blank the lost swap chain: {e}"
                ));
            }
        }
        self.rebuilds += 1;
        self.dirty = true;
    }

    /// Step 1 of the tick: the scene and its present. A device found lost while presenting drops the render; the frame
    /// is owed until the app (`WM_APP_SYSTEM`, posted by the loss) has made the new device.
    fn draw_overlay(&mut self) -> bool {
        if self.render.is_none() && !self.render_failed && gpu::warming() {
            // The device is being made on the worker thread (or waits for the windows to let go of the old one); its end
            // redraws every window (`refresh`).
            self.dirty = true;
            return false;
        }
        if self.render.is_none() && !self.render_failed {
            let size = [
                self.rect.width().max(1) as u32,
                self.rect.height().max(1) as u32,
            ];
            let made = match &self.overlay {
                Some(o) => crate::trace::timed_with(
                    || format!("Render::new {}x{}", size[0], size[1]),
                    || Render::new(o, size),
                ),
                None => Err("no overlay target".to_string()),
            };
            match made {
                Ok(mut r) => {
                    r.set_trace_window(self.hwnd());
                    self.render = Some(r);
                }
                Err(e) => {
                    self.render_failed = true;
                    self.report(format!(
                        "glass GPU: {e} (bars show the glass without the overlay)"
                    ));
                }
            }
        }
        let Some(render) = &mut self.render else {
            return false;
        };
        render.resize([
            self.rect.width().max(1) as u32,
            self.rect.height().max(1) as u32,
        ]);
        render.sync(&self.content, &self.look, self.dpi);
        match render.present() {
            Ok(Outcome::Drawn) => {
                self.presents += 1;
                crate::trace::count("present", 0);
                log::debug!(
                    "glass window {:#x}: present #{}",
                    self.hwnd(),
                    self.presents
                );
                true
            }
            Ok(Outcome::Idle) => false,
            Ok(Outcome::Retry) => {
                // Occluded or timed out: the frame is owed, the next draw tries again.
                self.dirty = true;
                false
            }
            Ok(Outcome::Lost) => {
                self.drop_lost_render();
                false
            }
            Err(e) => {
                self.report(format!("glass overlay: {e}"));
                false
            }
        }
    }

    /// Step 2 of the tick: the sprites follow the model.
    fn sync_sprites(&mut self) -> Result<(), String> {
        let target = self.target.as_ref().ok_or("no glass target")?;
        let n = self.content.pieces.len();
        while self.sprites.len() > n {
            if let Some(s) = self.sprites.pop() {
                let _ = target.remove_sprite(&s);
            }
        }
        let glass = self.look.paint == Paint::Glass;
        // While refraction shows, the sprites stay in the tree, hidden (docs/shell-design.md 5.3).
        let visible = !self.refraction.hides_sprites();
        for (i, p) in self.content.pieces.iter().enumerate() {
            let look = sprite_look(&self.look, [p.rect.w, p.rect.h], p.radius, self.dpi);
            if i == self.sprites.len() {
                self.sprites
                    .push(target.add_sprite(&look).map_err(|e| e.to_string())?);
            }
            let s = &mut self.sprites[i];
            s.set_visible(visible).map_err(|e| e.to_string())?;
            s.set_look(&look).map_err(|e| e.to_string())?;
            s.set_fallback(!glass).map_err(|e| e.to_string())?;
            match p.bounds {
                Some(b) => {
                    s.set_mode(RectMode::ClipOnly).map_err(|e| e.to_string())?;
                    s.set_bounds(b).map_err(|e| e.to_string())?;
                }
                None => s.set_mode(RectMode::Resize).map_err(|e| e.to_string())?,
            }
            s.set_rect(p.rect, p.radius).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Logs `message` unless it is the one logged last.
    fn report(&mut self, message: String) {
        if self.last_error.as_deref() != Some(message.as_str()) {
            log::warn!("{message}");
            self.last_error = Some(message);
        }
    }
}
