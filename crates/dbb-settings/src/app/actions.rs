//! What the UI asked for, carried out: pages, status, setting changes, the file, the pins.

use std::time::{Duration, Instant};

use crate::{
    model::{is_dark, reset},
    page::Page,
    pins,
    rows::Value,
};
use dbb_win::window::hwnd_of;
use winit::window::{ResizeDirection, Theme};

use crate::gfx::glass_look;
use crate::os::{self, DbbJob, DbbOutcome};
use crate::ui::{Action, Edge, Status};

use super::{Running, UserEvent, WRITE_DELAY};

/// With edits waiting, does a reload write them now? Yes when no write is planned or the planned one is due; a write
/// planned for later (the slider throttle, a failed write's back-off) is left to its timer.
pub(super) fn write_is_due(write_due: Option<Instant>, now: Instant) -> bool {
    write_due.is_none_or(|t| t <= now)
}

impl Running {
    pub(super) fn select(&mut self, page: Page) {
        if self.ui.page != page {
            self.ui.page = page;
            self.ui.confirm_reset = false;
            self.status = self.status.take().filter(|s| s.error);
            if page == Page::Presets {
                self.reload_presets();
            }
            if page == Page::Appearance {
                // Opening the page takes a fresh snapshot (an animated wallpaper has moved on).
                self.wanted.request();
                self.start_wallpaper();
            }
        }
    }

    pub(super) fn set_status(&mut self, text: impl Into<String>, error: bool) {
        let text = text.into();
        if error {
            log::warn!("{text}");
        }
        self.status = Some(Status { text, error });
    }

    /// An error line goes once the thing that caused it has worked.
    pub(super) fn clear_error(&mut self) {
        if self.status.as_ref().is_some_and(|s| s.error) {
            self.status = None;
        }
    }

    pub(super) fn perform(&mut self, action: Action) {
        match action {
            Action::Close => self.quit = true,
            Action::Minimise => self.window.set_minimized(true),
            Action::DragWindow => {
                let _ = self.window.drag_window();
            }
            Action::ResizeWindow(edge) => {
                let _ = self.window.drag_resize_window(match edge {
                    Edge::North => ResizeDirection::North,
                    Edge::South => ResizeDirection::South,
                    Edge::East => ResizeDirection::East,
                    Edge::West => ResizeDirection::West,
                    Edge::NorthEast => ResizeDirection::NorthEast,
                    Edge::NorthWest => ResizeDirection::NorthWest,
                    Edge::SouthEast => ResizeDirection::SouthEast,
                    Edge::SouthWest => ResizeDirection::SouthWest,
                });
            }
            Action::Select(page) => self.select(page),
            Action::Change { key, value, urgent } => self.change(key, value, urgent),
            Action::SetFpsRatio(r) => self.change("motion.fps_ratio", Value::Ratios(r), false),
            Action::SetPins(list) => self.change("dock.pinned", Value::Pins(list), true),
            Action::AddPin => self.pick_program(),
            Action::OpenLogs => {
                if let Some(dir) = self.env.logs_dir.clone() {
                    let _ = std::fs::create_dir_all(&dir);
                    if let Err(e) = os::open_path(&dir) {
                        self.set_status(e, true);
                    }
                }
            }
            Action::OpenSettingsFile => self.open_settings_file(),
            Action::OpenCredits => {
                if let Some(Err(e)) = self.env.credits.as_deref().map(os::open_path) {
                    self.set_status(e, true);
                }
            }
            Action::WriteNow => {
                if !self.model.queue.is_empty() {
                    self.write_due = Some(Instant::now());
                }
            }
            Action::RestoreTaskbar => self.run_dbb(DbbJob::Restore),
            Action::ResetSettings => self.reset(),
            Action::Presets(action) => self.presets_action(action),
        }
    }

    /// Starts `dbb.exe` for `job` on a worker; [`Running::dbb_done`] carries out its result. One job at a time.
    fn run_dbb(&mut self, job: DbbJob) {
        if self.dbb_busy {
            self.set_status("dbb is still busy with the last request.", false);
            return;
        }
        match os::spawn_dbb(job, self.proxy.clone()) {
            Ok(()) => self.dbb_busy = true,
            Err(e) => self.set_status(format!("could not start dbb.exe: {e}"), true),
        }
    }

    /// The worker of [`Running::run_dbb`] finished.
    pub(super) fn dbb_done(&mut self, job: DbbJob, outcome: DbbOutcome) {
        self.dbb_busy = false;
        match (job, outcome) {
            (DbbJob::Restore, DbbOutcome::Done) => {
                self.set_status("Asked dbb to restore the Windows taskbar.", false);
            }
            (DbbJob::Restore, DbbOutcome::InstanceRunning) => self.set_status(
                "dbb is running and owns the taskbar. Quit it first (dbb --quit), then restore.",
                true,
            ),
            (DbbJob::Restore, DbbOutcome::RestoreInProgress) => {
                self.set_status("A restore is in progress; try again in a moment.", true)
            }
            (DbbJob::Restore, DbbOutcome::Failed(e)) => {
                self.set_status(format!("Could not restore the taskbar: {e}"), true);
            }
            (DbbJob::Autostart(on), DbbOutcome::Done) => {
                // The file only mirrors the Run entry, so it changes only now that the entry changed.
                self.apply_change("start_at_signin", Value::Bool(on), true);
            }
            (DbbJob::Autostart(_), DbbOutcome::InstanceRunning | DbbOutcome::RestoreInProgress) => {
            }
            (DbbJob::Autostart(_), DbbOutcome::Failed(e)) => {
                self.set_status(format!("Could not change start at sign-in: {e}"), true);
            }
        }
    }

    /// Starts the elevated setup (`on`) or removal of the administrator helper on a worker: one UAC prompt.
    /// [`Running::admin_helper_done`] carries out its result.
    fn run_admin_helper(&mut self, on: bool) {
        if self.admin_busy {
            self.set_status("The administrator prompt is still open.", false);
            return;
        }
        match os::spawn_admin_helper(on, self.proxy.clone()) {
            Ok(()) => {
                self.admin_busy = true;
                self.set_status(
                    "Waiting for your approval in the administrator prompt\u{2026}",
                    false,
                );
            }
            Err(e) => self.set_status(format!("Could not start the helper's setup: {e}"), true),
        }
    }

    /// The worker of [`Running::run_admin_helper`] finished. The key is written only when the helper really changed, so the
    /// file never says "on" without a helper (a cancelled prompt leaves the switch as it was).
    pub(super) fn admin_helper_done(&mut self, on: bool, result: Result<(), String>) {
        self.admin_busy = false;
        let status = crate::admin::done(on, &result);
        self.set_status(status.text, status.error);
        if result.is_ok() {
            self.apply_change("apps.admin_windows", Value::Bool(on), true);
        }
    }

    /// A control changed a key: the window shows it at once and the file follows (at once, or within `WRITE_DELAY` while
    /// a slider keeps moving).
    fn change(&mut self, key: &'static str, value: Value, urgent: bool) {
        if key == "apps.admin_windows" {
            // The helper is installed or removed first (one UAC prompt, on a worker); `admin_helper_done` writes the key.
            if let Value::Bool(on) = value {
                self.run_admin_helper(on);
            }
            return;
        }
        if key == "start_at_signin" {
            // The Run entry is the guard's: dbb.exe writes it, on a worker; `dbb_done` applies the change.
            if let Value::Bool(on) = value {
                self.run_dbb(DbbJob::Autostart(on));
            }
            return;
        }
        self.apply_change(key, value, urgent);
    }

    fn apply_change(&mut self, key: &'static str, value: Value, urgent: bool) {
        if !self.model.change(key, value) {
            return;
        }
        self.ui.presets.note_change(key);
        let due = Instant::now() + if urgent { Duration::ZERO } else { WRITE_DELAY };
        self.write_due = Some(self.write_due.map_or(due, |d| d.min(due)));
        if key.starts_with("glass.") {
            self.apply_look();
        }
    }

    /// Writes the queued edits to `settings.json`. A write that fails is tried again after the back-off of
    /// [`Model::retry_delay`] (1 s, 2 s, 4 s, 8 s, then every 10 s), not at once and not never.
    pub(super) fn flush(&mut self) {
        self.write_due = None;
        if self.model.queue.is_empty() {
            return;
        }
        let Some(path) = self.path.clone() else {
            return;
        };
        match self.model.flush(&path) {
            Ok(()) => {
                if self.status.as_ref().is_some_and(|s| s.error) {
                    self.status = None;
                }
            }
            Err(e) => {
                self.set_status(format!("Could not save: {e}"), true);
                if let Some(wait) = self.model.retry_delay() {
                    self.write_due = Some(Instant::now() + wait);
                }
            }
        }
        self.apply_look();
    }

    /// The file changed under us (the shell wrote a key, or somebody edited it): show it.
    pub(super) fn reload(&mut self) {
        self.reload_due = None;
        let Some(path) = self.path.clone() else {
            return;
        };
        if !self.model.queue.is_empty() {
            // Edits first. The reload is not re-armed: the write that empties the queue changes the file, and that
            // change brings the next reload. When the write timer has nothing pending (or ran out), write now.
            if write_is_due(self.write_due, Instant::now()) {
                self.flush();
            }
            return;
        }
        match self.model.reload(&path) {
            Ok(changed) => {
                if self.status.as_ref().is_some_and(|s| s.error) {
                    self.status = None;
                    self.window.request_redraw();
                }
                if changed {
                    self.apply_look();
                    self.window.request_redraw();
                }
            }
            Err(e) => log::warn!("settings not read: {e}"),
        }
    }

    /// The window's own glass follows `glass.scheme` and `glass.appearance` (opacity is left out: a window at 0 cannot be
    /// used to put it back).
    pub(super) fn apply_look(&mut self) {
        let dark = is_dark(self.model.settings.glass.scheme, self.sys.dark_theme);
        let appearance = self.model.settings.glass.appearance;
        if (dark, appearance) == self.applied {
            return;
        }
        self.applied = (dark, appearance);
        self.gfx.set_look(&glass_look(appearance, !dark), dark);
        self.window
            .set_theme(Some(if dark { Theme::Dark } else { Theme::Light }));
        self.ctx.set_theme(if dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });
        self.window.request_redraw();
    }

    fn open_settings_file(&mut self) {
        self.flush();
        let Some(path) = self.path.clone() else {
            return;
        };
        // A first start has no file yet: write an empty object so there is something to open (the defaults need no keys).
        if !path.exists() {
            if let Err(e) = dbb_config::atomic_write(&path, "{}\n") {
                self.set_status(format!("Could not prepare settings.json: {e}"), true);
            }
        }
        if path.is_file() {
            if let Err(e) = os::open_path(&path) {
                self.set_status(e, true);
            }
        }
    }

    fn reset(&mut self) {
        self.flush();
        let Some(path) = self.path.clone() else {
            return;
        };
        let _ = std::fs::copy(&path, path.with_extension("json.bak"));
        match dbb_config::update(&path, reset) {
            Ok(settings) => {
                self.model.settings = settings;
                self.apply_look();
                self.set_status("Settings are back to their defaults.", false);
            }
            Err(e) => self.set_status(format!("Could not reset: {e}"), true),
        }
    }

    fn pick_program(&mut self) {
        if self.env.picking {
            return;
        }
        let owner = hwnd_of(&*self.window).map_or(0, |h| h.0 as isize);
        let proxy = self.proxy.clone();
        let spawned = std::thread::Builder::new()
            .name("file-picker".into())
            .spawn(move || {
                let picked = os::pick_program(owner);
                let _ = proxy.send_event(UserEvent::Picked(picked));
            });
        match spawned {
            Ok(_) => self.env.picking = true,
            Err(e) => self.set_status(format!("Could not open the file picker: {e}"), true),
        }
    }

    pub(super) fn pin_program(&mut self, path: &std::path::Path) {
        let pin = pins::pin_from_path(&path.to_string_lossy());
        let mut list = self.model.settings.dock.pinned.clone();
        if pins::add(&mut list, pin) {
            self.change("dock.pinned", Value::Pins(list), true);
        } else {
            self.set_status("That app is already pinned.", false);
        }
    }
}
