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

mod content;
mod draw;
mod gpu;
pub mod look;
mod native;
mod popup;
mod presence;
pub mod refraction;
mod stop_threads;

use dbb_glass::RectF;
use dbb_win::{
    backdrop::{BackdropSource, Rect},
    comp::{CompHost, GlassSprite, GlassTarget, OverlayTarget},
    hit_test::{apply_region, HitTest, Span},
    window::set_window_rect,
};

pub use content::{QuadSpec, TextSpec};
pub use dbb_glass::mode;
pub use gpu::{
    abandon_warm_up, device_lost, display_changed, rebuild_lost_device, release, replacing,
    settle_warm_failure, simulate_removal, waiting_for_holders, warm_deadline_due, warm_restart,
    warm_running, warm_step, warm_up, warming, WarmFailure, WarmStep, REPLACE_RETRY_MS,
    WARM_FATAL_MS, WARM_SLOW_MS,
};
pub use look::{Look, Paint};
pub use native::{
    default_proc, is_release, press_to_bar, set_input_message, take_move, through_change,
    unpack_input, with_keys, Spec,
};
pub use popup::PopupSpec;
pub use refraction::rearm_removal_log;
pub use stop_threads::{join_all as join_source_stops, EXIT_WAIT as SOURCE_STOP_WAIT};

use content::{Content, PieceData};
use gpu::Render;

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
    /// The window-level presence in use (`set_presence`): the shift down in pixels and the opacity.
    presence: (f32, f32),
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
            presence: (0.0, 1.0),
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

    /// Tracks the leave of the input window, as its first mouse move would. For a cursor that is on the window but never
    /// moved over it (the window came up under it): without this, its leave would never be posted.
    pub fn arm_leave(&self) {
        native::arm_leave(self.pair.input);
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

    /// Refraction with `glass.scheme = auto`: `true` stops every luma read after the first one that follows the window
    /// going live (the hand-over's own read still runs), so content moving over a bright window never flips the inks.
    /// The hold ends with `false`, and when the popup is hidden ([`hide_popup`](Self::hide_popup)). Draws nothing.
    /// Only a read that measured counts: one that fails or finds nothing leaves the hold waiting for the next read, so
    /// a late first measurement can still cross-fade once.
    pub fn hold_scheme(&mut self, hold: bool) {
        self.refraction.set_scheme_held(hold);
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
