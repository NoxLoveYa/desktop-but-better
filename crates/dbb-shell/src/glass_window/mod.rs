//! `GlassWindow`: the window every glass surface of the shell is made of (docs/shell-design.md 4.1, 5, 9 "Contracts"),
//! used by the bars and later by menus and popovers.
//!
//! ```text
//! GlassWindow
//!   visible window (click-through)   WinComp target, non-topmost:  one DWM glass sprite per piece
//!                                    DComp target, topmost:        one wgpu swap chain, drawn by one Scene
//!   input window (invisible)         window region = the glass shape (`set_input`)
//! ```
//!
//! # The model
//!
//! Setters change a CPU model (`content`): glass pieces, images, quads, text labels. Nothing touches a compositor or the
//! GPU until [`GlassWindow::draw`], which does nothing when nothing changed. The model holds no GPU object, so a lost
//! device is repaired by building a new swap chain and scene from it.
//!
//! # `draw` is the frame tick of `dbb_win::comp`
//!
//! 1. the model goes into the scene (overlay glass for every piece, then images and quads), which draws and presents a
//!    frame only if something in it changed;
//! 2. every sprite gets its rectangle and look (`GlassSprite::set_rect`, `set_look`, `set_fallback`);
//! 3. `GlassTarget::commit`, then `WindowSurface::commit_visual`.
//!
//! In that order the overlay and the sprite of a piece change in the same DWM frame (S1a-2: 0 mismatched frames in
//! 22 000 when the post is within 0 to 0.25 frame of the compositor tick; a caller that animates calls `draw` from
//! `dbb_win::frame_clock`). Rectangles are used as given by the sprite and snapped to whole pixels by the overlay: pass
//! pixel-aligned rectangles when sprite and overlay must agree to the pixel.
//!
//! # Look
//!
//! One [`Look`] per window (appearance, scheme, opacity, dark edge, [`Paint`]) and the monitor scale the window sits on
//! (read from the window itself). The sprite and the overlay of every piece come from one `GlassParams`, so the
//! overlay's body `b0` matches the sprite's veil. With "Transparency effects" off the sprites are an opaque tint; in high
//! contrast an opaque system colour with a plain edge.
//!
//! # Refraction (opt-in, M2)
//!
//! The same window can show its glass two ways (docs/shell-design.md 5.3, 5.4): option B, above, or refraction, where the
//! wgpu scene draws the whole glass over a live backdrop (`refraction.rs`) and the DWM sprites are hidden. [`mode`] holds
//! the state machine, `refraction.rs` the source, the frames and the pacing. `draw` follows the facts first
//! (`refraction_sync`), so a bar that never asks for refraction pays one comparison per draw and has no source, no thread
//! and no timer. Menus and popovers ask like the bars (docs/shell-design.md 5.3): a popup window has a source only while
//! it is shown (`show_popup`, `hide_popup`), option B showing until its first frame.

#![allow(dead_code)] // the setters are used by the dock and top bar content (W7a, W7b) and the popups (W11)

mod content;
mod gpu;
pub mod look;
pub mod mode;
mod native;
mod popup;
pub mod refraction;

use dbb_glass::RectF;
use dbb_win::{
    backdrop::{BackdropSource, Rect},
    comp::{CompHost, GlassSprite, GlassTarget, OverlayTarget, RectMode},
    hit_test::{apply_region, HitTest, Span},
    window::set_window_rect,
};

pub use content::{QuadSpec, TextSpec};
pub use gpu::{
    abandon_warm_up, device_lost, display_changed, release, settle_warm_failure, warm_restart,
    warm_step, warm_up, warming, WarmFailure, WarmStep, WARM_FATAL_MS, WARM_SLOW_MS,
};
pub use look::{Look, Paint};
pub use native::{default_proc, set_input_message, take_move, unpack_input, Spec};
pub use popup::{raise_foreground, PopupSpec};

use content::{Content, PieceData};
use gpu::{Outcome, Render};
use look::sprite_look;

/// One glass window. Everything runs on the UI thread that made it.
pub struct GlassWindow {
    pair: native::Pair,
    hit: HitTest,
    // Dropped in this order by `Drop`: the swap chain and its scene, the DirectComposition target they present into,
    // the glass tree, then the windows.
    render: Option<Render>,
    overlay: Option<OverlayTarget>,
    sprites: Vec<GlassSprite>,
    target: Option<GlassTarget>,
    rect: Rect,
    dpi: u32,
    /// The look in use: `app_look`, with the scheme of the backdrop while refraction follows it.
    look: Look,
    /// The look the app set (settings and Windows theme).
    app_look: Look,
    content: Content,
    /// A piece that is not drawn but that the source is kept for (`keep_glass`).
    keep: Option<PieceData>,
    dirty: bool,
    /// A new source frame is on the backdrop texture: the scene needs a frame although the model did not change.
    backdrop_new: bool,
    /// The sprites must be synced at the next frame (a mode change), whether or not the model changed.
    sprites_stale: bool,
    refraction: refraction::Refraction,
    /// The last attempt to make the GPU side failed; `refresh` tries again.
    render_failed: bool,
    input: Option<(Vec<Span>, (i32, i32))>,
    clip: Option<Rect>,
    shown: bool,
    /// `show` was called; the windows appear once the GPU side had its chance to draw (see `show_when_ready`).
    show_wanted: bool,
    topmost: bool,
    presents: u64,
    rebuilds: u64,
    last_error: Option<String>,
}

impl GlassWindow {
    /// Makes the hidden window pair at `rect` (the real place comes from `move_to`) and its composition trees. The GPU
    /// side is made by the first `draw`.
    pub fn new(host: &CompHost, spec: &Spec, rect: Rect) -> Result<Self, String> {
        let pair = native::Pair::create(spec, rect)?;
        Self::from_pair(host, pair, rect)
    }

    /// The window of an already made pair (`new`, and the popup mode in `popup.rs`). A failure destroys the pair.
    fn from_pair(host: &CompHost, pair: native::Pair, rect: Rect) -> Result<Self, String> {
        let hit = HitTest::new(pair.input);
        let dpi = pair.dpi();
        // A failure below drops `window`, which destroys the pair.
        let mut window = Self {
            pair,
            hit,
            render: None,
            overlay: None,
            sprites: Vec::new(),
            target: None,
            rect,
            dpi,
            look: Look::default(),
            app_look: Look::default(),
            content: Content::default(),
            keep: None,
            dirty: true,
            backdrop_new: false,
            sprites_stale: false,
            refraction: refraction::Refraction::default(),
            render_failed: false,
            input: None,
            clip: None,
            shown: false,
            show_wanted: false,
            topmost: true,
            presents: 0,
            rebuilds: 0,
            last_error: None,
        };
        let size = [rect.width().max(1) as f32, rect.height().max(1) as f32];
        window.target =
            Some(GlassTarget::new(host, window.pair.visible, size).map_err(|e| e.to_string())?);
        window.overlay = Some(OverlayTarget::new(window.pair.visible).map_err(|e| e.to_string())?);
        Ok(window)
    }

    // --- identity ---------------------------------------------------------------------------------------------

    /// The visible window: what the app-bar API, the guard and the message procedure know.
    pub fn hwnd(&self) -> isize {
        self.pair.visible.0 as isize
    }

    /// Both windows, for the fullscreen watchers' ignore list.
    pub fn hwnds(&self) -> [isize; 2] {
        [self.pair.visible.0 as isize, self.pair.input.0 as isize]
    }

    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// The scale of the monitor the window is on (96 = 100 %).
    pub fn dpi(&self) -> u32 {
        self.dpi
    }

    /// Frames presented so far; an idle window does not count up.
    pub fn presents(&self) -> u64 {
        self.presents
    }

    /// How often the GPU side was rebuilt after a lost device.
    pub fn rebuilds(&self) -> u64 {
        self.rebuilds
    }

    // --- placement --------------------------------------------------------------------------------------------

    /// Puts both windows at `rect` and sizes the composition to it. A move to another monitor re-reads the scale.
    /// Only what changed is touched.
    pub fn move_to(&mut self, rect: Rect) -> Result<(), String> {
        if rect != self.rect {
            let size_changed =
                rect.width() != self.rect.width() || rect.height() != self.rect.height();
            set_window_rect(
                self.pair.visible,
                rect.left,
                rect.top,
                Some((rect.width().max(1) as u32, rect.height().max(1) as u32)),
            )?;
            self.hit
                .follow((rect.left, rect.top, rect.right, rect.bottom))?;
            self.rect = rect;
            if size_changed {
                let target = self.target.as_ref().ok_or("no glass target")?;
                target
                    .set_size([rect.width() as f32, rect.height() as f32])
                    .map_err(|e| e.to_string())?;
                self.dirty = true;
            }
            let dpi = self.pair.dpi();
            if dpi != self.dpi {
                self.dpi = dpi;
                self.dirty = true;
            }
        }
        Ok(())
    }

    /// Clips what the visible window shows to `clip` (window pixels), or `None` for no clip. The dock's slide between
    /// monitors uses it so the part below the monitor's bottom edge never shows on another monitor. Only a change is
    /// applied.
    pub fn set_clip(&mut self, clip: Option<Rect>) {
        if self.clip != clip {
            self.pair.set_clip(clip);
            self.clip = clip;
        }
    }

    /// Shows both windows without activating them (once). While the GPU is warming up (start-up) the windows stay
    /// hidden until the message that ends the warm-up has redrawn them: the overlay and the glass appear together.
    pub fn show(&mut self) {
        self.show_wanted = true;
        self.show_when_ready();
    }

    /// The windows were shown (`show` was asked for and nothing holds them back any more).
    pub fn is_shown(&self) -> bool {
        self.shown
    }

    /// The overlay is still owed because its GPU side does not exist yet (warm-up, a lost device): the window is not
    /// shown without it. A frame that is only late (`Retry`) or a GPU side that failed does not hold the window back.
    fn awaits_overlay(&self) -> bool {
        self.dirty && self.render.is_none() && !self.render_failed
    }

    fn show_when_ready(&mut self) {
        if self.show_wanted && !self.shown && !gpu::warming() && !self.awaits_overlay() {
            self.pair.show();
            self.shown = true;
        }
    }

    /// Topmost (normal) or at the bottom of the z-order (a fullscreen app runs on this monitor, 4.4). Never activates.
    pub fn set_topmost(&mut self, topmost: bool) {
        if self.topmost != topmost {
            self.pair.set_topmost(topmost);
            self.topmost = topmost;
            if topmost {
                // The mirror stacks itself directly under the glass again.
                if let Some(source) = self.refraction.source_mut() {
                    source.glass_raised();
                }
            }
        }
    }

    /// Which pixels take input: `spans` in window pixels, applied as the input window's region.
    pub fn set_input(&mut self, spans: &[Span]) -> Result<(), String> {
        let key = (self.rect.width(), self.rect.height());
        if self
            .input
            .as_ref()
            .is_some_and(|(s, k)| s == spans && *k == key)
        {
            return Ok(());
        }
        apply_region(self.pair.input, spans, (0, 0))?;
        self.input = Some((spans.to_vec(), key));
        Ok(())
    }

    // --- model ------------------------------------------------------------------------------------------------

    /// The look of every piece. A change asks for a redraw.
    pub fn set_look(&mut self, look: Look) {
        if look != self.app_look {
            self.app_look = look;
            // The app asked for this change and redraws what depends on it itself: not a `take_look_changed` event.
            let pending = self.refraction.look_changed();
            self.apply_scheme();
            self.refraction.set_look_changed(pending);
            self.dirty = true;
        }
    }

    pub fn look(&self) -> &Look {
        &self.look
    }

    /// Glass piece `i` (a rounded rectangle in window pixels): its sprite and its overlay, changed in one `draw`.
    pub fn set_glass(&mut self, i: usize, rect: RectF, radius: f32) {
        self.dirty |= self.content.set_piece(i, rect, radius);
    }

    /// The sprite of piece `i` stays at `bounds` (the largest rectangle the piece will have) and only its clip follows
    /// `set_glass`: the blurred backdrop stays still while the glass grows (the magnifying dock). `None`: the sprite
    /// follows the rectangle.
    pub fn set_glass_bounds(&mut self, i: usize, bounds: Option<RectF>) {
        self.dirty |= self.content.set_piece_bounds(i, bounds);
    }

    /// Piece `i` is a flat panel: the body of the glass without its edge (no rim, glow, dark line, shadow or lens), so it
    /// may touch the window's edges. The caller draws whatever outline it wants as a quad. `false`: normal glass.
    pub fn set_glass_flat(&mut self, i: usize, flat: bool) {
        self.dirty |= self.content.set_piece_flat(i, flat);
    }

    /// Piece `i` reads the plain backdrop in refraction, whatever pieces lie under it: it is never a dependent glass (no
    /// work texture, no blur of the composite), and its blur and refraction see the backdrop and not the pieces below.
    /// For pieces that sit on a translucent strip or beside each other, like the top bar's plates.
    pub fn set_glass_reads_backdrop(&mut self, i: usize, reads: bool) {
        self.dirty |= self.content.set_piece_reads_backdrop(i, reads);
    }

    /// Refraction: keeps the source alive and its region sized for a piece of `size` (window pixels, with corner
    /// `radius`) while the window has no glass at the moment: the pieces of a bar that come and go (a plate behind the
    /// app name when no window is in front) would otherwise stop the source, and start it again with a hand-over flash
    /// when the next one comes. `None`: nothing is kept. Draws nothing.
    pub fn keep_glass(&mut self, reserve: Option<([f32; 2], f32)>) {
        self.keep = reserve.map(|([w, h], radius)| PieceData {
            rect: RectF {
                x: 0.0,
                y: 0.0,
                w,
                h,
            },
            radius,
            bounds: None,
            flat: false,
            reads_backdrop: false,
        });
    }

    /// Keeps the first `n` pieces.
    pub fn truncate_glass(&mut self, n: usize) {
        self.dirty |= self.content.truncate_pieces(n);
    }

    pub fn glass_count(&self) -> usize {
        self.content.piece_count()
    }

    /// Drops everything the window shows above its glass (images, quads, text), keeping the glass pieces and the
    /// window itself: a popup window that waits for the next popup shows nothing of the last.
    pub fn clear_overlay(&mut self) {
        self.dirty |= self.content.clear_overlay();
    }

    /// Adds or replaces image `slot` (`w * h * 4` bytes). Re-uploaded only when the pixels differ.
    pub fn set_image(
        &mut self,
        slot: usize,
        rgba: &[u8],
        w: u32,
        h: u32,
        alpha: dbb_glass::Alpha,
    ) -> Result<(), String> {
        self.dirty |= self.content.set_image(slot, rgba, w, h, alpha)?;
        Ok(())
    }

    pub fn clear_image(&mut self, slot: usize) {
        self.dirty |= self.content.clear_image(slot);
    }

    /// Adds or replaces quad `slot`.
    pub fn set_quad(&mut self, slot: usize, quad: QuadSpec) {
        self.dirty |= self.content.set_quad(slot, quad);
    }

    pub fn clear_quad(&mut self, slot: usize) {
        self.dirty |= self.content.clear_quad(slot);
    }

    /// Shows a line of text in label `slot` (its own slot space): rasterised again only when the text or style
    /// changed, moved when only the place changed.
    pub fn set_text(
        &mut self,
        slot: usize,
        text: &TextSpec<'_>,
    ) -> Result<(), dbb_win::text::TextError> {
        self.dirty |= self.content.set_text(slot, text)?;
        Ok(())
    }

    pub fn clear_text(&mut self, slot: usize) {
        self.dirty |= self.content.clear_text(slot);
    }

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
    fn draw_frame(&mut self) -> bool {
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
    fn commit_sprites(&mut self) {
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
    fn check_device(&mut self) {
        if self.render.as_ref().is_some_and(Render::is_lost) {
            log::warn!(
                "glass window {:#x}: rebuilding the GPU side after a lost device",
                self.hwnd()
            );
            self.refraction_device_gone();
            self.render = None;
            self.rebuilds += 1;
            self.dirty = true;
        }
    }

    /// Step 1 of the tick: the scene and its present. At most two tries: a device found lost while presenting is
    /// rebuilt at once.
    fn draw_overlay(&mut self) -> bool {
        for attempt in 0..2 {
            if self.render.is_none() && !self.render_failed && gpu::warming() {
                // The device is being made on the worker thread; its end redraws every window (`refresh`).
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
                    Ok(r) => self.render = Some(r),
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
                    return true;
                }
                Ok(Outcome::Idle) => return false,
                Ok(Outcome::Retry) => {
                    // Occluded or timed out: the frame is owed, the next draw tries again.
                    self.dirty = true;
                    return false;
                }
                Ok(Outcome::Lost) => {
                    self.refraction_device_gone();
                    self.render = None;
                    self.rebuilds += 1;
                    if attempt == 1 {
                        self.dirty = true;
                        return false;
                    }
                }
                Err(e) => {
                    self.report(format!("glass overlay: {e}"));
                    return false;
                }
            }
        }
        false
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

impl Drop for GlassWindow {
    fn drop(&mut self) {
        // The source first: its mirror window sits under ours.
        self.stop_source();
        self.render = None;
        self.sprites.clear();
        self.overlay = None;
        self.target = None;
        self.pair.destroy();
    }
}
