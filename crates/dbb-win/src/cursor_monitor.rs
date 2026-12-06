//! Which monitor the cursor is on, without polling (docs/shell-design.md 4.3, spike S1c).
//!
//! Two parts:
//!
//! * [`Dwell`] (pure): the rule "the cursor has to stay on another monitor for `dwell_ms` before it counts". It
//!   knows no clock of its own: every call passes the time in milliseconds, so tests drive it with a fake one. The
//!   caller owns one one-shot timer and arms or cancels it as [`Wake`] says.
//! * [`CursorWake`] (OS): the wake-up source. Raw mouse input (`RIDEV_INPUTSINK`) on a message-only window of the
//!   calling thread. It is idle-free (0 wake-ups while the mouse is still; the WinEvent `OBJID_CURSOR` hook wakes
//!   100 to 400 times a second from other windows' location changes, S1c) but reports device motion one event
//!   before the cursor position updates and never sees `SetCursorPos`. Hence the trailing check: on a `WM_INPUT`,
//!   when no check is armed, a one-shot timer of `delay_ms` is armed; when it fires the owner reads the cursor
//!   position and feeds [`Dwell`]. A moving mouse costs at most `1000 / delay_ms` checks a second, a still one none.
//!   The dwell timer's own firing re-reads the cursor, so a jump by `SetCursorPos` is still caught there.

use std::cell::Cell;

use windows::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::{
                RegisterRawInputDevices, RAWINPUTDEVICE, RAWINPUTDEVICE_FLAGS, RIDEV_INPUTSINK,
                RIDEV_REMOVE,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, KillTimer,
                RegisterClassExW, SetTimer, SetWindowLongPtrW, GWLP_USERDATA, HWND_MESSAGE,
                WINDOW_EX_STYLE, WM_INPUT, WM_TIMER, WNDCLASSEXW, WS_POPUP,
            },
        },
    },
};

/// What the owner does with its dwell timer after a call of [`Dwell`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
    /// Leave the timer as it is.
    None,
    /// Arm the one-shot timer for this many milliseconds (replacing a running one).
    Arm(u32),
    /// Kill the timer: the cursor went back before the dwell ended.
    Cancel,
}

/// What the owner does when the dwell timer fired ([`Dwell::due`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Due<M> {
    /// Nothing to do (the cursor left; the timer is not needed).
    Nothing,
    /// The cursor stayed: move to this monitor. `home` is already this monitor.
    Move(M),
    /// Not yet (the timer fired early, or a hold applies): arm the timer again for this many milliseconds.
    Rearm(u32),
}

/// How long to wait before looking again while a hold applies (a mouse button is down).
pub const HOLD_RECHECK_MS: u32 = 100;

/// The dwell rule for one watched thing (a dock) that sits on monitor `home`. `M` identifies a monitor.
#[derive(Clone, Debug)]
pub struct Dwell<M> {
    dwell_ms: u32,
    home: Option<M>,
    /// The other monitor the cursor is on and since when (ms of the caller's clock).
    pending: Option<(M, u64)>,
}

impl<M: Copy + PartialEq> Dwell<M> {
    pub fn new(dwell_ms: u32) -> Self {
        Self {
            dwell_ms,
            home: None,
            pending: None,
        }
    }

    /// The monitor the watched thing is on now; ends any dwell in progress. Returns [`Wake::Cancel`] when a timer may
    /// be running.
    pub fn set_home(&mut self, home: Option<M>) -> Wake {
        self.home = home;
        self.reset()
    }

    pub fn home(&self) -> Option<M> {
        self.home
    }

    /// Forgets a dwell in progress.
    pub fn reset(&mut self) -> Wake {
        if self.pending.take().is_some() {
            Wake::Cancel
        } else {
            Wake::None
        }
    }

    /// A dwell is in progress (the timer should be running).
    pub fn pending(&self) -> Option<M> {
        self.pending.map(|p| p.0)
    }

    /// The cursor is on `over` (`None`: on no monitor) at `now`. A new other monitor starts the dwell; the home
    /// monitor ends it; the same other monitor changes nothing, so a moving cursor does not restart the timer.
    pub fn on_cursor(&mut self, now: u64, over: Option<M>) -> Wake {
        let other = over.filter(|m| Some(*m) != self.home);
        match (other, self.pending) {
            (None, None) => Wake::None,
            (None, Some(_)) => self.reset(),
            (Some(m), Some((p, _))) if m == p => Wake::None,
            (Some(m), _) => {
                self.pending = Some((m, now));
                Wake::Arm(self.dwell_ms)
            }
        }
    }

    /// The timer fired at `now` and the cursor is on `over`. `held`: something forbids a move now (a mouse button is
    /// down: the user is dragging a window or an icon); the check repeats until it ends.
    pub fn due(&mut self, now: u64, over: Option<M>, held: bool) -> Due<M> {
        let Some((m, since)) = self.pending else {
            return Due::Nothing;
        };
        if over != Some(m) {
            // Left the monitor (or went to a third one) while the timer ran.
            return match self.on_cursor(now, over) {
                Wake::Arm(ms) => Due::Rearm(ms),
                _ => {
                    self.pending = None;
                    Due::Nothing
                }
            };
        }
        let waited = now.saturating_sub(since);
        if waited < u64::from(self.dwell_ms) {
            return Due::Rearm((u64::from(self.dwell_ms) - waited) as u32);
        }
        if held {
            return Due::Rearm(HOLD_RECHECK_MS);
        }
        self.pending = None;
        self.home = Some(m);
        Due::Move(m)
    }
}

/// The monitor of `rects` (`(id, left, top, right, bottom)`) that holds the point, or `None` when it is on none.
pub fn monitor_at<M>(
    rects: impl IntoIterator<Item = (M, i32, i32, i32, i32)>,
    x: i32,
    y: i32,
) -> Option<M> {
    rects
        .into_iter()
        .find(|r| x >= r.1 && x < r.3 && y >= r.2 && y < r.4)
        .map(|r| r.0)
}

// --- the wake-up source ----------------------------------------------------------------------------------------------

/// One-shot timer id of the trailing check, on the source's own window.
const CHECK_TIMER: usize = 1;

/// How many `WM_INPUT` messages the source has received (for the shell's `DBB_TRACE` wake-up counts).
pub static WM_INPUT_COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

struct Inner {
    armed: Cell<bool>,
    delay_ms: u32,
    notify: Box<dyn Fn()>,
}

/// Raw mouse input on a message-only window of the thread that made it. Dropping it unregisters the device and
/// destroys the window. The window procedure runs on that thread, inside its message loop.
pub struct CursorWake {
    hwnd: HWND,
    inner: *mut Inner,
}

unsafe extern "system" fn wake_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: the pointer is the `Box<Inner>` leaked by `CursorWake::start`, set after creation and cleared before it is
    // freed; messages of this window only run on the thread that owns both.
    let inner = unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Inner).as_ref() };
    if let Some(inner) = inner {
        match msg {
            WM_INPUT => {
                WM_INPUT_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if !inner.armed.replace(true) {
                    // SAFETY: our own window and timer id; a failure only means no check this time.
                    if unsafe { SetTimer(Some(hwnd), CHECK_TIMER, inner.delay_ms, None) } == 0 {
                        inner.armed.set(false);
                    }
                }
                // `WM_INPUT` needs `DefWindowProc` for the system's cleanup of the input data.
            }
            WM_TIMER if wp.0 == CHECK_TIMER => {
                // SAFETY: as above.
                let _ = unsafe { KillTimer(Some(hwnd), CHECK_TIMER) };
                inner.armed.set(false);
                (inner.notify)();
                return LRESULT(0);
            }
            _ => {}
        }
    }
    // SAFETY: forwarding the message this procedure was called with.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn device(hwnd: HWND, flags: RAWINPUTDEVICE_FLAGS) -> RAWINPUTDEVICE {
    // Generic desktop, mouse.
    RAWINPUTDEVICE {
        usUsagePage: 1,
        usUsage: 2,
        dwFlags: flags,
        hwndTarget: hwnd,
    }
}

impl CursorWake {
    /// Registers for raw mouse input (also while another window is in front). `notify` runs on this thread, from its
    /// message loop, `delay_ms` after the first `WM_INPUT` of a burst and then again after the next one; it should
    /// only post a message (see the app's rules) and read the cursor there.
    pub fn start(delay_ms: u32, notify: impl Fn() + 'static) -> Result<Self, String> {
        // SAFETY: plain calls with literals; the procedure is `extern "system"` and never unwinds.
        let hwnd = unsafe {
            let instance = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e}"))?;
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wake_proc),
                hInstance: instance.into(),
                lpszClassName: w!("DesktopButBetter.CursorWake"),
                ..Default::default()
            };
            // Registering twice fails with "class exists": harmless, the window below then still works.
            RegisterClassExW(&class);
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class.lpszClassName,
                w!("cursor wake"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance.into()),
                None,
            )
            .map_err(|e| format!("CreateWindowExW(cursor wake): {e}"))?
        };
        let inner = Box::into_raw(Box::new(Inner {
            armed: Cell::new(false),
            delay_ms,
            notify: Box::new(notify),
        }));
        // SAFETY: our window; the pointer stays valid until `drop` clears it.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, inner as isize) };
        let this = Self { hwnd, inner };
        // SAFETY: a live one-element array with its size; the window is ours.
        unsafe {
            RegisterRawInputDevices(
                &[device(hwnd, RIDEV_INPUTSINK)],
                size_of::<RAWINPUTDEVICE>() as u32,
            )
        }
        .map_err(|e| format!("RegisterRawInputDevices: {e}"))?;
        Ok(this)
    }
}

impl Drop for CursorWake {
    fn drop(&mut self) {
        // SAFETY: our window and the pointer made in `start`, freed once after the window cannot call the procedure
        // again. `RIDEV_REMOVE` takes a null target.
        unsafe {
            let _ = RegisterRawInputDevices(
                &[device(HWND::default(), RIDEV_REMOVE)],
                size_of::<RAWINPUTDEVICE>() as u32,
            );
            let _ = KillTimer(Some(self.hwnd), CHECK_TIMER);
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
            drop(Box::from_raw(self.inner));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DWELL: u32 = 350;

    fn d() -> Dwell<u8> {
        let mut d = Dwell::new(DWELL);
        d.set_home(Some(1));
        d
    }

    #[test]
    fn the_home_monitor_starts_nothing() {
        let mut d = d();
        assert_eq!(d.on_cursor(0, Some(1)), Wake::None);
        assert_eq!(d.on_cursor(10, None), Wake::None);
        assert_eq!(d.pending(), None);
    }

    #[test]
    fn another_monitor_arms_the_dwell_once() {
        let mut d = d();
        assert_eq!(d.on_cursor(0, Some(2)), Wake::Arm(DWELL));
        // The cursor keeps moving on monitor 2: the timer is left alone.
        assert_eq!(d.on_cursor(40, Some(2)), Wake::None);
        assert_eq!(d.on_cursor(80, Some(2)), Wake::None);
        assert_eq!(d.pending(), Some(2));
    }

    #[test]
    fn staying_for_the_dwell_moves_home_to_the_new_monitor() {
        let mut d = d();
        d.on_cursor(100, Some(2));
        assert_eq!(d.due(450, Some(2), false), Due::Move(2));
        assert_eq!(d.home(), Some(2));
        assert_eq!(d.pending(), None);
        // The cursor is home now: nothing more to do, and going back starts a new dwell.
        assert_eq!(d.on_cursor(460, Some(2)), Wake::None);
        assert_eq!(d.on_cursor(470, Some(1)), Wake::Arm(DWELL));
    }

    #[test]
    fn a_quick_pass_through_never_moves() {
        let mut d = d();
        assert_eq!(d.on_cursor(0, Some(2)), Wake::Arm(DWELL));
        assert_eq!(d.on_cursor(200, Some(1)), Wake::Cancel);
        assert_eq!(d.pending(), None);
        // A timer that fires anyway (already queued) finds nothing.
        assert_eq!(d.due(350, Some(1), false), Due::Nothing);
        assert_eq!(d.home(), Some(1));
    }

    #[test]
    fn going_on_to_a_third_monitor_restarts_the_dwell() {
        let mut d = d();
        d.on_cursor(0, Some(2));
        assert_eq!(d.on_cursor(300, Some(3)), Wake::Arm(DWELL));
        // The old deadline (350) is too early for the new dwell (since 300).
        assert_eq!(d.due(350, Some(3), false), Due::Rearm(300));
        assert_eq!(d.due(650, Some(3), false), Due::Move(3));
    }

    #[test]
    fn a_timer_that_finds_the_cursor_elsewhere_follows_it() {
        let mut d = d();
        d.on_cursor(0, Some(2));
        // The cursor jumped (`SetCursorPos`: no raw input) to monitor 3 and the timer fires: dwell restarts there.
        assert_eq!(d.due(350, Some(3), false), Due::Rearm(DWELL));
        assert_eq!(d.pending(), Some(3));
        // ...or back home: nothing.
        assert_eq!(d.due(700, Some(1), false), Due::Nothing);
        assert_eq!(d.pending(), None);
    }

    #[test]
    fn an_early_timer_waits_for_the_rest() {
        let mut d = d();
        d.on_cursor(0, Some(2));
        assert_eq!(d.due(340, Some(2), false), Due::Rearm(10));
        assert_eq!(d.due(350, Some(2), false), Due::Move(2));
    }

    #[test]
    fn a_held_mouse_button_postpones_the_move_until_it_ends() {
        let mut d = d();
        d.on_cursor(0, Some(2));
        assert_eq!(d.due(350, Some(2), true), Due::Rearm(HOLD_RECHECK_MS));
        assert_eq!(d.due(450, Some(2), true), Due::Rearm(HOLD_RECHECK_MS));
        assert_eq!(d.due(550, Some(2), false), Due::Move(2));
    }

    #[test]
    fn a_new_home_ends_the_dwell() {
        let mut d = d();
        d.on_cursor(0, Some(2));
        assert_eq!(d.set_home(Some(2)), Wake::Cancel);
        assert_eq!(
            d.on_cursor(10, Some(2)),
            Wake::None,
            "the cursor is on the home monitor now"
        );
        assert_eq!(d.set_home(Some(2)), Wake::None, "nothing to cancel");
    }

    #[test]
    fn the_cursor_off_every_monitor_cancels() {
        let mut d = d();
        d.on_cursor(0, Some(2));
        assert_eq!(d.on_cursor(100, None), Wake::Cancel);
    }

    #[test]
    fn a_point_belongs_to_the_monitor_that_holds_it() {
        let rects = [(1u8, 0, 0, 2560, 1440), (2, -2560, 0, 0, 1440)];
        assert_eq!(monitor_at(rects, 10, 10), Some(1));
        assert_eq!(monitor_at(rects, -1, 700), Some(2));
        assert_eq!(
            monitor_at(rects, 0, 700),
            Some(1),
            "the right and bottom edges belong to the next one"
        );
        assert_eq!(monitor_at(rects, 100, 1440), None);
        assert_eq!(monitor_at(rects, -3000, 0), None);
    }
}
