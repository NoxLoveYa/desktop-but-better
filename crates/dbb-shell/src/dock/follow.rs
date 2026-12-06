//! The dock follows the cursor to another monitor (docs/shell-design.md 4.3, W13, M1.5).
//!
//! `dock.monitor = "follow"` moves the one dock to the monitor the cursor is on once the cursor stayed there for
//! [`DWELL_MS`] (docs/visual-design.md 6). The pieces:
//!
//! - `dbb_win::cursor_monitor`: the dwell rule (pure, fake-clock tests) and the wake-up source, raw mouse input on a
//!   message-only window: 0 wake-ups while the mouse is still (S1c);
//! - this module: [`Follow`], the state `app.rs` keeps (the rule, the source, the clock, a development script for the
//!   cursor) and when the source should exist ([`wanted`]);
//! - `DockUi::move_to` and `placement`: the slide and the move of the reservation (one `QUERYPOS` + `SETPOS`).
//!
//! `app.rs` owns the two timers (the dwell and the trailing check's posted message) and acts on what [`Follow`] says.

use std::time::Instant;

use dbb_config::{Dock, DockMonitor};
use dbb_win::cursor_monitor::{monitor_at, CursorWake, Due, Dwell, Wake};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
};

use crate::monitors::{self, MonitorDesc, Only};

/// The cursor has to stay on another monitor this long before the dock moves (docs/visual-design.md 6).
pub const DWELL_MS: u32 = 350;
/// After a burst of mouse input the cursor is read this late (the raw input arrives before the position changes).
pub const CHECK_MS: u32 = 40;

/// Whether the dock follows the cursor across monitors, by the settings alone.
pub fn enabled(dock: &Dock) -> bool {
    dock.enabled && dock.monitor == DockMonitor::Follow
}

/// Whether the cursor source should run: `follow`, 2 or more monitors, and no fullscreen app in front (a game would
/// wake it for nothing, and the dock must not move onto it).
pub fn wanted(dock: &Dock, monitors: usize, dock_exists: bool, fullscreen: bool) -> bool {
    enabled(dock) && dock_exists && monitors >= 2 && !fullscreen
}

/// `--sim-cursor`: the monitor the cursor is on at given seconds after the start, instead of the real one
/// (`DISPLAY2@3,DISPLAY1@9`). For the desktop check without moving the mouse.
pub fn parse_script(text: &str) -> Result<Vec<(u32, Only)>, String> {
    let mut steps = Vec::new();
    for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (monitor, at) = part
            .rsplit_once('@')
            .ok_or_else(|| format!("{part:?}: expected <monitor>@<seconds>"))?;
        let at = at
            .trim()
            .parse::<u32>()
            .map_err(|_| format!("{part:?}: {at:?} is not a number of seconds"))?;
        steps.push((at, Only::parse(monitor.trim())));
    }
    if steps.is_empty() {
        return Err("expected <monitor>@<seconds>[,...]".into());
    }
    steps.sort_by_key(|s| s.0);
    Ok(steps)
}

/// A development script of cursor positions: the steps still to come and the monitor the "cursor" is on now.
struct Script {
    next: std::vec::IntoIter<(u32, Only)>,
    upcoming: Option<(u32, Only)>,
    over: Option<Only>,
}

pub struct Follow {
    dwell: Dwell<isize>,
    /// The source should exist (it does, unless it could not be made).
    on: bool,
    source: Option<CursorWake>,
    started: Instant,
    script: Option<Script>,
}

impl Default for Follow {
    fn default() -> Self {
        Self {
            dwell: Dwell::new(DWELL_MS),
            on: false,
            source: None,
            started: Instant::now(),
            script: None,
        }
    }
}

impl Follow {
    /// `script`: the development cursor (`--sim-cursor`); empty for the real one.
    pub fn new(script: Vec<(u32, Only)>) -> Self {
        let mut follow = Self::default();
        if !script.is_empty() {
            let mut next = script.into_iter();
            let upcoming = next.next();
            follow.script = Some(Script {
                next,
                upcoming,
                over: None,
            });
        }
        follow
    }

    /// Milliseconds since the start: the clock of the dwell rule.
    fn now(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    /// Brings the source in line with `want` and tells the rule where the dock is (`home`, a monitor handle). `notify`
    /// runs from the message loop when the cursor may have moved to another monitor (post a message there). The result
    /// says what to do with the dwell timer.
    pub fn sync(&mut self, want: bool, home: Option<isize>, notify: impl Fn() + 'static) -> Wake {
        if !want {
            if self.on {
                log::info!("dock follow: off");
            }
            self.on = false;
            self.source = None;
            return self.dwell.set_home(None);
        }
        if !self.on {
            self.on = true;
            match CursorWake::start(CHECK_MS, notify) {
                Ok(s) => {
                    log::info!("dock follow: on (raw mouse input, dwell {DWELL_MS} ms, check {CHECK_MS} ms)");
                    self.source = Some(s);
                }
                Err(e) => log::warn!("dock follow: no cursor source: {e}"),
            }
        }
        if self.dwell.home() != home {
            self.dwell.set_home(home)
        } else {
            Wake::None
        }
    }

    /// The monitor the cursor is on.
    fn over(&self, monitors: &[MonitorDesc]) -> Option<isize> {
        if let Some(script) = &self.script {
            let only = script.over.as_ref()?;
            return monitors
                .iter()
                .find(|m| !monitors::restrict(vec![(*m).clone()], Some(only)).is_empty())
                .map(|m| m.handle);
        }
        let (x, y) = dbb_win::input::cursor_pos()?;
        monitor_at(
            monitors.iter().map(|m| {
                (
                    m.handle,
                    m.rect.left,
                    m.rect.top,
                    m.rect.right,
                    m.rect.bottom,
                )
            }),
            x,
            y,
        )
    }

    /// A trailing check: the cursor is read and the dwell rule told.
    pub fn on_cursor(&mut self, monitors: &[MonitorDesc]) -> Wake {
        let (now, over) = (self.now(), self.over(monitors));
        self.dwell.on_cursor(now, over)
    }

    /// The dwell timer fired.
    pub fn due(&mut self, monitors: &[MonitorDesc]) -> Due<isize> {
        let (now, over) = (self.now(), self.over(monitors));
        let held = self.script.is_none() && button_down();
        self.dwell.due(now, over, held)
    }

    // --- the development script ------------------------------------------------------------------------------------

    /// Milliseconds until the next step of the script, `None` when it is done (or there is none).
    pub fn script_wait_ms(&self) -> Option<u32> {
        let (at, _) = self.script.as_ref()?.upcoming.as_ref()?;
        Some((u64::from(*at) * 1000).saturating_sub(self.now()).max(1) as u32)
    }

    /// Takes the next step: the "cursor" is on its monitor from now on.
    pub fn script_step(&mut self) {
        if let Some(script) = &mut self.script {
            if let Some((at, only)) = script.upcoming.take() {
                log::info!("sim cursor: {only:?} at {at} s");
                script.over = Some(only);
            }
            script.upcoming = script.next.next();
        }
    }
}

/// A mouse button is down: the user is dragging something, the dock stays where it is.
fn button_down() -> bool {
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|vk| {
        // SAFETY: a plain call with a virtual-key code.
        (unsafe { GetAsyncKeyState(i32::from(vk.0)) } as u16) & 0x8000 != 0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_follow_with_a_dock_two_monitors_and_no_fullscreen_runs_the_source() {
        let follow = Dock {
            monitor: DockMonitor::Follow,
            ..Dock::default()
        };
        assert!(wanted(&follow, 2, true, false));
        assert!(
            !wanted(&follow, 1, true, false),
            "one monitor: nothing to follow"
        );
        assert!(
            !wanted(&follow, 2, true, true),
            "a fullscreen app pauses it"
        );
        assert!(!wanted(&follow, 2, false, false));
        assert!(!wanted(
            &Dock {
                monitor: DockMonitor::Primary,
                ..follow.clone()
            },
            2,
            true,
            false
        ));
        assert!(!wanted(
            &Dock {
                enabled: false,
                ..follow
            },
            2,
            true,
            false
        ));
    }

    #[test]
    fn the_cursor_script_is_monitor_at_seconds_in_time_order() {
        let steps = parse_script("DISPLAY1@9, DISPLAY2@3").unwrap();
        assert_eq!(
            steps,
            [
                (3, Only::Device("DISPLAY2".into())),
                (9, Only::Device("DISPLAY1".into()))
            ]
        );
        assert_eq!(parse_script("secondary@1").unwrap(), [(1, Only::Secondary)]);
        assert!(parse_script("").is_err());
        assert!(parse_script("DISPLAY2").is_err());
        assert!(parse_script("DISPLAY2@x").is_err());
    }

    fn m(device: &str, handle: isize, left: i32, primary: bool) -> MonitorDesc {
        MonitorDesc {
            device: device.into(),
            handle,
            rect: crate::bar::Rect {
                left,
                top: 0,
                right: left + 2560,
                bottom: 1440,
            },
            dpi: 96,
            refresh_hz: 60,
            primary,
        }
    }

    #[test]
    fn a_script_moves_the_cursor_from_monitor_to_monitor_through_the_dwell_rule() {
        let monitors = [
            m("\\\\.\\DISPLAY1", 1, 0, true),
            m("\\\\.\\DISPLAY2", 2, -2560, false),
        ];
        let mut f = Follow::new(parse_script("DISPLAY2@0,DISPLAY1@5").unwrap());
        // The dock is on monitor 1; the script puts the cursor on monitor 2.
        assert_eq!(f.dwell.set_home(Some(1)), Wake::None);
        assert_eq!(
            f.on_cursor(&monitors),
            Wake::None,
            "the script has not started"
        );
        f.script_step();
        assert_eq!(f.on_cursor(&monitors), Wake::Arm(DWELL_MS));
        assert!(
            f.script_wait_ms().is_some_and(|ms| ms > 4000),
            "the next step is 5 s after the start"
        );
        f.script_step();
        assert_eq!(
            f.on_cursor(&monitors),
            Wake::Cancel,
            "back on the dock's monitor before the dwell ended"
        );
        assert_eq!(f.script_wait_ms(), None, "the script is done");
    }
}
