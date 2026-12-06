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
        let Some(device) = device else {
            return Place {
                monitor: None,
                fullscreen: false,
            };
        };
        let monitor = self
            .monitors
            .iter()
            .find(|(d, _)| d == device)
            .map(|(_, m)| *m);
        Place {
            monitor,
            fullscreen: self.fullscreen.iter().any(|d| d == device),
        }
    }

    /// What a parked popup window keeps its capture session for: the setting, the environment and the monitors. When one
    /// of them changes the session may not serve the next popup (refraction off, another monitor layout): the pool is
    /// released. Fullscreen apps pause a source, they do not end it.
    pub fn keeps_pool(&self, newer: &Facts) -> bool {
        newer.setting && newer.env_ok && self.monitors == newer.monitors
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(handle: isize, x: i32) -> MonitorInfo {
        MonitorInfo {
            handle,
            x,
            y: 0,
            w: 2560,
            h: 1440,
            refresh_hz: 144,
        }
    }

    fn facts() -> Facts {
        Facts {
            setting: true,
            env_ok: true,
            monitors: vec![
                (r"\\.\DISPLAY1".into(), monitor(1, 0)),
                (r"\\.\DISPLAY2".into(), monitor(2, 2560)),
            ],
            fullscreen: vec![r"\\.\DISPLAY2".into()],
        }
    }

    #[test]
    fn nothing_is_asked_by_default() {
        let f = Facts::default();
        assert!(!f.setting, "option B until the app says refraction");
        assert_eq!(
            f.place(Some(r"\\.\DISPLAY1")),
            Place {
                monitor: None,
                fullscreen: false
            }
        );
    }

    #[test]
    fn a_window_gets_the_monitor_and_the_fullscreen_state_of_its_own_device() {
        let f = facts();
        assert_eq!(
            f.place(Some(r"\\.\DISPLAY1")),
            Place {
                monitor: Some(monitor(1, 0)),
                fullscreen: false
            }
        );
        assert_eq!(
            f.place(Some(r"\\.\DISPLAY2")),
            Place {
                monitor: Some(monitor(2, 2560)),
                fullscreen: true
            }
        );
    }

    #[test]
    fn a_window_on_no_known_monitor_has_none_and_so_stays_option_b() {
        let f = facts();
        assert_eq!(f.place(None).monitor, None);
        assert_eq!(f.place(Some(r"\\.\DISPLAY9")).monitor, None);
    }

    #[test]
    fn the_pool_survives_a_fullscreen_change_and_nothing_that_could_end_its_sessions() {
        let f = facts();
        assert!(f.keeps_pool(&f.clone()));
        assert!(
            f.keeps_pool(&Facts {
                fullscreen: vec![],
                ..f.clone()
            }),
            "a fullscreen app pauses a source, it does not end it"
        );
        assert!(
            !f.keeps_pool(&Facts {
                setting: false,
                ..f.clone()
            }),
            "refraction off: no popup will want a session"
        );
        assert!(
            !f.keeps_pool(&Facts {
                env_ok: false,
                ..f.clone()
            }),
            "transparency off, high contrast or energy saver"
        );
        let moved = vec![(r"\\.\DISPLAY1".into(), monitor(1, 0))];
        assert!(
            !f.keeps_pool(&Facts {
                monitors: moved,
                ..f.clone()
            }),
            "a monitor left: a session may be for it"
        );
    }
}
