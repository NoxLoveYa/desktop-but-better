//! `impl GlassWindow`: the window-level presence of a bar that comes or goes over a fullscreen app
//! (docs/shell-design.md 4.4, "The bars' motion").
//!
//! The window never moves and nothing is drawn again: the two composition trees of the window, the glass sprites
//! (Windows.UI.Composition) and the overlay visual (DirectComposition: text, icons, and the glass itself in refraction),
//! each get the same shift and opacity as properties of their root. The window clips what slides out of it, so a top bar
//! shifted up by its height is gone, and a dock shifted down by its height is below its monitor's edge. Cost per frame:
//! four property sets and two commits.

use super::GlassWindow;

impl GlassWindow {
    /// Shifts what the window shows by `dy` pixels down (negative: up) and fades it to `opacity` (0 to 1). `(0, 1)` is
    /// the window as it always is. Only a change is applied; one that failed is tried again by the next call.
    pub fn set_presence(&mut self, dy: f32, opacity: f32) {
        if self.presence == (dy, opacity) {
            return;
        }
        let glass = self.target.as_ref().map(|t| {
            t.set_presence(dy, opacity)
                .and_then(|()| t.commit())
                .map_err(|e| format!("glass presence: {e}"))
        });
        let overlay = self.overlay.as_ref().map(|o| {
            o.set_presence(dy, opacity)
                .and_then(|()| o.commit())
                .map_err(|e| format!("overlay presence: {e}"))
        });
        let mut failed = false;
        for e in [glass, overlay]
            .into_iter()
            .flatten()
            .filter_map(Result::err)
        {
            failed = true;
            self.report(e);
        }
        // Remembered only when it is on screen: a failed final `(0, 1)` is asked for again, not taken for done.
        if !failed {
            self.presence = (dy, opacity);
        }
    }
}
