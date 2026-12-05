//! What a popup window needs to know to refract (docs/shell-design.md 5.3): the facts the app knows and the popup does
//! not, kept for the thread. The popup windows are `GlassWindow`s and run the same mode machine as the bars; the host
//! (`popup::Host`) only feeds them: the setting and the environment, the monitor each window is on and whether a
//! fullscreen app runs there, and which windows of ours never show in a backdrop. Pure: no window, no clock.

use dbb_win::monitor::MonitorInfo;

/// What the app tells the popups, as `App::sync_refraction` has it for the bars.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    /// `glass.mode` is `refraction`.
    pub setting: bool,
    /// Transparency effects on, no high contrast, no energy saver (`Env::refraction_ok`).
    pub env_ok: bool,
    /// Every monitor by device name (`\\.\DISPLAY1`).
    pub monitors: Vec<(String, MonitorInfo)>,
    /// The devices with a fullscreen app that hides the bars.
    pub fullscreen: Vec<String>,
    /// The windows of the bars: never behind a popup's glass (a popup is not its own backdrop, and the glass of a bar is
    /// not what the user sees through a menu).
    pub bars: Vec<isize>,
}

/// What one popup window gets of the facts, for the monitor it is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub monitor: Option<MonitorInfo>,
    /// A fullscreen app covers that monitor: the window shows option B.
    pub fullscreen: bool,
}

impl Facts {
    /// The monitor and the fullscreen state of `device`. A device the app does not list (a monitor that was just
    /// plugged, one that is gone) has no monitor: the window stays option B until the app says.
    pub fn place(&self, device: Option<&str>) -> Place {
        let Some(device) = device else { return Place { monitor: None, fullscreen: false } };
        let monitor = self.monitors.iter().find(|(d, _)| d == device).map(|(_, m)| *m);
        Place { monitor, fullscreen: self.fullscreen.iter().any(|d| d == device) }
    }

    /// The windows left out of the backdrop of a popup: the bars, `popups` (the windows of every popup that exists: its
    /// own levels, and the ones opened before it), each once, in that order.
    pub fn exclusions(&self, popups: &[isize]) -> Vec<isize> {
        let mut all = self.bars.clone();
        for &h in popups {
            if !all.contains(&h) {
                all.push(h);
            }
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(handle: isize, x: i32) -> MonitorInfo {
        MonitorInfo { handle, x, y: 0, w: 2560, h: 1440, refresh_hz: 144 }
    }

    fn facts() -> Facts {
        Facts {
            setting: true,
            env_ok: true,
            monitors: vec![(r"\\.\DISPLAY1".into(), monitor(1, 0)), (r"\\.\DISPLAY2".into(), monitor(2, 2560))],
            fullscreen: vec![r"\\.\DISPLAY2".into()],
            bars: vec![10, 11, 12],
        }
    }

    #[test]
    fn nothing_is_asked_by_default() {
        let f = Facts::default();
        assert!(!f.setting, "option B until the app says refraction");
        assert_eq!(f.place(Some(r"\\.\DISPLAY1")), Place { monitor: None, fullscreen: false });
    }

    #[test]
    fn a_window_gets_the_monitor_and_the_fullscreen_state_of_its_own_device() {
        let f = facts();
        assert_eq!(f.place(Some(r"\\.\DISPLAY1")), Place { monitor: Some(monitor(1, 0)), fullscreen: false });
        assert_eq!(f.place(Some(r"\\.\DISPLAY2")), Place { monitor: Some(monitor(2, 2560)), fullscreen: true });
    }

    #[test]
    fn a_window_on_no_known_monitor_has_none_and_so_stays_option_b() {
        let f = facts();
        assert_eq!(f.place(None).monitor, None);
        assert_eq!(f.place(Some(r"\\.\DISPLAY9")).monitor, None);
    }

    #[test]
    fn the_exclusions_are_the_bars_then_every_popup_window_once() {
        let f = facts();
        assert_eq!(f.exclusions(&[20, 21, 11, 20]), vec![10, 11, 12, 20, 21]);
        assert_eq!(f.exclusions(&[]), vec![10, 11, 12]);
        assert_eq!(Facts::default().exclusions(&[5]), vec![5]);
    }
}
