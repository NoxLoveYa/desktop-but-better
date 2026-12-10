//! The tray row of the bars: what is drawn of it, the chevron's toggle and its write, and how the bar follows the settings file.

use dbb_config::Settings;
use windows::Win32::Foundation::HWND;

use super::platform::kill_timer;
use super::present::present;
use super::{draw_key, TopBars, TrayDraw, TrayView, TIMER_TRAY_DWELL};
use crate::bar::window::BarWindow;
use crate::msgs;
use crate::top_bar::tray_row::MAX_INLINE;
use crate::top_bar::{tip, tray_write};

impl TopBars {
    /// A click on the chevron of bar `device`: its icons are shown or hidden, on that monitor only. The state is drawn at
    /// once (that bar alone) and written to the settings file (`top_bar.tray_expanded` of the monitor; the settings watch
    /// applies it again, which changes nothing).
    pub(super) fn toggle_tray(
        &mut self,
        device: &str,
        bars: &mut [BarWindow],
        settings: &Settings,
    ) {
        if self.status.tray.is_none() {
            return;
        }
        let Some(st) = self.states.get_mut(device) else {
            return;
        };
        st.tray_shown = !st.tray_shown;
        let expanded = st.tray_shown;
        // The icons of this bar are going or coming: whatever the pointer was on there is forgotten (an open pop-up is closed).
        self.tray_leave(device);
        tip::hide(HWND(msgs::app_hwnd() as *mut _));
        kill_timer(TIMER_TRAY_DWELL);
        // The write is a worker's (the UI thread never waits for the disk); clicks that come while it writes are coalesced.
        self.tray_seq += 1;
        tray_write::queue(device, expanded, self.tray_seq);
        self.refresh_of_devices(bars, settings, &[device.to_string()]);
        self.tray_draw = self.current_draw_key();
        self.rehover(bars, settings);
    }

    /// Draws the bars of `devices` again from their state.
    pub(super) fn refresh_of_devices(
        &mut self,
        bars: &mut [BarWindow],
        settings: &Settings,
        devices: &[String],
    ) {
        for bar in bars.iter_mut().filter(|b| devices.contains(&b.device)) {
            if let Some(st) = self.states.get_mut(&bar.device) {
                present(
                    st,
                    bar,
                    settings,
                    &self.clock_text,
                    self.fronts.get(&bar.device),
                    &self.status,
                );
            }
        }
    }

    /// The number of tray icons the widest bar draws now (the icons past it are in the popover): what [`draw_key`] counts as
    /// visible. Before any bar was laid out: all that a bar could hold.
    fn drawn_icons(&self) -> usize {
        self.states
            .values()
            .filter_map(|s| s.frame.as_ref())
            .map(|f| f.tray_icons.len())
            .max()
            .unwrap_or(MAX_INLINE)
    }

    fn current_draw_key(&self) -> Option<TrayDraw> {
        draw_key(
            self.status.tray.as_ref(),
            self.drawn_icons(),
            self.states.values().any(|s| s.tray_shown),
        )
    }

    /// Takes the latest tray row (the gestures and the tips read it) and says whether the bars must be drawn again: only a
    /// change of [`draw_key`] does. The key is kept as the one last drawn.
    pub(super) fn take_tray(&mut self, view: Option<TrayView>) -> bool {
        self.status.tray = view;
        let key = self.current_draw_key();
        key != std::mem::replace(&mut self.tray_draw, key.clone())
    }

    /// What the pointer was doing on the icons of bar `device` is over (the bar went away or was made again): a pop-up that an
    /// icon was told to open is closed, a tip that is up goes (the media item's too), the dwell is cancelled.
    pub(super) fn tray_leave(&mut self, device: &str) {
        // The media item's and the microphone's tip, up or waiting for its dwell, are over as well.
        if self.media_tip.leave(device) | self.mic_tip.leave(device) {
            tip::hide(HWND(msgs::app_hwnd() as *mut _));
            kill_timer(TIMER_TRAY_DWELL);
        }
        if self.tray_device.as_deref() != Some(device) {
            return;
        }
        if let Some(view) = self.status.tray.as_ref() {
            for (i, events) in self.gestures.leave(&view.icons).send {
                self.tray_send(device, i, events);
            }
        }
        tip::hide(HWND(msgs::app_hwnd() as *mut _));
        kill_timer(TIMER_TRAY_DWELL);
        self.tray_device = None;
    }

    /// A tray icon appeared, went away or changed, or `top_bar.tray` or `top_bar.tray_expanded` did: the chevron is shown
    /// while the host is on and at least one icon is visible (with the icons after it on the monitors whose bar shows them),
    /// and the bars are drawn again only when that differs from what they show. A change of one monitor's state draws that
    /// monitor's bar only.
    pub fn on_tray(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        let stale = tray_write::pending(self.tray_seq);
        let mut flipped: Vec<String> = Vec::new();
        for (device, st) in self.states.iter_mut() {
            let shown = follow_setting(
                settings.top_bar.tray_expanded.get(device),
                &mut st.tray_seen,
                st.tray_shown,
                stale,
            );
            if shown != std::mem::replace(&mut st.tray_shown, shown) {
                flipped.push(device.clone());
            }
        }
        let view = if settings.top_bar.tray {
            let icons = crate::tray::snapshot();
            (!icons.is_empty()).then_some(TrayView { icons })
        } else {
            None
        };
        let list_changed = view != self.status.tray;
        if !list_changed && flipped.is_empty() {
            return;
        }
        // The icons the pointer was on may be gone: what it had open is closed first, against the old list.
        if let (true, Some(old), Some(device)) = (
            list_changed,
            self.status.tray.as_ref(),
            self.tray_device.clone(),
        ) {
            let still = view.as_ref().map(|v| v.icons.as_slice());
            if still.is_none_or(|s| self.gestures.hovered(s).is_none()) {
                let hover = self.gestures.leave(&old.icons);
                for (i, events) in hover.send {
                    self.tray_send(&device, i, events);
                }
                tip::hide(HWND(msgs::app_hwnd() as *mut _));
            }
        }
        // The latest list is kept for the gestures and the tips; the bars are drawn again only when what they show changed.
        let draw_all = list_changed && self.take_tray(view);
        if draw_all {
            self.refresh(bars, settings);
        } else if !flipped.is_empty() {
            self.refresh_of_devices(bars, settings, &flipped);
            self.tray_draw = self.current_draw_key();
        }
        if draw_all || !flipped.is_empty() {
            self.rehover(bars, settings);
        }
    }
}

/// Whether the tray icons are shown on one monitor: the settings file's value for it when it differs from the one seen last
/// (`seen`: an edit of the file, or the chevron's own write read back), else `current`, which the chevron may have flipped
/// before the file was read back. `stale`: the last click's write is not over, so a value that is not the one the click set
/// is an echo of an older write (a double click: the first write read back after the second click) and is left alone.
pub(super) fn follow_setting(setting: bool, seen: &mut bool, current: bool, stale: bool) -> bool {
    if setting == *seen || (stale && setting != current) {
        return current;
    }
    *seen = setting;
    setting
}
