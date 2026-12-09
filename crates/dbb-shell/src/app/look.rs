//! The glass look of bars and popups, and the refraction sources of the bars.

use dbb_win::comp::SystemWatch;

use crate::bar::render;
use crate::bar::window::{BarWindow, Kind};
use crate::fullscreen::FullscreenState;
use crate::monitors::MonitorDesc;
use crate::msgs;

use super::{monitor_at, App};

impl App {
    /// Tells every bar what refraction depends on: the setting, the environment, whether a fullscreen app runs on its
    /// monitor, and which monitor that is. A bar changes mode (starts, hands over, pauses, stops its source) only when
    /// one of them changed. Menus and popovers hear of the same facts (`popup::set_backdrop_facts`) and refract too.
    pub(super) fn sync_refraction(&mut self) {
        let on = self.settings.glass.mode == dbb_config::GlassMode::Refraction;
        let env_ok = self.glass_env.refraction_ok();
        crate::popup::set_backdrop_facts(crate::popup::backdrop::Facts {
            setting: on,
            env_ok,
            monitors: self
                .monitors
                .iter()
                .map(|m| (m.device.clone(), m.info()))
                .collect(),
            fullscreen: self.fullscreen_devices(),
        });
        let bars = self
            .top_bars
            .iter_mut()
            .map(|b| (b, true))
            .chain(self.docks.iter_mut().map(|b| (b, false)));
        for (bar, top_bar) in bars {
            // A dock that slides to another monitor, hides or slides in or out of its place (`dock.space = autohide`) is
            // paused like under a fullscreen app (option B shows).
            // A bar that slides out over a fullscreen app (`bars_anim`) keeps its glass until it is gone.
            let hidden = (self
                .fullscreen
                .get(&bar.device)
                .is_some_and(FullscreenState::hidden)
                && !self.bars_anim.holds(bar.hwnd()))
                || self.dock_ui.is_paused(bar);
            let monitor = self
                .monitors
                .iter()
                .find(|m| m.device == bar.device)
                .map(MonitorDesc::info);
            let glass = bar.glass();
            // The top bar's backdrop is its own strip (see `refraction::clamp_to_strip`), the dock's the whole monitor.
            glass.set_strip_only(top_bar);
            glass.set_monitor(monitor);
            glass.set_fullscreen(hidden);
            glass.set_refraction(on, env_ok);
        }
        self.after_backdrop();
    }

    /// A retry trigger (unlock, display change): a source that failed starts again.
    pub(super) fn retry_refraction(&mut self) {
        // A capture device removal that sent this is logged again if it happens again.
        crate::glass_window::rearm_removal_log();
        for bar in self.top_bars.iter_mut().chain(self.docks.iter_mut()) {
            bar.glass().retry_refraction();
        }
        crate::popup::retry_refraction();
        self.after_backdrop();
    }

    /// A refraction source has a frame (or its capture closed): every bar takes the frame of its own source.
    pub(super) fn on_backdrop(&mut self) {
        msgs::take_backdrop();
        for bar in self.top_bars.iter_mut().chain(self.docks.iter_mut()) {
            bar.glass().on_backdrop_wake();
        }
        crate::popup::on_backdrop_wake();
        self.after_backdrop();
    }

    /// The deadline timer fired: the capped frame, the first-frame wait or a fade step is due.
    pub(super) fn on_backdrop_timer(&mut self) {
        if let Some(t) = self.backdrop_timer.as_mut() {
            t.fired();
        }
        for bar in self.top_bars.iter_mut().chain(self.docks.iter_mut()) {
            bar.glass().on_backdrop_deadline();
        }
        crate::popup::on_backdrop_deadline();
        self.after_backdrop();
    }

    /// After anything that may have changed what a refraction window waits for: what depends on a scheme that followed
    /// the backdrop is drawn again, and the one deadline timer is set for the earliest deadline (or cancelled).
    fn after_backdrop(&mut self) {
        // The scheme that follows the backdrop is per window (and a cross-fade steps every 16 ms): only the bars whose
        // look changed draw their content again.
        let mut changed: Vec<isize> = Vec::new();
        for bar in self.top_bars.iter_mut().chain(self.docks.iter_mut()) {
            if bar.glass().take_look_changed() {
                changed.push(bar.hwnd());
            }
        }
        if !changed.is_empty() {
            // Timed under `DBB_TRACE`: what a fade step costs the UI thread (16 ms apart for 250 ms).
            crate::trace::timed("scheme step: top bars", || {
                self.top
                    .refresh_of(&mut self.top_bars, &self.settings, &changed)
            });
            crate::trace::timed("scheme step: docks", || {
                self.dock_ui.on_look_of(&mut self.docks, &changed)
            });
            // An open menu or popover follows the scheme of its dock (rounded to 0 or 1: it draws once per flip).
            if self.popup_dock.is_some_and(|h| changed.contains(&h)) {
                self.sync_popup_look();
            }
        }
        // The popups' refraction windows wait for the same timer (they scheme and draw themselves, see `popup::Host`).
        let deadline = self
            .top_bars
            .iter_mut()
            .chain(self.docks.iter_mut())
            .filter_map(|b| b.glass().backdrop_deadline())
            .chain(crate::popup::backdrop_deadline())
            .min();
        if let Some(t) = self.backdrop_timer.as_mut() {
            t.set(deadline);
        }
    }

    /// The look of the bars now: `glass.*` from the settings, the theme, transparency and high contrast from Windows.
    pub(super) fn look(&self) -> crate::glass_window::Look {
        render::look(&self.settings.glass, &self.glass_env)
    }

    /// `accent.color` and `accent.highlights` as the painters take them now (`accent::set`, the docks): the file's value, the
    /// Windows accent (read again; `ColorValues` brings us here through `on_system`) and high contrast. Nothing is drawn;
    /// `true` when the accent differs from the one in use.
    pub(super) fn take_accent(&mut self) -> bool {
        let system = self._system.as_ref().and_then(SystemWatch::accent);
        if self.settings.accent.color == dbb_config::AccentColor::System && system.is_none() {
            crate::accent::warn_unreadable();
        }
        let (rgb, highlights) = crate::accent::state(
            &self.settings.accent,
            system,
            self.glass_env.high_contrast.is_some(),
        );
        let changed = crate::accent::set(rgb, highlights);
        self.dock_ui.set_accent(rgb) | changed
    }

    /// [`take_accent`](Self::take_accent), and when the accent changed the top bars and docks draw again and the pinned
    /// popovers that were made with another one are made again (an open menu or popover reads it when it paints next).
    pub(super) fn sync_accent(&mut self) {
        if self.take_accent() {
            self.top.refresh(&mut self.top_bars, &self.settings);
            self.dock_ui.on_look(&mut self.docks);
            self.refresh_pinned();
        }
    }

    /// The look of a bar of `kind`: the same for all, except that a top bar's glass strip has its own opacity.
    pub(super) fn look_of(&self, kind: Kind) -> crate::glass_window::Look {
        match kind {
            Kind::TopBar => {
                render::top_bar_look(self.look(), self.settings.top_bar.background_opacity)
            }
            Kind::Dock => self.look(),
        }
    }

    /// The look of a menu or popover opening at `anchor`: the look of the dock on that anchor's monitor
    /// (`render::popup_look`). Remembers the dock, so the popup follows its scheme while it is open (`sync_popup_look`).
    pub(super) fn popup_look(&mut self, anchor: crate::popup::Anchor) -> crate::glass_window::Look {
        let (x, y) = crate::popup::screen::anchor_point(anchor);
        let device = monitor_at(&self.monitors, x, y);
        self.popup_dock = device
            .and_then(|device| self.docks.iter().find(|d| d.device == device))
            .map(BarWindow::hwnd);
        self.popup_look_now()
    }

    /// The look the open popup should have now: that of its dock (`popup_dock`), the bars' own without one.
    pub(super) fn popup_look_now(&self) -> crate::glass_window::Look {
        let dock = self
            .popup_dock
            .and_then(|h| self.docks.iter().find(|d| d.hwnd() == h));
        render::popup_look(self.look(), dock.map(BarWindow::look))
    }

    /// An open popup takes the look it should have now (it draws again only if that differs from the one it has). Only
    /// where the look may have changed: after a system or settings change, and when the scheme of its dock moved.
    pub(super) fn sync_popup_look(&self) {
        if crate::popup::any_open() {
            crate::popup::set_look(self.popup_look_now());
        }
    }

    /// A system setting changed (transparency, theme, high contrast, animations) or the GPU device was lost: every bar
    /// takes the new look and draws again, and a GPU side that failed or was lost is built again.
    /// The power notification brought the energy-saver value. The registration's own first notification (and any repeat)
    /// carries what the app already knows: only a change reads the system again.
    pub(super) fn on_energy_saver(&mut self, on: bool) {
        if self.glass_env.energy_saver != on {
            msgs::post_system();
        }
        self.energy_saver = Some(on);
    }
}
