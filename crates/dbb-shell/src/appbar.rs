//! App-bar reservation (docs/shell-design.md 4.2, with the S1b findings of `spikes/appbar-probe/README.md`).
//!
//! Pure part: [`cut`] (the strip from explorer's `ABM_QUERYPOS` answer) and [`needs_setpos`]. OS part: [`AppBar`], one
//! registered bar window.
//!
//! Rules from S1b that this module keeps:
//! - A bar registers once (`ABM_NEW`) and then only moves with `ABM_QUERYPOS` + `ABM_SETPOS` (the dock's move to
//!   another monitor is that, 3 times faster than remove + add). No `ABM_REMOVE` before the window dies.
//! - `ABM_SETPOS` is sent only when the cut `QUERYPOS` answer differs from what was committed, so the
//!   notification burst after our own `SETPOS` does not start a loop.
//! - After a `TaskbarCreated` that is an explorer restart explorer has forgotten every bar: [`AppBar::forget`] then place
//!   again (`ABM_NEW` first; `SETPOS` alone reserves nothing). Another sender of the message (a rebroadcast, a DPI change)
//!   leaves the registrations alone: [`AppBar::taskbar_created`] keeps them when explorer's window and process are the
//!   ones the bar registered with, and only the committed strip is dropped so `SETPOS` is sent again.
//! - Never `ABM_SETAUTOHIDEBAREX` here (S1b hazard).
//! - All calls are synchronous calls into explorer: skipped while its `Shell_TrayWnd` is hung.
//! - While the tray host runs in this process, the calls do not go through `SHAppBarMessage` ([`call`]): it looks the taskbar
//!   up with `FindWindow`, which returns the host's window, and `QUERYPOS`/`SETPOS` hand the data over in shared memory made
//!   for *that* window's process. Explorer cannot open that memory (for a call from this very process it is not even a
//!   handle), answers TRUE and does nothing: no strip is reserved. The call is made to explorer's own window instead.

use std::mem::size_of;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use dbb_taskbar::os::windows::appbar_wire::{
    has_shared_data, send, wire_message, SEND_TIMEOUT_MS, WIRE_ABD_SIZE,
};
use windows::Win32::{
    Foundation::{HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::{GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONULL},
    UI::{
        Shell::{
            SHAllocShared, SHAppBarMessage, SHFreeShared, SHLockShared, SHUnlockShared, ABE_BOTTOM,
            ABE_TOP, ABM_ACTIVATE, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS,
            ABM_WINDOWPOSCHANGED, APPBARDATA,
        },
        WindowsAndMessaging::{IsHungAppWindow, SendMessageCallbackW, SetTimer, WM_NULL},
    },
};

use crate::bar::{Edge, Rect};
use crate::msgs::WM_APP_ABN;

/// `ABN_POSCHANGED`: the work area or another bar changed; lay out again.
pub const ABN_POSCHANGED: u32 = 1;
/// `ABN_FULLSCREENAPP`: `lParam` 1 = a fullscreen app opened on the bar's monitor, 0 = it closed.
pub const ABN_FULLSCREENAPP: u32 = 2;

/// The strip a bar of `thickness` takes from the rectangle explorer's `ABM_QUERYPOS` answered with: the top bar keeps
/// the top of it, the dock the bottom. The thickness is clamped to the answer.
pub fn cut(edge: Edge, queried: Rect, thickness: i32) -> Rect {
    let t = thickness.clamp(0, queried.height().max(0));
    match edge {
        Edge::Top => Rect {
            bottom: queried.top + t,
            ..queried
        },
        Edge::Bottom => Rect {
            top: queried.bottom - t,
            ..queried
        },
    }
}

/// Whether `ABM_SETPOS` has to be sent: nothing committed yet, or the strip changed.
pub fn needs_setpos(committed: Option<Rect>, strip: Rect) -> bool {
    committed != Some(strip)
}

/// What counts as committed after `ABM_SETPOS` for `strip` answered `answer`. Explorer always answers TRUE; 0 means the call
/// never reached it (our own tray host's forward timed out, explorer hung): nothing was reserved, so the strip is not
/// remembered as committed and the next layout sends `SETPOS` again.
pub fn committed_after(before: Option<Rect>, strip: Rect, answer: usize) -> Option<Rect> {
    if answer != 0 {
        Some(strip)
    } else {
        before
    }
}

/// Explorer's primary taskbar window and process: what an app bar registered with. A new window or a new process means
/// explorer restarted and forgot the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExplorerId {
    pub hwnd: isize,
    pub pid: u32,
}

/// Explorer's identity now; `None` while it has no taskbar window.
pub fn explorer_id() -> Option<ExplorerId> {
    crate::tray::host::find_explorer_tray(0).map(|(hwnd, pid)| ExplorerId { hwnd, pid })
}

/// What a bar does on `TaskbarCreated`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnTaskbarCreated {
    /// Same explorer window and process as at `ABM_NEW`: not a restart. The registration stands; `SETPOS` goes out again.
    KeepRegistration,
    /// Explorer is new (or unknown): it forgot the bar, register again.
    Forget,
}

/// The decision of [`AppBar::taskbar_created`]: the registration is kept only when the bar is registered, remembers the
/// explorer it registered with, and that explorer (window and pid) is still the one there.
pub fn on_taskbar_created(
    registered: bool,
    registered_with: Option<ExplorerId>,
    now: Option<ExplorerId>,
) -> OnTaskbarCreated {
    match (registered, registered_with, now) {
        (true, Some(with), Some(now)) if with == now => OnTaskbarCreated::KeepRegistration,
        _ => OnTaskbarCreated::Forget,
    }
}

/// What to do with an `ABM_NEW` answer (`0` is a refusal, but also a timeout or a missing explorer: never "registered").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewStep {
    Registered,
    /// Explorer still holds a registration of this window (it answers FALSE to a second `ABM_NEW`): `ABM_REMOVE`, then
    /// `ABM_NEW` once more.
    RemoveAndRetry,
    Refused,
}

/// `answer` of `ABM_NEW`, how long it took, whether explorer's window exists. A call that used up the timeout did not reach
/// explorer's handler: a second round of two more calls would only hold the UI longer.
pub fn after_new(answer: usize, elapsed_ms: u128, explorer_present: bool) -> NewStep {
    if answer != 0 {
        NewStep::Registered
    } else if explorer_present && elapsed_ms < u128::from(CALL_TIMEOUT_MS) {
        NewStep::RemoveAndRetry
    } else {
        NewStep::Refused
    }
}

/// The result of an `ABM_NEW` that answered 0 (`elapsed_ms` of that call): a call that used up the timeout while explorer is
/// there did not reach its handler (hung or slow), which is no refusal: [`Placed::Retry`] puts the bar on the stall and the
/// relayout ladder. A fast FALSE is a refusal: [`Placed::NotRegistered`].
pub fn new_failure(elapsed_ms: u128, explorer_present: bool) -> Placed {
    if explorer_present && elapsed_ms >= u128::from(CALL_TIMEOUT_MS) {
        Placed::Retry
    } else {
        Placed::NotRegistered
    }
}

/// The rectangle `ABM_QUERYPOS` proposed, or `None` when the call did not get through (answer 0, or the answer could not be
/// read back): the strip would be cut from the unchanged monitor rectangle, and a `SETPOS` of it is wrong.
pub fn queried(answer: usize, rc: RECT) -> Option<Rect> {
    (answer != 0).then_some(Rect {
        left: rc.left,
        top: rc.top,
        right: rc.right,
        bottom: rc.bottom,
    })
}

/// Whether the monitor's work area `work` was cut by `strip` of a bar on `edge`.
pub fn strip_reserved(edge: Edge, strip: Rect, work: Rect) -> bool {
    match edge {
        Edge::Top => work.top >= strip.bottom,
        Edge::Bottom => work.bottom <= strip.top,
    }
}

/// How long a call waits for explorer (`SHAppBarMessage` waits without limit; `IsHungAppWindow` is checked before): the
/// one budget the tray host and the guard use too.
const CALL_TIMEOUT_MS: u32 = SEND_TIMEOUT_MS;

/// Calls that timed out while explorer might still hold their shared block (left alone on purpose).
static LEAKED_BLOCKS: AtomicU32 = AtomicU32::new(0);

/// The answer `ABM_QUERYPOS`/`SETPOS` wrote back into the first 40 bytes of the shared block, or `None` when the block could
/// not be locked (`words` null).
fn rc_from_words(words: Option<&[u32]>) -> Option<RECT> {
    let w = words?;
    Some(RECT {
        left: w[4] as i32,
        top: w[5] as i32,
        right: w[6] as i32,
        bottom: w[7] as i32,
    })
}

/// `SHAppBarMessage`, or, while the tray host runs in this process, the same message sent to explorer's own window (see the
/// module docs). `0` when explorer has no window, did not answer, or (messages with shared data) the answer could not be
/// read back.
pub fn call(message: u32, d: &mut APPBARDATA) -> usize {
    if !crate::tray::direct_app_bars() {
        // SAFETY: `d` is a live local with `cbSize` and `hWnd` set, as the callers make it.
        return unsafe { SHAppBarMessage(message, d) };
    }
    let Some((explorer, pid)) = crate::tray::host::find_explorer_tray(0) else {
        return 0;
    };
    let mut shared = HANDLE::default();
    if has_shared_data(message) {
        // A block made for our own process is not a handle in explorer's: `find_explorer_tray(0)` must not return our window.
        // SAFETY: no arguments.
        debug_assert!(pid != unsafe { windows::Win32::System::Threading::GetCurrentProcessId() });
        let abd = wire_message(message, d, 0, 0);
        // SAFETY: the first 40 bytes of `abd` are the data to copy; the block is made for explorer's process.
        shared = unsafe { SHAllocShared(Some(abd.as_ptr().cast()), WIRE_ABD_SIZE as u32, pid) };
        if shared.is_invalid() {
            return 0;
        }
    }
    let msg = wire_message(message, d, shared.0 as usize as u64, pid);
    let Some(result) = send(explorer, d.hWnd.0 as usize, &msg, CALL_TIMEOUT_MS) else {
        if !shared.is_invalid() {
            // Explorer may still use the block: it is left alone (a leaked page in explorer beats a write into freed memory).
            let n = LEAKED_BLOCKS.fetch_add(1, Ordering::Relaxed) + 1;
            log::debug!("app bar call {message} timed out: its shared block is left to explorer ({n} so far)");
        }
        return 0;
    };
    if shared.is_invalid() {
        return result;
    }
    // SAFETY: the block is the one made above; explorer has finished with it (the call returned).
    let rc = unsafe {
        let p = SHLockShared(shared, pid);
        let rc = if p.is_null() {
            rc_from_words(None)
        } else {
            let rc = rc_from_words(Some(std::slice::from_raw_parts(
                p as *const u32,
                WIRE_ABD_SIZE / 4,
            )));
            let _ = SHUnlockShared(p);
            rc
        };
        let _ = SHFreeShared(shared, pid);
        rc
    };
    match rc {
        Some(rc) => {
            d.rc = rc;
            result
        }
        None => {
            log::warn!("app bar call {message}: the shared answer could not be read back");
            0
        }
    }
}

/// Result of [`AppBar::place`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placed {
    /// The reserved strip, and whether `SETPOS` was delivered for it (false: it was already committed, or explorer did not
    /// get the call and the next layout sends it again).
    Strip { rect: Rect, committed_now: bool },
    /// Explorer's tray window is hung; nothing was called. Try again on the next `ABN_POSCHANGED` or
    /// `TaskbarCreated`.
    ExplorerHung,
    /// `ABM_QUERYPOS` got no answer (timeout, or the answer could not be read back): nothing was committed. Try again soon.
    Retry,
    /// Explorer refused `ABM_NEW`.
    NotRegistered,
    /// Explorer has no taskbar window (it is down or restarting); nothing was called. No retry: `TaskbarCreated` lays the bars
    /// out again.
    NoExplorer,
}

impl Placed {
    /// The caller lays the bars out again after a short wait (`App::finish_layout`).
    pub fn wants_retry(&self) -> bool {
        matches!(self, Placed::ExplorerHung | Placed::Retry)
    }
}

/// What [`AppBar::place`] answers before any call: explorer has no taskbar window (`TaskbarCreated` will come), or its
/// window is hung. `None`: go on.
pub fn gate(explorer_present: bool, hung: bool) -> Option<Placed> {
    if !explorer_present {
        Some(Placed::NoExplorer)
    } else if hung {
        Some(Placed::ExplorerHung)
    } else {
        None
    }
}

/// The waits between the retries of a layout that explorer did not answer, in ms.
const RELAYOUT_STEPS_MS: [u32; 6] = [1000, 2000, 4000, 8000, 16_000, 30_000];

/// What `App::finish_layout` does after a layout that explorer did not answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayoutStep {
    /// Lay out again after this many ms.
    Retry(u32),
    /// The ladder is used up: send [`probe_explorer`] to this window of explorer's, once.
    Probe { explorer: isize, generation: u64 },
    /// Nothing more to do now: a probe is out, or explorer has no taskbar window (`TaskbarCreated` comes).
    Wait,
}

/// The retry ladder of `App::finish_layout`: 1, 2, 4, 8, 16, 30 s, then one probe: a message sent to explorer's tray window
/// whose callback ([`probe_explorer`]) runs when explorer handles it, that is, when it answers again. Only one probe is out
/// at a time. The probe's answer ([`RelayoutBackoff::answered`]) starts the ladder over and asks for a layout. A layout that
/// went through resets the ladder ([`RelayoutBackoff::reset`]); `TaskbarCreated` also forgets the probe
/// ([`RelayoutBackoff::restart`]): its window may be gone with the old explorer, and its callback may never run.
#[derive(Debug, Default)]
pub struct RelayoutBackoff {
    used: usize,
    /// A probe is out and has not been answered.
    probing: bool,
    /// A probe was sent since the last `restart` or successful layout: explorer answered the probe but the app bar calls
    /// kept failing, so no second round (the ladder and probe would loop forever). Only an event ends the wait.
    probed: bool,
    /// Changes with every `restart`: an answer of an older probe is ignored.
    generation: u64,
}

impl RelayoutBackoff {
    /// The next step. `explorer`: explorer's tray window, asked only once the ladder is used up.
    pub fn next_step(&mut self, explorer: impl FnOnce() -> Option<isize>) -> RelayoutStep {
        if let Some(ms) = RELAYOUT_STEPS_MS.get(self.used).copied() {
            self.used += 1;
            return RelayoutStep::Retry(ms);
        }
        if self.probing || self.probed {
            return RelayoutStep::Wait;
        }
        match explorer() {
            Some(explorer) => {
                self.probing = true;
                self.probed = true;
                RelayoutStep::Probe {
                    explorer,
                    generation: self.generation,
                }
            }
            None => RelayoutStep::Wait,
        }
    }

    /// The probe could not be sent: no callback will come.
    pub fn probe_failed(&mut self) {
        self.probing = false;
        self.probed = false;
    }

    /// The probe of `generation` was answered (explorer handled the message). `true` when it is the one that is out: the
    /// ladder starts over and the caller lays out again.
    pub fn answered(&mut self, generation: u64) -> bool {
        if !self.probing || generation != self.generation {
            return false;
        }
        self.probing = false;
        self.used = 0;
        true
    }

    /// A layout went through: the ladder and the probe round start over, and a probe still out is forgotten (its
    /// generation is retired, so a late answer cannot count for the next probe).
    pub fn reset(&mut self) {
        if self.probing {
            self.generation = self.generation.wrapping_add(1);
        }
        self.used = 0;
        self.probing = false;
        self.probed = false;
    }

    /// A new explorer (`TaskbarCreated`): the ladder starts over and the probe of the old one is forgotten.
    pub fn restart(&mut self) {
        self.used = 0;
        self.probing = false;
        self.probed = false;
        self.generation = self.generation.wrapping_add(1);
    }
}

/// Sends `WM_NULL` to `explorer`'s tray window, asynchronously: the call returns at once, and `generation` comes back as
/// [`crate::msgs::post_explorer_answered`] when explorer handles the message (the callback runs on this thread, from the
/// message loop's own calls; it only posts). `false` when the send failed.
pub fn probe_explorer(explorer: isize, generation: u64) -> bool {
    // SAFETY: a plain call on a window handle; `probe_answered` is an `extern "system"` function that never unwinds.
    unsafe {
        SendMessageCallbackW(
            HWND(explorer as *mut _),
            WM_NULL,
            WPARAM(0),
            LPARAM(0),
            Some(probe_answered),
            generation as usize,
        )
    }
    .is_ok()
}

unsafe extern "system" fn probe_answered(
    _hwnd: HWND,
    _msg: u32,
    generation: usize,
    _result: LRESULT,
) {
    crate::msgs::post_explorer_answered(generation as u64);
}

/// One layout pass over the bars: after a bar that explorer did not answer, the others skip their explorer calls.
#[derive(Debug, Default)]
pub struct Stall(bool);

impl Stall {
    pub fn new(stalled: bool) -> Self {
        Self(stalled)
    }

    /// Runs `layout` (it returns `true` when explorer did not answer) unless the pass is stalled already.
    pub fn run(&mut self, layout: impl FnOnce() -> bool) {
        if !self.0 {
            self.0 = layout();
        }
    }

    /// [`Stall::run`] for a bar that `reserves`. A bar that does not (an overlay or auto-hide dock) never needs explorer's
    /// answer: it is always laid out and drawn, stalled or not, and only adds to the stall when it asks for a retry.
    pub fn run_for(&mut self, reserves: bool, layout: impl FnOnce() -> bool) {
        if reserves {
            self.run(layout);
        } else if layout() {
            self.0 = true;
        }
    }

    pub fn stalled(&self) -> bool {
        self.0
    }
}

/// How long after the first direct `SETPOS` the work area is read: explorer cuts it a moment after the call returns (the
/// live log read it too early at +0.4 s and warned, yet it was cut a few seconds later).
pub const WORK_AREA_CHECK_MS: u32 = 2000;

/// The one check of the direct call's effect on the work area: made once per process, [`WORK_AREA_CHECK_MS`] after the first
/// `SETPOS` that went through it.
struct WorkAreaCheck {
    /// The check was armed (it is never armed twice).
    armed: bool,
    /// What the check reads once the timer fires.
    pending: Option<(Edge, Rect)>,
}

impl WorkAreaCheck {
    const fn new() -> Self {
        Self {
            armed: false,
            pending: None,
        }
    }

    /// `true` the first time only: the caller starts the timer.
    fn arm(&mut self, edge: Edge, strip: Rect) -> bool {
        if self.armed {
            return false;
        }
        self.armed = true;
        self.pending = Some((edge, strip));
        true
    }

    /// The strip to check, once.
    fn take(&mut self) -> Option<(Edge, Rect)> {
        self.pending.take()
    }
}

static WORK_AREA_CHECK: Mutex<WorkAreaCheck> = Mutex::new(WorkAreaCheck::new());

/// The work-area timer fired ([`msgs::TIMER_WORK_AREA`]): the strip of the first direct `SETPOS` must have cut its monitor's
/// work area by now. If not, Windows' app bar layout changed under us.
pub fn check_work_area_reserved() {
    let Some((edge, strip)) = WORK_AREA_CHECK.lock().ok().and_then(|mut c| c.take()) else {
        return;
    };
    let probe = RECT {
        left: strip.left,
        top: strip.top,
        right: strip.right,
        bottom: strip.bottom,
    };
    // SAFETY: plain calls; `info` has `cbSize` set and outlives the call.
    let work = unsafe {
        let monitor = MonitorFromRect(&probe, MONITOR_DEFAULTTONULL);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        (!monitor.is_invalid() && GetMonitorInfoW(monitor, &mut info).as_bool())
            .then_some(info.rcWork)
    };
    if let Some(w) = work {
        let work = Rect {
            left: w.left,
            top: w.top,
            right: w.right,
            bottom: w.bottom,
        };
        if !strip_reserved(edge, strip, work) {
            log::warn!("direct app bar call did not reserve; Windows layout changed?");
        }
    }
}

/// One bar window registered with explorer as an app bar.
pub struct AppBar {
    hwnd: HWND,
    edge: Edge,
    registered: bool,
    /// The explorer this bar's `ABM_NEW` was accepted by.
    registered_with: Option<ExplorerId>,
    committed: Option<Rect>,
}

fn data(hwnd: HWND, edge: Edge, rc: Rect) -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uCallbackMessage: WM_APP_ABN,
        uEdge: match edge {
            Edge::Top => ABE_TOP,
            Edge::Bottom => ABE_BOTTOM,
        },
        rc: RECT {
            left: rc.left,
            top: rc.top,
            right: rc.right,
            bottom: rc.bottom,
        },
        ..Default::default()
    }
}

/// `IsHungAppWindow` of explorer's primary tray window (a missing window is not hung: explorer is down and the
/// calls return at once).
pub fn explorer_hung() -> bool {
    // The window explorer owns, not the topmost of the class (ours, once the tray host runs).
    // SAFETY: `IsHungAppWindow` accepts any handle value and does not wait on the window.
    dbb_taskbar::os::windows::explorer_primary_taskbar()
        .is_some_and(|h| unsafe { IsHungAppWindow(HWND(h as *mut std::ffi::c_void)) }.as_bool())
}

impl AppBar {
    pub fn new(hwnd: HWND, edge: Edge) -> Self {
        Self {
            hwnd,
            edge,
            registered: false,
            registered_with: None,
            committed: None,
        }
    }

    pub fn is_registered(&self) -> bool {
        self.registered
    }

    /// Explorer restarted and forgot the bar: the next [`place`](Self::place) registers again.
    pub fn forget(&mut self) {
        self.registered = false;
        self.registered_with = None;
        self.committed = None;
    }

    /// `TaskbarCreated`. `now` is explorer's identity ([`explorer_id`]). Explorer restarted: [`forget`](Self::forget).
    /// Same explorer (a rebroadcast, a DPI change, another program): the registration stands (`ABM_NEW` would answer FALSE for
    /// it) and only the committed strip is dropped, so the next layout sends `SETPOS` again.
    pub fn taskbar_created(&mut self, now: Option<ExplorerId>) {
        match on_taskbar_created(self.registered, self.registered_with, now) {
            OnTaskbarCreated::KeepRegistration => self.committed = None,
            OnTaskbarCreated::Forget => self.forget(),
        }
    }

    /// `ABM_NEW`. When explorer answers FALSE although its window is there, it may still hold an older registration of this
    /// window: `ABM_REMOVE`, then `ABM_NEW` once more. A refusal is never taken for "registered".
    fn register(&mut self, monitor: Rect) -> Result<(), Placed> {
        let explorer = explorer_id();
        let mut d = data(self.hwnd, self.edge, monitor);
        let started = Instant::now();
        let mut answer = call(ABM_NEW, &mut d);
        let mut elapsed = started.elapsed().as_millis();
        if after_new(answer, elapsed, explorer.is_some()) == NewStep::RemoveAndRetry {
            log::info!(
                "app bar {:#x}: explorer refused ABM_NEW; ABM_REMOVE and ABM_NEW once more",
                self.hwnd.0 as isize
            );
            let mut gone = data(
                self.hwnd,
                self.edge,
                Rect {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
            );
            call(ABM_REMOVE, &mut gone);
            let started = Instant::now();
            answer = call(ABM_NEW, &mut d);
            elapsed = started.elapsed().as_millis();
        }
        if answer == 0 {
            return Err(new_failure(elapsed, explorer.is_some()));
        }
        self.registered = true;
        self.registered_with = explorer;
        self.committed = None;
        Ok(())
    }

    /// Once per process, after the first `SETPOS` that went through the direct call: arms the one-shot timer that reads the
    /// work area ([`check_work_area_reserved`]); explorer has not cut it yet when the call returns.
    fn check_direct_reserved(&self, strip: Rect) {
        if !crate::tray::direct_app_bars() || strip.height() <= 0 {
            return;
        }
        if !WORK_AREA_CHECK
            .lock()
            .is_ok_and(|mut c| c.arm(self.edge, strip))
        {
            return;
        }
        let app = crate::msgs::app_hwnd();
        if app != 0 {
            // SAFETY: our own window and timer id; a one-shot, killed by its handler.
            unsafe {
                SetTimer(
                    Some(HWND(app as *mut _)),
                    crate::msgs::TIMER_WORK_AREA,
                    WORK_AREA_CHECK_MS,
                    None,
                )
            };
        }
    }

    /// Reserves a strip of `thickness` on the `monitor` rectangle's edge: registers if needed, asks `QUERYPOS`,
    /// cuts, and sends `SETPOS` when the strip is not the committed one. The same call moves a registered bar to
    /// another monitor (S1b approach A).
    pub fn place(&mut self, monitor: Rect, thickness: i32) -> Placed {
        if let Some(early) = gate(explorer_id().is_some(), explorer_hung()) {
            return early;
        }
        if !self.registered {
            crate::guard::appbar_changing(self.hwnd.0 as isize);
            if let Err(failed) = self.register(monitor) {
                return failed;
            }
        }
        let mut d = data(self.hwnd, self.edge, monitor);
        // The call writes the proposed rectangle back into `d.rc`.
        let answer = call(ABM_QUERYPOS, &mut d);
        let Some(proposed) = queried(answer, d.rc) else {
            log::warn!(
                "app bar {:#x}: ABM_QUERYPOS got no answer; nothing committed, retrying",
                self.hwnd.0 as isize
            );
            return Placed::Retry;
        };
        let strip = cut(self.edge, proposed, thickness);
        let mut committed_now = false;
        if needs_setpos(self.committed, strip) {
            crate::guard::appbar_changing(self.hwnd.0 as isize);
            let mut d = data(self.hwnd, self.edge, strip);
            let answer = call(ABM_SETPOS, &mut d);
            self.committed = committed_after(self.committed, strip, answer);
            committed_now = self.committed == Some(strip);
            if committed_now {
                self.check_direct_reserved(strip);
            } else {
                log::warn!("app bar {:#x}: ABM_SETPOS was not delivered (explorer or the tray host did not answer); retried at the next layout", self.hwnd.0 as isize);
            }
        }
        Placed::Strip {
            rect: strip,
            committed_now,
        }
    }

    /// `ABM_REMOVE`; the window is destroyed right after. A no-op when the bar is not registered.
    pub fn remove(&mut self) {
        if self.registered && !explorer_hung() {
            crate::guard::appbar_changing(self.hwnd.0 as isize);
            let mut d = data(
                self.hwnd,
                self.edge,
                Rect {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
            );
            call(ABM_REMOVE, &mut d);
        }
        self.registered = false;
        self.committed = None;
    }
}

/// `ABM_REMOVE` for each window (logoff, 3.4), on a worker so a hung explorer cannot hold the UI: waits at most
/// `wait_ms`. `true` when the worker finished in time.
pub fn remove_all_bounded(hwnds: Vec<isize>, wait_ms: u64) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("dbb-appbar-remove".into())
        .spawn(move || {
            for h in hwnds {
                let mut d = data(
                    HWND(h as *mut _),
                    Edge::Top,
                    Rect {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    },
                );
                call(ABM_REMOVE, &mut d);
            }
            let _ = tx.send(());
        });
    spawned.is_ok()
        && rx
            .recv_timeout(std::time::Duration::from_millis(wait_ms))
            .is_ok()
}

/// `ABM_ACTIVATE`, for the bar's `WM_ACTIVATE`.
pub fn activate(hwnd: HWND) {
    notify(ABM_ACTIVATE, hwnd);
}

/// `ABM_WINDOWPOSCHANGED`, for the bar's `WM_WINDOWPOSCHANGED`.
pub fn window_pos_changed(hwnd: HWND) {
    notify(ABM_WINDOWPOSCHANGED, hwnd);
}

fn notify(message: u32, hwnd: HWND) {
    if explorer_hung() {
        return;
    }
    let mut d = data(
        hwnd,
        Edge::Top,
        Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
    );
    call(message, &mut d);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
        Rect {
            left: l,
            top: t,
            right: rr,
            bottom: b,
        }
    }

    // The wire layout tests live with the encoder (`dbb_taskbar::os::windows::appbar_wire`).

    fn id(hwnd: isize, pid: u32) -> Option<ExplorerId> {
        Some(ExplorerId { hwnd, pid })
    }

    #[test]
    fn a_taskbar_created_from_the_same_explorer_keeps_the_registration() {
        let at_new = id(0x30a2c, 0x8ef8);
        assert_eq!(
            on_taskbar_created(true, at_new, id(0x30a2c, 0x8ef8)),
            OnTaskbarCreated::KeepRegistration
        );
    }

    #[test]
    fn a_new_explorer_window_or_process_or_none_forgets_the_bar() {
        let at_new = id(0x30a2c, 0x8ef8);
        assert_eq!(
            on_taskbar_created(true, at_new, id(0x30a2c, 0x1234)),
            OnTaskbarCreated::Forget,
            "new process"
        );
        assert_eq!(
            on_taskbar_created(true, at_new, id(0x77, 0x8ef8)),
            OnTaskbarCreated::Forget,
            "new window"
        );
        assert_eq!(
            on_taskbar_created(true, at_new, None),
            OnTaskbarCreated::Forget,
            "explorer has no taskbar window yet"
        );
        // Never registered, or registered without a known explorer: nothing to keep.
        assert_eq!(
            on_taskbar_created(false, at_new, at_new),
            OnTaskbarCreated::Forget
        );
        assert_eq!(
            on_taskbar_created(true, None, at_new),
            OnTaskbarCreated::Forget
        );
    }

    #[test]
    fn a_kept_registration_drops_only_the_committed_strip() {
        let mut b = AppBar::new(HWND(std::ptr::null_mut()), Edge::Top);
        let strip = r(0, 0, 2560, 37);
        b.registered = true;
        b.registered_with = id(1, 2);
        b.committed = Some(strip);
        b.taskbar_created(id(1, 2));
        assert!(b.is_registered() && b.committed.is_none());
        assert!(
            needs_setpos(b.committed, strip),
            "SETPOS goes out again, without ABM_NEW"
        );
        b.committed = Some(strip);
        b.taskbar_created(id(1, 3));
        assert!(!b.is_registered() && b.registered_with.is_none() && b.committed.is_none());
    }

    #[test]
    fn a_refused_new_is_retried_once_only_when_explorer_is_there_and_answered_in_time() {
        assert_eq!(after_new(1, 10, true), NewStep::Registered);
        assert_eq!(after_new(0, 10, true), NewStep::RemoveAndRetry);
        assert_eq!(
            after_new(0, 10, false),
            NewStep::Refused,
            "explorer has no window"
        );
        assert_eq!(
            after_new(0, u128::from(CALL_TIMEOUT_MS), true),
            NewStep::Refused,
            "a timeout is not a refusal"
        );
        assert_eq!(
            after_new(1, u128::from(CALL_TIMEOUT_MS) + 5, true),
            NewStep::Registered
        );
    }

    #[test]
    fn a_new_that_timed_out_with_explorer_there_is_a_retry_and_a_fast_false_is_a_refusal() {
        let limit = u128::from(CALL_TIMEOUT_MS);
        assert_eq!(new_failure(limit, true), Placed::Retry);
        assert_eq!(new_failure(limit + 50, true), Placed::Retry);
        assert!(new_failure(limit, true).wants_retry());
        assert_eq!(
            new_failure(10, true),
            Placed::NotRegistered,
            "a fast FALSE: the REMOVE+NEW round already ran"
        );
        assert_eq!(
            new_failure(limit, false),
            Placed::NotRegistered,
            "explorer has no window: TaskbarCreated comes"
        );
        // A timeout skips the REMOVE+NEW round (`after_new`), so the failure is returned after one call.
        assert_eq!(after_new(0, limit, true), NewStep::Refused);
    }

    #[test]
    fn a_failed_querypos_gives_no_rectangle() {
        let rc = RECT {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1440,
        };
        assert_eq!(queried(0, rc), None);
        assert_eq!(queried(1, rc), Some(r(0, 0, 2560, 1440)));
        assert!(Placed::Retry.wants_retry() && Placed::ExplorerHung.wants_retry());
        assert!(!Placed::NotRegistered.wants_retry() && !Placed::NoExplorer.wants_retry());
        assert!(!Placed::Strip {
            rect: r(0, 0, 1, 1),
            committed_now: true
        }
        .wants_retry());
    }

    #[test]
    fn no_explorer_window_is_not_a_retry_and_a_hung_one_is() {
        assert_eq!(gate(false, false), Some(Placed::NoExplorer));
        assert_eq!(gate(false, true), Some(Placed::NoExplorer));
        assert_eq!(gate(true, true), Some(Placed::ExplorerHung));
        assert_eq!(gate(true, false), None);
    }

    #[test]
    fn the_relayout_retry_backs_off_then_stops_and_a_success_starts_it_over() {
        use RelayoutStep::{Probe, Retry, Wait};
        let mut b = RelayoutBackoff::default();
        let hwnd = || Some(0x40);
        for ms in [1000, 2000, 4000, 8000, 16_000, 30_000] {
            assert_eq!(
                b.next_step(|| panic!("explorer is not looked up while the ladder runs")),
                Retry(ms)
            );
        }
        assert_eq!(
            b.next_step(hwnd),
            Probe {
                explorer: 0x40,
                generation: 0
            },
            "used up: one probe"
        );
        assert_eq!(b.next_step(|| panic!("one probe at a time")), Wait);
        assert_eq!(b.next_step(hwnd), Wait);
        b.reset();
        assert_eq!(b.next_step(hwnd), Retry(1000));
        assert_eq!(b.next_step(hwnd), Retry(2000));
    }

    #[test]
    fn the_probe_is_armed_once_and_its_answer_starts_the_ladder_over() {
        use RelayoutStep::{Probe, Retry, Wait};
        let mut b = RelayoutBackoff::default();
        for _ in 0..RELAYOUT_STEPS_MS.len() {
            b.next_step(|| None);
        }
        // Explorer has no taskbar window: `TaskbarCreated` covers it, nothing is sent or remembered.
        assert_eq!(b.next_step(|| None), Wait);
        assert_eq!(
            b.next_step(|| Some(7)),
            Probe {
                explorer: 7,
                generation: 0
            }
        );
        assert_eq!(b.next_step(|| Some(7)), Wait);
        // An answer that is not for the probe that is out changes nothing.
        assert!(!b.answered(5));
        assert_eq!(b.next_step(|| Some(7)), Wait);
        // Explorer recovered: relayout, ladder reset.
        assert!(b.answered(0));
        assert!(!b.answered(0), "an answer counts once");
        assert_eq!(b.next_step(|| None), Retry(1000));
        // The probe was answered but the calls still fail: the ladder runs once more, then no second probe round.
        for _ in 1..RELAYOUT_STEPS_MS.len() {
            b.next_step(|| None);
        }
        assert_eq!(b.next_step(|| panic!("no second probe round")), Wait);
        assert_eq!(b.next_step(|| Some(7)), Wait);
        // A layout that went through (or a new explorer) allows one probe round again.
        b.reset();
        for _ in 0..RELAYOUT_STEPS_MS.len() {
            b.next_step(|| None);
        }
        assert_eq!(
            b.next_step(|| Some(7)),
            Probe {
                explorer: 7,
                generation: 0
            }
        );
    }

    #[test]
    fn a_layout_that_went_through_forgets_a_probe_that_is_still_out() {
        use RelayoutStep::{Probe, Retry};
        let mut b = RelayoutBackoff::default();
        for _ in 0..RELAYOUT_STEPS_MS.len() {
            b.next_step(|| None);
        }
        assert_eq!(
            b.next_step(|| Some(7)),
            Probe {
                explorer: 7,
                generation: 0
            }
        );
        b.reset();
        assert!(!b.answered(0), "its answer is ignored");
        assert_eq!(b.next_step(|| None), Retry(1000));
    }

    #[test]
    fn a_late_answer_of_a_probe_forgotten_by_a_reset_does_not_count_for_the_next_probe() {
        use RelayoutStep::Probe;
        let mut b = RelayoutBackoff::default();
        for _ in 0..RELAYOUT_STEPS_MS.len() {
            b.next_step(|| None);
        }
        assert_eq!(
            b.next_step(|| Some(7)),
            Probe {
                explorer: 7,
                generation: 0
            }
        );
        b.reset();
        for _ in 0..RELAYOUT_STEPS_MS.len() {
            b.next_step(|| None);
        }
        assert_eq!(
            b.next_step(|| Some(7)),
            Probe {
                explorer: 7,
                generation: 1
            },
            "a new generation"
        );
        assert!(!b.answered(0), "the old probe's answer");
        assert!(b.answered(1), "the new probe's own answer");
    }

    #[test]
    fn a_new_explorer_forgets_the_probe_and_ignores_its_late_answer() {
        use RelayoutStep::{Probe, Retry};
        let mut b = RelayoutBackoff::default();
        for _ in 0..RELAYOUT_STEPS_MS.len() {
            b.next_step(|| None);
        }
        assert_eq!(
            b.next_step(|| Some(7)),
            Probe {
                explorer: 7,
                generation: 0
            }
        );
        b.restart();
        assert!(!b.answered(0), "the old explorer's probe");
        assert_eq!(b.next_step(|| None), Retry(1000));
        for _ in 1..RELAYOUT_STEPS_MS.len() {
            b.next_step(|| None);
        }
        assert_eq!(
            b.next_step(|| Some(9)),
            Probe {
                explorer: 9,
                generation: 1
            }
        );
        // A failed send leaves no probe out: the next stall sends again.
        b.probe_failed();
        assert_eq!(
            b.next_step(|| Some(9)),
            Probe {
                explorer: 9,
                generation: 1
            }
        );
    }

    #[test]
    fn after_one_bar_gets_no_answer_the_rest_of_the_pass_calls_nothing() {
        let mut calls = Vec::new();
        let mut stall = Stall::default();
        for (i, answers) in [true, false, true, true].into_iter().enumerate() {
            stall.run(|| {
                calls.push(i);
                !answers // explorer did not answer the second bar
            });
        }
        assert_eq!(
            calls,
            [0, 1],
            "the third and fourth bar never call explorer"
        );
        assert!(stall.stalled());

        let mut calls = 0;
        let mut ok = Stall::default();
        for _ in 0..3 {
            ok.run(|| {
                calls += 1;
                false
            });
        }
        assert_eq!((calls, ok.stalled()), (3, false));

        // The first layout resumes a stall of an earlier step.
        let mut calls = 0;
        let mut resumed = Stall::new(true);
        resumed.run(|| {
            calls += 1;
            false
        });
        assert_eq!((calls, resumed.stalled()), (0, true));
    }

    #[test]
    fn a_bar_that_does_not_reserve_is_laid_out_even_when_the_pass_stalled() {
        let mut calls = Vec::new();
        let mut stall = Stall::default();
        // (reserves, explorer answered)
        for (i, (reserves, answers)) in [(true, false), (false, true), (true, true), (false, true)]
            .into_iter()
            .enumerate()
        {
            stall.run_for(reserves, || {
                calls.push(i);
                !answers
            });
        }
        assert_eq!(
            calls,
            [0, 1, 3],
            "the reserving bar after the stall waits; the overlay docks are drawn"
        );
        assert!(stall.stalled());

        // A bar that does not reserve does not stall the others, and a resumed stall still lets it through.
        let mut calls = 0;
        let mut stall = Stall::new(true);
        stall.run_for(false, || {
            calls += 1;
            false
        });
        assert_eq!((calls, stall.stalled()), (1, true));
        let mut free = Stall::default();
        free.run_for(false, || false);
        free.run_for(true, || {
            calls += 1;
            false
        });
        assert_eq!((calls, free.stalled()), (2, false));
    }

    #[test]
    fn an_answer_that_cannot_be_read_back_is_none() {
        assert_eq!(rc_from_words(None), None);
        let words = [0x28, 1, 2, 1, 0xffff_f600, 0, 0, 28, 0, 0];
        assert_eq!(
            rc_from_words(Some(&words)),
            Some(RECT {
                left: -2560,
                top: 0,
                right: 0,
                bottom: 28
            })
        );
    }

    #[test]
    fn the_work_area_loses_the_strip_when_the_call_reserved() {
        let top = r(0, 0, 2560, 37);
        assert!(strip_reserved(Edge::Top, top, r(0, 37, 2560, 1392)));
        assert!(
            strip_reserved(Edge::Top, top, r(0, 85, 2560, 1392)),
            "another bar below it"
        );
        assert!(
            !strip_reserved(Edge::Top, top, r(0, 0, 2560, 1392)),
            "the work area starts at the monitor's top"
        );
        let dock = r(0, 1355, 2560, 1440);
        assert!(strip_reserved(Edge::Bottom, dock, r(0, 0, 2560, 1355)));
        assert!(!strip_reserved(Edge::Bottom, dock, r(0, 0, 2560, 1440)));
    }

    #[test]
    fn the_work_area_check_is_armed_once_and_taken_once() {
        let mut check = WorkAreaCheck::new();
        assert_eq!(check.take(), None, "nothing armed, nothing to read");
        let first = r(0, 0, 2560, 28);
        assert!(
            check.arm(Edge::Top, first),
            "the first direct SETPOS starts the timer"
        );
        assert!(
            !check.arm(Edge::Bottom, r(0, 1355, 2560, 1440)),
            "a later SETPOS does not arm it again"
        );
        assert_eq!(
            check.take(),
            Some((Edge::Top, first)),
            "the timer reads the first strip"
        );
        assert_eq!(check.take(), None, "the check runs once");
        assert!(
            !check.arm(Edge::Top, first),
            "and is never armed again after it ran"
        );
    }

    #[test]
    fn s1b_rects_at_100_percent_with_the_taskbar_visible() {
        // QUERYPOS answers (0,0,2560,1392) for the monitor rectangle (the 48 px taskbar is cut off the bottom).
        let q = r(0, 0, 2560, 1392);
        assert_eq!(cut(Edge::Top, q, 37), r(0, 0, 2560, 37));
        assert_eq!(cut(Edge::Bottom, q, 85), r(0, 1307, 2560, 1392));
    }

    #[test]
    fn the_guard_hides_the_taskbar_so_the_dock_strip_starts_at_the_monitor_edge() {
        let q = r(0, 0, 2560, 1440);
        assert_eq!(cut(Edge::Bottom, q, 85), r(0, 1355, 2560, 1440));
    }

    #[test]
    fn the_secondary_monitor_keeps_its_negative_x() {
        let q = r(-2560, 0, 0, 1392);
        assert_eq!(cut(Edge::Top, q, 37), r(-2560, 0, 0, 37));
        assert_eq!(cut(Edge::Bottom, q, 85), r(-2560, 1307, 0, 1392));
    }

    #[test]
    fn a_thickness_larger_than_the_answer_is_clamped() {
        assert_eq!(cut(Edge::Top, r(0, 0, 100, 20), 50), r(0, 0, 100, 20));
        assert_eq!(cut(Edge::Bottom, r(0, 0, 100, 20), -5), r(0, 20, 100, 20));
    }

    #[test]
    fn setpos_only_when_the_strip_changed() {
        let s = r(0, 1307, 2560, 1392);
        assert!(needs_setpos(None, s));
        assert!(!needs_setpos(Some(s), s));
        assert!(needs_setpos(Some(s), r(0, 1308, 2560, 1392)));
    }

    #[test]
    fn a_setpos_that_did_not_reach_explorer_is_not_committed_and_is_sent_again() {
        let s = r(0, 0, 2560, 37);
        // Delivered: explorer answers TRUE.
        assert_eq!(committed_after(None, s, 1), Some(s));
        // Not delivered (0): still nothing committed, so the next layout needs SETPOS again.
        let after = committed_after(None, s, 0);
        assert_eq!(after, None);
        assert!(needs_setpos(after, s));
        // A failed move keeps the older strip (which is what explorer holds), and the new one is still due.
        let old = r(0, 0, 2560, 30);
        let kept = committed_after(Some(old), s, 0);
        assert_eq!(kept, Some(old));
        assert!(needs_setpos(kept, s));
    }

    #[test]
    fn moving_the_dock_to_another_monitor_changes_the_strip_and_only_the_strip() {
        // The dock moves from DISPLAY1 (0..2560) to DISPLAY2 (-2560..0): same registration, new QUERYPOS rect.
        let on_1 = cut(Edge::Bottom, r(0, 0, 2560, 1392), 85);
        let on_2 = cut(Edge::Bottom, r(-2560, 0, 0, 1392), 85);
        assert!(needs_setpos(Some(on_1), on_2));
        assert_eq!((on_2.top, on_2.bottom), (on_1.top, on_1.bottom));
        // A top bar next to it is untouched: its strip does not depend on the bottom edge.
        assert_eq!(
            cut(Edge::Top, r(0, 0, 2560, 1392), 37),
            cut(Edge::Top, r(0, 0, 2560, 1440), 37)
        );
    }
}
