//! The microphone item in the bars (`docs/audio-items.md` 5): what it shows, the left click that mutes, and its hover tip.

use dbb_config::Settings;
use dbb_win::audio::mic;
use windows::Win32::Foundation::HWND;

use super::media_state::{TipTimer, TIP_DWELL_MS};
use super::platform::{kill_timer, set_timer};
use super::pointer::TIP_GAP;
use super::{TopBars, TIMER_TRAY_DWELL};
use crate::bar::window::BarWindow;
use crate::microphone;
use crate::msgs;
use crate::top_bar::compose::Item;
use crate::top_bar::{tip, tray_row};

impl TopBars {
    /// The microphone worker reported a change (the mute, an app that starts or stops capturing, a device), or the settings
    /// did: the item is taken again, and the bars are drawn again only when it differs from the one shown. A tip that is up
    /// and says something else than it does now goes.
    pub fn on_mic(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        let state = mic::state();
        let view = settings
            .top_bar
            .microphone
            .then(|| microphone::view(settings.top_bar.microphone_show, &state))
            .flatten();
        let tip = || Some(microphone::tip_line(&state, mic::level_wanted()));
        if self.mic_tip.changed(tip) {
            tip::hide(HWND(msgs::app_hwnd() as *mut _));
        }
        if view != self.status.microphone {
            self.status.microphone = view;
            self.refresh(bars, settings);
        }
    }

    /// A left click on the item: every target endpoint is muted, or unmuted when all were muted. The shared state changes at
    /// once, so the glyph follows in this turn; the worker's echo finds it drawn.
    pub(super) fn toggle_mic(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        microphone::toggle_muted();
        self.on_mic(bars, settings);
    }

    /// The pointer moved onto the microphone of bar `device`, or off it (`to` is any other item or none): the tip waits for
    /// the dwell, and a tip that is up goes. It shares the tray's dwell timer: the pointer is on one item at a time.
    pub(super) fn mic_hover(&mut self, device: &str, to: Option<Item>) {
        match self.mic_tip.hover(device, to == Some(Item::Microphone)) {
            TipTimer::Keep => {}
            TipTimer::Arm => set_timer(TIMER_TRAY_DWELL, TIP_DWELL_MS),
            TipTimer::Stop => {
                tip::hide(HWND(msgs::app_hwnd() as *mut _));
                // A tray icon the pointer went onto has armed its own dwell on this timer.
                if !matches!(to, Some(Item::TrayIcon(_))) {
                    kill_timer(TIMER_TRAY_DWELL);
                }
            }
        }
    }

    /// The item was clicked: the tip, up or not yet, does not show for this visit.
    pub(super) fn mic_tip_click(&mut self) {
        if self.mic_tip.click() {
            tip::hide(HWND(msgs::app_hwnd() as *mut _));
            kill_timer(TIMER_TRAY_DWELL);
        }
    }

    /// The pointer rested on the microphone: its tip shows in a label under it.
    pub(super) fn on_mic_dwell(&mut self, device: &str) {
        let Some((plate, monitor)) = self.plate_on_screen(device, Item::Microphone) else {
            return;
        };
        let dpi = self
            .states
            .get(device)
            .and_then(|s| s.geometry)
            .map_or(96, |g| g.dpi);
        let text = microphone::tip_line(&mic::state(), mic::level_wanted());
        let (cx, y) = tray_row::anchor_of(plate);
        tip::show(
            HWND(msgs::app_hwnd() as *mut _),
            &text,
            cx,
            y + crate::bar::scale(TIP_GAP, dpi),
            monitor.left,
            monitor.right,
            dpi,
        );
        self.mic_tip.show(&text);
    }
}
