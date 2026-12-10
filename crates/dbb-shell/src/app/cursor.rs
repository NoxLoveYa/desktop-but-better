//! The dock's cursor follow (real and simulated) and the input windows' mouse messages.

use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer, WM_MOUSEMOVE};

use crate::dock::follow;
use crate::fullscreen::FullscreenState;
use crate::msgs::{self, *};

use super::App;

impl App {
    /// Starts or stops the cursor source and tells the dwell rule where the dock is. Cheap when nothing changed: called
    /// after every reconcile and every fullscreen re-evaluation.
    pub(super) fn update_follow(&mut self) {
        let fullscreen = self.fullscreen.values().any(FullscreenState::hidden);
        let want = follow::wanted(
            &self.settings.dock,
            self.monitors.len(),
            !self.docks.is_empty(),
            fullscreen,
        );
        // Where the dock is, or is heading to while it slides.
        let home = self.docks.first().and_then(|d| {
            let device = self.dock_ui.sliding_to(d).unwrap_or(&d.device);
            self.monitor(device).map(|m| m.handle)
        });
        let wake = self.follow.sync(want, home, msgs::post_cursor);
        self.apply_follow_wake(wake);
        if want {
            // The cursor may already be on another monitor (the setting was just switched on).
            self.on_cursor_check();
        }
    }

    fn apply_follow_wake(&self, wake: dbb_win::cursor_monitor::Wake) {
        use dbb_win::cursor_monitor::Wake;
        match wake {
            Wake::None => {}
            // SAFETY: our own window and timer id; setting the same id again restarts it.
            Wake::Arm(ms) => unsafe {
                SetTimer(Some(self.hwnd), TIMER_FOLLOW, ms, None);
            },
            // SAFETY: as above.
            Wake::Cancel => unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_FOLLOW);
            },
        }
    }

    /// The source's trailing check: where is the cursor now?
    pub(super) fn on_cursor_check(&mut self) {
        if self.follow.is_on() {
            let wake = self.follow.on_cursor(&self.monitors);
            self.apply_follow_wake(wake);
        }
    }

    /// The cursor stayed on another monitor for the dwell, or the timer is asking again.
    pub(super) fn on_follow_timer(&mut self) {
        use dbb_win::cursor_monitor::Due;
        // SAFETY: our own window and timer id.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_FOLLOW) };
        if !self.follow.is_on() {
            return;
        }
        match self.follow.due(&self.monitors) {
            Due::Nothing => {}
            Due::Rearm(ms) => self.apply_follow_wake(dbb_win::cursor_monitor::Wake::Arm(ms)),
            Due::Move(handle) => {
                let target = self.monitors.iter().find(|m| m.handle == handle).cloned();
                if let (Some(dock), Some(to)) = (self.docks.first_mut(), target) {
                    log::info!("dock follows the cursor to {}", to.device);
                    self.dock_ui.move_to(dock, &to);
                    // The slide began (its source pauses now, not a message later) or the dock jumped (animations off:
                    // refraction is made again for its new monitor).
                    self.sync_follow_after_slide();
                    self.apply_z_order();
                }
            }
        }
    }

    /// `--sim-cursor`: the next step of the development script is due; arms the one after it.
    pub(super) fn on_sim_cursor_timer(&mut self) {
        // SAFETY: our own window and timer id.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_SIM_CURSOR) };
        self.follow.script_step();
        self.arm_sim_cursor();
        self.on_cursor_check();
    }

    pub(super) fn arm_sim_cursor(&self) {
        if let Some(ms) = self.follow.script_wait_ms() {
            // SAFETY: our own window and timer id; a one-shot, armed again by its handler.
            unsafe { SetTimer(Some(self.hwnd), TIMER_SIM_CURSOR, ms, None) };
        }
    }

    /// A forwarded mouse message of an input window: the top bars take the ones of their windows. A move arrives
    /// coalesced (`take_move`), every other message carries its own window.
    pub(super) fn on_input(&mut self, wp: usize, lp: isize) {
        let (window, msg) = crate::glass_window::unpack_input(wp);
        let (window, lp) = if msg == WM_MOUSEMOVE {
            match crate::glass_window::take_move() {
                Some(m) => m,
                None => return,
            }
        } else {
            (window, lp)
        };
        // A press on a bar closes a panel that holds no mouse capture (the launcher's), which never heard it. That click
        // must not open the panel again when it lands on Start: told to `open_start` for the length of the click.
        if crate::glass_window::is_press(msg) {
            crate::top_bar::set_press_through(crate::popup::dismiss_unheld());
        }
        self.route_input(window, msg, lp);
        if crate::glass_window::is_release(msg) {
            crate::top_bar::set_press_through(false);
        }
    }

    /// The top bar or the dock whose input window `window` is takes the message.
    fn route_input(&mut self, window: u32, msg: u32, lp: isize) {
        if self
            .top
            .on_mouse(window, msg, lp, &mut self.top_bars, &self.settings)
        {
            return;
        }
        // Not a top bar's window: the dock's.
        self.dock_ui.on_forwarded(&mut self.docks, window, msg, lp);
        // An auto-hiding dock may have started to reveal or hide: its refraction source follows.
        self.sync_follow_after_slide();
    }
}
