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
//!
//!   A mouse reports 1000 to 8000 times a second, and every report is a `WM_INPUT` for this thread. So the first
//!   `WM_INPUT` of a burst also *unregisters* the device ([`Gate`]): no report reaches the thread until the check
//!   timer fires, which registers it again and then asks for the check.
//!
//!   The registration is **per process** (one target window for the mouse usage, whoever registers last wins, and
//!   a removal removes it for everyone). So there is at most one live [`CursorWake`] per process: `start` fails
//!   while another exists, and no other code of the process may register raw mouse input.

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

/// Whether the raw mouse input is delivered, for [`CursorWake`] (pure; the window procedure does the calls).
///
/// `Listening`: registered, the next `WM_INPUT` starts a burst. `Waiting`: the check timer runs and the device is
/// unregistered; a `WM_INPUT` that was already queued is a straggler and changes nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Gate {
    /// Registered, no check pending.
    #[default]
    Listening,
    /// A check is pending (the timer runs) and the device is unregistered.
    Waiting,
}

impl Gate {
    /// A `WM_INPUT` arrived. `true` for the first of a burst: arm the timer (then [`arm_failed`](Self::arm_failed)
    /// when that fails, else unregister the device).
    pub fn on_input(&mut self) -> bool {
        let first = *self == Gate::Listening;
        *self = Gate::Waiting;
        first
    }

    /// The timer could not be armed: stay registered and listen again.
    pub fn arm_failed(&mut self) {
        *self = Gate::Listening;
    }

    /// The check timer fired. `true` when a check was pending: register the device again, then ask for the check.
    pub fn on_timer(&mut self) -> bool {
        let pending = *self == Gate::Waiting;
        *self = Gate::Listening;
        pending
    }

    /// Registering the device again failed: the timer is armed again to try once more.
    pub fn register_failed(&mut self) {
        *self = Gate::Waiting;
    }
}

// --- the wake-up source ----------------------------------------------------------------------------------------------

/// One-shot timer id of the trailing check, on the source's own window.
const CHECK_TIMER: usize = 1;

/// How many `WM_INPUT` messages the source has received (for the shell's `DBB_TRACE` wake-up counts).
pub static WM_INPUT_COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A [`CursorWake`] is alive: the raw-input registration is process-wide, so there is only one.
static LIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The claim on [`LIVE`], released when dropped (also when `start` fails half way).
struct Claim;

impl Claim {
    fn take() -> Option<Self> {
        LIVE.compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        )
        .is_ok()
        .then_some(Claim)
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        LIVE.store(false, std::sync::atomic::Ordering::Release);
    }
}

struct Inner {
    gate: Cell<Gate>,
    delay_ms: u32,
    notify: Box<dyn Fn()>,
}

/// Raw mouse input on a message-only window of the thread that made it. Dropping it unregisters the device and
/// destroys the window. The window procedure runs on that thread, inside its message loop.
pub struct CursorWake {
    hwnd: HWND,
    inner: *mut Inner,
    /// Dropped after `Drop::drop` has unregistered the device.
    _claim: Claim,
}

unsafe extern "system" fn wake_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: the pointer is the `Box<Inner>` leaked by `CursorWake::start`, set after creation and cleared before it is
    // freed; messages of this window only run on the thread that owns both.
    let inner = unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Inner).as_ref() };
    if let Some(inner) = inner {
        match msg {
            WM_INPUT => {
                WM_INPUT_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let mut gate = inner.gate.get();
                if gate.on_input() {
                    // SAFETY: our own window and timer id; a failure only means no check this time.
                    if unsafe { SetTimer(Some(hwnd), CHECK_TIMER, inner.delay_ms, None) } == 0 {
                        gate.arm_failed();
                    } else {
                        // No more reports until the check: a failure leaves them coming, and the gate ignores them.
                        let _ = register(HWND::default(), RIDEV_REMOVE);
                    }
                    inner.gate.set(gate);
                }
                // `WM_INPUT` needs `DefWindowProc` for the system's cleanup of the input data.
            }
            WM_TIMER if wp.0 == CHECK_TIMER => {
                // SAFETY: as above.
                let _ = unsafe { KillTimer(Some(hwnd), CHECK_TIMER) };
                let mut gate = inner.gate.get();
                if gate.on_timer() {
                    // Registered again before the check, so motion after the cursor was read is not lost.
                    if register(hwnd, RIDEV_INPUTSINK).is_err() {
                        gate.register_failed();
                        // SAFETY: as above. If this fails too the source stays deaf; nothing more can be done here.
                        let _ = unsafe { SetTimer(Some(hwnd), CHECK_TIMER, inner.delay_ms, None) };
                    }
                    inner.gate.set(gate);
                    (inner.notify)();
                }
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

/// Registers (or, with `RIDEV_REMOVE`, removes) the raw mouse input of this process for window `hwnd`.
fn register(hwnd: HWND, flags: RAWINPUTDEVICE_FLAGS) -> windows::core::Result<()> {
    // SAFETY: a live one-element array with its size; the window is ours (null for a removal).
    unsafe { RegisterRawInputDevices(&[device(hwnd, flags)], size_of::<RAWINPUTDEVICE>() as u32) }
}

impl CursorWake {
    /// Registers for raw mouse input (also while another window is in front). `notify` runs on this thread, from its
    /// message loop, `delay_ms` after the first `WM_INPUT` of a burst and then again after the next one; it should
    /// only post a message (see the app's rules) and read the cursor there.
    ///
    /// Only one source can be alive in a process (the registration is process-wide): this fails while another
    /// exists.
    pub fn start(delay_ms: u32, notify: impl Fn() + 'static) -> Result<Self, String> {
        let claim = Claim::take()
            .ok_or("another cursor wake-up source is alive (raw input is per process)")?;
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
            gate: Cell::new(Gate::default()),
            delay_ms,
            notify: Box::new(notify),
        }));
        // SAFETY: our window; the pointer stays valid until `drop` clears it.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, inner as isize) };
        let this = Self {
            hwnd,
            inner,
            _claim: claim,
        };
        register(hwnd, RIDEV_INPUTSINK).map_err(|e| format!("RegisterRawInputDevices: {e}"))?;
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
mod tests;
