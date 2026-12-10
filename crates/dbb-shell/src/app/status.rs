//! The keyboard layout, Bluetooth and system stats items in the app (`docs/status-items-extra.md` 3, 4.8, 5.6, 6.2): each
//! worker runs while its setting is on, follows the events the OS layer posts, and hands the bars what to show. The stats
//! also have a sampling gate (`crate::stats::Gate`): the app tells the worker whenever one of its inputs changes.

use std::time::Duration;

use dbb_config::{StatsStyle, StatsTempUnit, TopBar};
use dbb_win::{keyboard::Hkl, stats::Wanted};
use windows::Win32::Foundation::HWND;

use super::App;
use crate::stats::{self, Gate};

/// What the three items know that is not in a setting.
#[derive(Debug)]
pub(super) struct StatusState {
    /// The last foreground window that is not ours: the layout is read from it (`keyboard::next_foreground`).
    keyboard_fg: isize,
    /// The layout read last; it stays when a read fails (the window or its thread is gone).
    keyboard_hkl: Option<Hkl>,
    /// Some display is on (`GUID_CONSOLE_DISPLAY_STATE`; only registered while the stats item is on).
    display_on: bool,
    /// The session is not locked or disconnected.
    unlocked: bool,
    /// The PC is not suspended.
    awake: bool,
}

impl Default for StatusState {
    fn default() -> Self {
        Self {
            keyboard_fg: 0,
            keyboard_hkl: None,
            display_on: true,
            unlocked: true,
            awake: true,
        }
    }
}

/// Which items a set of changed settings keys (`dbb_config::changed_keys`) asks the app to look at again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Touched {
    /// `top_bar.keyboard`: the worker starts or stops.
    pub(super) keyboard_service: bool,
    /// `top_bar.keyboard_label`: the text is made again.
    pub(super) keyboard_text: bool,
    /// `top_bar.bluetooth`: the worker starts or stops.
    pub(super) bluetooth: bool,
    /// `top_bar.stats`: the worker starts or stops, and the displays' notification with it.
    pub(super) stats_service: bool,
    /// The values, the style, the unit or the interval of the stats item: the segments and the gate are made again.
    pub(super) stats_view: bool,
}

impl Touched {
    pub(super) fn of(keys: &[String]) -> Self {
        let has = |k: &str| keys.iter().any(|key| key == k);
        Self {
            keyboard_service: has("top_bar.keyboard"),
            keyboard_text: has("top_bar.keyboard_label"),
            bluetooth: has("top_bar.bluetooth"),
            stats_service: has("top_bar.stats"),
            stats_view: keys.iter().any(|k| {
                matches!(
                    k.as_str(),
                    "top_bar.stats_cpu"
                        | "top_bar.stats_ram"
                        | "top_bar.stats_gpu"
                        | "top_bar.stats_gpu_temp"
                        | "top_bar.stats_net"
                        | "top_bar.stats_style"
                        | "top_bar.stats_interval"
                        | "top_bar.stats_temp_unit"
                )
            }),
        }
    }
}

/// The values the bar shows (the `top_bar.stats_*` keys).
pub(super) fn bar_values(top: &TopBar) -> Wanted {
    Wanted {
        cpu: top.stats_cpu,
        ram: top.stats_ram,
        gpu: top.stats_gpu,
        gpu_temp: top.stats_gpu_temp,
        net: top.stats_net,
    }
}

fn any_value(w: &Wanted) -> bool {
    w.cpu || w.ram || w.gpu || w.gpu_temp || w.net
}

/// A worker follows its setting: started while it is on, stopped while it is off. Both are harmless when repeated (a worker that
/// runs is not started twice, one that does not run has nothing to stop).
fn follow(on: bool, start: fn(), stop: fn()) {
    if on {
        start();
    } else {
        stop();
    }
}

impl App {
    // --- keyboard layout ---------------------------------------------------------------------------------------------

    /// `top_bar.keyboard` decides whether the keyboard worker runs: no thread, registry watch or language bar sink while it is
    /// off (the item and an open keyboard popover go).
    pub(super) fn sync_keyboard(&mut self) {
        follow(
            self.settings.top_bar.keyboard,
            crate::keyboard::start,
            crate::keyboard::stop,
        );
        if self.settings.top_bar.keyboard {
            self.status.keyboard_fg = crate::keyboard::last_foreground(self.status.keyboard_fg);
        } else {
            self.status.keyboard_hkl = None;
        }
        self.read_keyboard();
        crate::popup::content_changed();
    }

    /// The keyboard worker or the shell hook reported a change (the list, or a layout switched): the item reads the state
    /// again, and the keyboard popover when it is open (no other popup has anything to redraw).
    pub(super) fn on_keyboard(&mut self) {
        crate::msgs::take_keyboard();
        self.keyboard_foreground();
        if crate::keyboard::popover_open() {
            crate::popup::content_changed();
        }
    }

    /// The foreground changed (`on_foreground`) or the layout may have: the layout of the front app of another program is
    /// read again. A read and one comparison while the item is on, nothing while it is off.
    pub(super) fn keyboard_foreground(&mut self) {
        // With one layout (or none) the item is hidden: no foreground lookup either. The list becoming longer comes as
        // `Change::List` and reads the foreground then.
        if !self.settings.top_bar.keyboard {
            return;
        }
        if !dbb_win::keyboard::shown() {
            self.read_keyboard();
            return;
        }
        self.status.keyboard_fg = crate::keyboard::last_foreground(self.status.keyboard_fg);
        self.read_keyboard();
    }

    /// The text the bars show: the code (or the name) of the layout of the front app, `None` while the item is off or there is
    /// nothing to switch to. While the item is not shown this is a length check under a lock and a comparison with `None`:
    /// no copy of the list, no layout read.
    fn read_keyboard(&mut self) {
        let top = &self.settings.top_bar;
        let mut text = None;
        if top.keyboard && dbb_win::keyboard::shown() {
            let state = dbb_win::keyboard::state();
            let read = (self.status.keyboard_fg != 0)
                .then(|| dbb_win::keyboard::current(HWND(self.status.keyboard_fg as *mut _)))
                .flatten();
            // A read that failed keeps the last layout (the window is gone).
            self.status.keyboard_hkl = read.or(self.status.keyboard_hkl);
            text = crate::keyboard::item_for(&state, self.status.keyboard_hkl, top.keyboard_label);
        }
        self.top
            .on_keyboard(&mut self.top_bars, &self.settings, text);
    }

    // --- Bluetooth ----------------------------------------------------------------------------------------------------

    /// `top_bar.bluetooth` decides whether the Bluetooth worker runs: no thread, radio or device watcher while it is off.
    pub(super) fn sync_bluetooth(&mut self) {
        follow(
            self.settings.top_bar.bluetooth,
            crate::bluetooth::start,
            crate::bluetooth::stop,
        );
        self.read_bluetooth();
        crate::popup::content_changed();
    }

    /// The Bluetooth worker reported a change: the rune and an open Bluetooth popover read the state again.
    pub(super) fn on_bluetooth(&mut self) {
        crate::msgs::take_bluetooth();
        self.read_bluetooth();
        crate::popup::content_changed();
    }

    fn read_bluetooth(&mut self) {
        let glyph = if self.settings.top_bar.bluetooth {
            crate::bluetooth::glyph_for(&dbb_win::bluetooth::state())
        } else {
            None
        };
        self.top
            .on_bluetooth(&mut self.top_bars, &self.settings, glyph);
    }

    // --- system stats -------------------------------------------------------------------------------------------------

    /// `top_bar.stats` decides whether the stats worker runs and whether the displays' notification is registered: nothing
    /// samples, nothing is registered and no thread exists while it is off.
    pub(super) fn sync_stats(&mut self) {
        let on = self.settings.top_bar.stats;
        follow(on, stats::start, stats::stop);
        if !on {
            self.status.display_on = true;
        }
        if let Some(t) = &mut self.triggers {
            t.set_screen(on);
        }
        self.on_stats_input();
    }

    /// An input of the stats item changed (a value, the style, the unit or the interval): the segments and the gate are made
    /// again, and the popover is told the unit before it reads.
    pub(super) fn on_stats_input(&mut self) {
        stats::set_fahrenheit(self.settings.top_bar.stats_temp_unit == StatsTempUnit::Fahrenheit);
        self.read_stats();
        self.sync_stats_gate();
        crate::popup::content_changed();
    }

    /// The worker's text changed or the popover is open (a tick), or a gate input changed (`WM_APP_STATS`).
    pub(super) fn on_stats(&mut self) {
        crate::msgs::take_stats();
        self.on_stats_input();
    }

    fn read_stats(&mut self) {
        let top = &self.settings.top_bar;
        let inputs = if top.stats {
            crate::top_bar::stats_item::inputs(top, &stats::shown(), &dbb_win::stats::info())
        } else {
            None
        };
        self.top
            .on_stats(&mut self.top_bars, &self.settings, inputs);
    }

    /// Tells the worker how often to read now (`stats::rate`): after every change of an input of the gate.
    pub(super) fn sync_stats_gate(&mut self) {
        let top = &self.settings.top_bar;
        if !top.stats {
            return;
        }
        let values = bar_values(top);
        let gate = Gate {
            setting: true,
            any_value_on: any_value(&values),
            shown_on_a_visible_bar: stats::visible_bar(
                &self.top.stats_devices(),
                &self.fullscreen_devices(),
            ),
            popover_shown: stats::popover_shown(),
            display_on: self.status.display_on,
            unlocked: self.status.unlocked,
            awake: self.status.awake,
            interval: Duration::from_secs(u64::from(top.stats_interval)),
        };
        stats::apply(&gate, values, top.stats_style == StatsStyle::Graph);
    }

    /// The displays all went dark or one came on (`GUID_CONSOLE_DISPLAY_STATE`).
    pub(super) fn on_displays(&mut self, on: bool) {
        self.status.display_on = on;
        self.sync_stats_gate();
    }

    /// A session change (`WM_WTSSESSION_CHANGE`): locked and disconnected sessions do not read.
    pub(super) fn on_status_session(&mut self, change: usize) {
        self.status.unlocked = stats::session_unlocked(change, self.status.unlocked);
        self.sync_stats_gate();
    }

    /// The PC suspends or wakes: no reading while it sleeps; the Bluetooth watchers may have stopped meanwhile.
    pub(super) fn on_status_power(&mut self, resumed: bool) {
        self.status.awake = resumed;
        if resumed {
            dbb_win::bluetooth::rebind();
        }
        self.sync_stats_gate();
    }

    /// The monitors changed (`WM_DISPLAYCHANGE`): the stats pick the GPU again.
    pub(super) fn status_display_changed(&mut self) {
        if self.settings.top_bar.stats {
            dbb_win::stats::repick_gpu();
        }
    }

    /// The settings keys that changed: each item looks at what its keys touch.
    pub(super) fn apply_status_settings(&mut self, keys: &[String]) {
        let touched = Touched::of(keys);
        if touched.keyboard_service {
            self.sync_keyboard();
        } else if touched.keyboard_text {
            self.read_keyboard();
            crate::popup::content_changed();
        }
        if touched.bluetooth {
            self.sync_bluetooth();
        }
        if touched.stats_service {
            self.sync_stats();
        } else if touched.stats_view {
            self.on_stats_input();
        }
    }

    /// The three workers end with the app.
    pub(super) fn stop_status_workers(&self) {
        crate::keyboard::stop();
        crate::bluetooth::stop();
        stats::stop();
    }
}

#[cfg(test)]
mod tests;
