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
//! - All calls are synchronous calls into explorer: skipped while its `Shell_TrayWnd` is hung, and bounded by
//!   [`CALL_TIMEOUT_MS`] (`SHAppBarMessage` waits without limit).
//! - The calls do not go through `SHAppBarMessage` ([`call`]) as long as explorer's window is found: the message is sent to
//!   it directly with a timeout. While the tray host runs in this process that is a must, too: `SHAppBarMessage` looks the
//!   taskbar up with `FindWindow`, which returns the host's window, and `QUERYPOS`/`SETPOS` hand the data over in shared
//!   memory made for *that* window's process. Explorer cannot open that memory (for a call from this very process it is not
//!   even a handle), answers TRUE and does nothing: no strip is reserved.
//! - Explorer's window is looked up once ([`explorer_cache`]), not per call.
//! - The bar window's own notifications ([`notice`]) go out only for registered bars, and `ABM_WINDOWPOSCHANGED` once after
//!   the moves stop, not per `SetWindowPos`.

mod explorer_cache;
mod explorer_call;
mod notice;
mod relayout;
mod work_area;

use std::mem::size_of;
use std::time::Instant;

use dbb_taskbar::os::windows::appbar_wire::SEND_TIMEOUT_MS;
use windows::Win32::{
    Foundation::{HWND, RECT},
    UI::{
        Shell::{ABE_BOTTOM, ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA},
        WindowsAndMessaging::IsHungAppWindow,
    },
};

use crate::bar::{Edge, Rect};
use crate::msgs::WM_APP_ABN;

pub use explorer_call::call;
pub use notice::{activate, pos_timer, window_pos_changed, TIMER_POS};
pub use relayout::{probe_explorer, RelayoutBackoff, RelayoutStep, Stall};
pub use work_area::check_work_area_reserved;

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

/// Explorer's identity from a new lookup (`TaskbarCreated`, the relayout ladder); `None` while it has no taskbar window.
pub fn explorer_id() -> Option<ExplorerId> {
    explorer_cache::refresh()
}

/// Explorer's identity for the calls of a layout pass: the one found before while its window stands, else a new lookup.
pub fn cached_explorer_id() -> Option<ExplorerId> {
    explorer_cache::cached()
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

/// How long a call waits for explorer (`IsHungAppWindow` is checked before): the one budget the tray host and the guard use
/// too.
const CALL_TIMEOUT_MS: u32 = SEND_TIMEOUT_MS;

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
    hung_at(cached_explorer_id())
}

/// [`explorer_hung`] for the explorer a caller looked up already (one lookup per layout step).
fn hung_at(explorer: Option<ExplorerId>) -> bool {
    // The window explorer owns, not the topmost of the class (ours, once the tray host runs).
    // SAFETY: `IsHungAppWindow` accepts any handle value and does not wait on the window.
    explorer.is_some_and(|e| {
        unsafe { IsHungAppWindow(HWND(e.hwnd as *mut std::ffi::c_void)) }.as_bool()
    })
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
        notice::set_registered(self.hwnd.0 as isize, false);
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
    fn register(&mut self, monitor: Rect, explorer: Option<ExplorerId>) -> Result<(), Placed> {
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
        notice::set_registered(self.hwnd.0 as isize, true);
        Ok(())
    }

    /// Reserves a strip of `thickness` on the `monitor` rectangle's edge: registers if needed, asks `QUERYPOS`,
    /// cuts, and sends `SETPOS` when the strip is not the committed one. The same call moves a registered bar to
    /// another monitor (S1b approach A).
    pub fn place(&mut self, monitor: Rect, thickness: i32) -> Placed {
        let explorer = cached_explorer_id();
        if let Some(early) = gate(explorer.is_some(), hung_at(explorer)) {
            return early;
        }
        if !self.registered {
            crate::guard::appbar_changing(self.hwnd.0 as isize);
            if let Err(failed) = self.register(monitor, explorer) {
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
        notice::set_registered(self.hwnd.0 as isize, false);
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

#[cfg(test)]
mod tests;
