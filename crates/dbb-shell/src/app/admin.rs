//! The admin helper's wiring in the app (docs/window-switching.md 2.8): `apps.admin_windows` starts and stops it, and a display
//! or session change starts one that is gone. Both only queue a message to its worker; nothing waits.

use super::App;

impl App {
    /// `apps.admin_windows` changed (or the app starts): the helper is started and connected, or dropped (it ends with its
    /// connection).
    pub(super) fn sync_admin(&mut self) {
        crate::apps::admin::sync(self.settings.apps.admin_windows);
    }

    /// The app starts: with `apps.admin_windows` on, an outdated helper is reinstalled once the start has settled (a worker
    /// thread; a UAC prompt, never over a fullscreen app).
    pub(super) fn start_admin_update(&mut self) {
        if self.settings.apps.admin_windows {
            crate::apps::admin::start_update();
        }
    }

    /// A display or session change: a helper that is gone is started again.
    pub(super) fn admin_environment_changed(&mut self) {
        crate::apps::admin::environment_changed();
    }
}
