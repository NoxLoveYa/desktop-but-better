//! The workers the launcher starts and stops to match its settings and state (`Launcher::reconcile`): the apps thread,
//! the Control Panel thread and the files worker handle.

use std::sync::Arc;

use super::sources::retire;
use super::Launcher;

impl Launcher {
    /// Starts or stops the apps thread. Whether the list went away.
    pub(super) fn sync_apps(&mut self, want: bool) -> bool {
        if want && self.apps.is_none() {
            crate::trace::mark("launcher: apps thread starts");
            self.apps_epoch = self.next_epoch();
            self.apps = Some(self.os.start_apps(Arc::clone(&self.mail), self.apps_epoch));
        } else if !want {
            if let Some(guard) = self.apps.take() {
                retire(guard);
            }
            self.apps_epoch = 0;
            return self.apps_list.take().is_some();
        }
        false
    }

    /// Starts or stops the Control Panel thread. Whether the list went away.
    pub(super) fn sync_cpl(&mut self, want: bool) -> bool {
        if want && self.cpl.is_none() {
            crate::trace::mark("launcher: Control Panel thread starts");
            self.cpl_epoch = self.next_epoch();
            self.cpl = Some(self.os.start_cpl(Arc::clone(&self.mail), self.cpl_epoch));
        } else if !want {
            if let Some(guard) = self.cpl.take() {
                retire(guard);
            }
            self.cpl_epoch = 0;
            return self.cpl_list.take().is_some();
        }
        false
    }

    /// Makes or drops the files worker handle (no thread until the first query).
    pub(super) fn sync_index(&mut self, want: bool) {
        if want && self.index.is_none() {
            self.index = Some(self.os.start_index(Arc::clone(&self.mail)));
        } else if !want && self.index.take().is_some() {
            self.files = None;
        }
    }
}
