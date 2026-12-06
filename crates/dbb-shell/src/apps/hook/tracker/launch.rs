//! The launches clicked in the dock or the menus that wait for their first window.

use super::super::super::identity;
use super::super::super::{
    pending::{self, Front, Verdict},
    AppId, Delta, Hwnd, Ms,
};
use super::super::bring_forward;
use super::{thread_of, Tracker};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

impl Tracker {
    /// A window that counts appeared. When it belongs to a launch clicked in our dock or menus, it comes to the front
    /// (the launched process may not be allowed to do that itself) and the icon stops bouncing; see
    /// [`Pending::window`] for the windows that are not raised.
    pub(super) fn on_new_window(&mut self, h: Hwnd, id: &AppId, minimized: bool, now: Ms) -> Delta {
        self.take_clicks();
        if self.pending.is_empty() {
            return Delta::default();
        }
        let front = self.front();
        match self.pending.window(id, minimized, now, &front) {
            Verdict::Ignore => Delta::default(),
            Verdict::Seen(ids) => self.model.stop_starting(&ids),
            Verdict::Raise { ids, click } => {
                bring_forward(h, click);
                crate::trace::step("launch raise");
                self.model.stop_starting(&ids)
            }
        }
    }

    /// Who holds the foreground now.
    fn front(&self) -> Front {
        // SAFETY: no preconditions.
        let h = unsafe { GetForegroundWindow() }.0 as isize;
        match thread_of(h) {
            None => Front::Empty,
            Some((pid, _)) if pid == self.our_pid => Front::Ours,
            Some(_) => Front::Other(self.identities_of(&[h])),
        }
    }

    /// Every identity the foreground window is known by: the app of any of `windows` in the model, and the image of its
    /// process (a splash screen or tool window the model does not count is still the launched app's).
    pub(super) fn identities_of(&self, windows: &[Hwnd]) -> Vec<AppId> {
        let mut ids: Vec<AppId> = windows
            .iter()
            .filter_map(|&w| self.model.app_of(w).cloned())
            .collect();
        let image = windows
            .first()
            .and_then(|&w| thread_of(w))
            .and_then(|(pid, _)| identity::image_path(pid));
        if let Some(path) = image {
            ids.extend(if AppId::is_explorer_image(&path) {
                Some(AppId::explorer())
            } else {
                AppId::from_path(&path)
            });
        }
        ids
    }

    /// Starts the launches clicked since the last call, and ends the ones that failed.
    pub(super) fn take_clicks(&mut self) {
        for click in pending::take_clicks() {
            let at = click.at.saturating_duration_since(self.started).as_millis() as Ms;
            // One of our own windows in front at the click is no window to stay at.
            let ours = thread_of(click.window).is_some_and(|(pid, _)| pid == self.our_pid);
            self.pending.start(
                click.ids,
                at,
                if ours { 0 } else { click.window },
                click.tick,
            );
        }
        let failed = pending::take_cancelled();
        if !failed.is_empty() {
            self.pending.cancel(&failed);
        }
    }
}
