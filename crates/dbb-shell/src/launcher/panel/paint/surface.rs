//! What the painter draws on and asks icons from: two small traits, so the paint code runs against a recorder in tests
//! and against the window's `GlassWindow` and the shared icon cache in the shell.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use dbb_glass::{Alpha, RectF};
use dbb_launcher::intent::Target;

use crate::apps::icons::{IconCache, IconImage};
use crate::apps::launch::Target as LaunchTarget;
use crate::glass_window::{GlassWindow, QuadSpec};

/// The calls the panel makes on its window. The glass is piece 0.
pub(in crate::launcher::panel) trait Surface {
    /// Glass piece 0 at `rect` (window pixels) with corner `radius`.
    fn glass(&mut self, rect: RectF, radius: f32);
    /// Pins the glass sprite at its largest size: only its clip follows `glass` (§8.2.2 rule 2).
    fn bounds(&mut self, bounds: Option<RectF>);
    /// Holds the scheme once the hand-over measured it (§8.2.2 rule 3).
    fn hold_scheme(&mut self, hold: bool);
    fn quad(&mut self, slot: usize, quad: QuadSpec);
    fn clear_quad(&mut self, slot: usize);
    fn image(&mut self, slot: usize, rgba: &[u8], size: [u32; 2], alpha: Alpha);
    fn clear_image(&mut self, slot: usize);
}

impl Surface for GlassWindow {
    fn glass(&mut self, rect: RectF, radius: f32) {
        self.set_glass(0, rect, radius);
    }

    fn bounds(&mut self, bounds: Option<RectF>) {
        self.set_glass_bounds(0, bounds);
    }

    fn hold_scheme(&mut self, hold: bool) {
        GlassWindow::hold_scheme(self, hold);
    }

    fn quad(&mut self, slot: usize, quad: QuadSpec) {
        self.set_quad(slot, quad);
    }

    fn clear_quad(&mut self, slot: usize) {
        GlassWindow::clear_quad(self, slot);
    }

    fn image(&mut self, slot: usize, rgba: &[u8], size: [u32; 2], alpha: Alpha) {
        if let Err(e) = self.set_image(slot, rgba, size[0], size[1], alpha) {
            log::warn!("launcher: image {slot}: {e}");
        }
    }

    fn clear_image(&mut self, slot: usize) {
        GlassWindow::clear_image(self, slot);
    }
}

/// Where the icons of apps and file types come from. `None`: not ready yet (the painter shows a glyph meanwhile).
pub(in crate::launcher::panel) trait IconSource {
    fn app(&mut self, target: &Target, px: u32) -> Option<Arc<IconImage>>;
    fn file_type(&mut self, ext: &str, px: u32) -> Option<Arc<IconImage>>;
}

/// The app's shared icon cache.
pub(in crate::launcher::panel) struct SharedIcons(pub Rc<RefCell<IconCache>>);

impl IconSource for SharedIcons {
    fn app(&mut self, target: &Target, px: u32) -> Option<Arc<IconImage>> {
        let target = match target {
            Target::AppsFolder(id) => LaunchTarget::from_aumid(id.clone()),
            Target::Path(path) => LaunchTarget::from_path(path.clone()),
            Target::Uri(_) => return None,
        };
        self.0.borrow_mut().get(&target, px)
    }

    fn file_type(&mut self, ext: &str, px: u32) -> Option<Arc<IconImage>> {
        self.0.borrow_mut().get_type(ext, px)
    }
}
