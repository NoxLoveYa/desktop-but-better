//! Bringing a window of another app to the front (docs/window-switching.md 2.5). One routine for every "show me this
//! window" of the shell: the dock click, the dock window list, the menus' window rows (`launch::activate`), the first
//! window of a launched app, the Alt+Tab switcher. All of them run the same escalating ladder (`dbb-activate`), over a
//! fullscreen game too (owner decision 2026-12-07).
//!
//! The decision ([`plan`]) is pure and takes the facts read at the call; [`bring_to_front_as`] reads them, grants and runs
//! the ladder. The first half of the ladder (the restore of a minimised window and the plain call) runs on the UI thread:
//! it queues or calls once and never waits. When the plain call is refused, the rest (the attach, the injected keys, the
//! z-order raise, with their bounded waits of 1 ms pauses) runs on a thread of its own, which logs the activation's one
//! line when it is done, so the UI thread never stalls. A window of an elevated program goes to the admin helper instead
//! (`super::admin`, `Way::Delegated`), which runs the same ladder elevated. Never `SwitchToThisWindow`. The dock waits for a
//! visible Start to close before it asks (`dock::menus::activate`).

use std::time::Instant;

use dbb_activate::{ladder, Report, Req, WinOs};
use windows::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
        System::SystemInformation::GetTickCount,
        UI::{
            Input::KeyboardAndMouse::IsWindowEnabled,
            WindowsAndMessaging::{
                AllowSetForegroundWindow, FindWindowExW, GetAncestor, GetForegroundWindow,
                GetLastActivePopup, GetMessageTime, GetWindowThreadProcessId, IsIconic, IsWindow,
                IsWindowVisible, PostMessageW, ShowWindowAsync, GA_ROOTOWNER, SW_MINIMIZE,
                WM_CLOSE,
            },
        },
    },
};

use super::Hwnd;

mod line;

pub use line::after_click;

/// How an activation went, in the words of the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// The plain `SetForegroundWindow` was enough.
    Plain,
    /// The attach to the foreground window's thread was needed.
    Attached,
    /// The attach to the target's own thread was needed (no other program in front).
    AttachedTarget,
    /// The injected Alt and Ctrl keys were needed.
    Injected,
    /// The foreground was refused to the end: the window only came to the top of the z-order, without activation.
    Raised,
    /// A window of an elevated program: the call was handed to the admin helper, which runs the same ladder and whose answer
    /// is logged when it comes.
    Delegated,
    /// The plain call was refused: the rest of the ladder runs on a thread of its own, which logs the way it went.
    Queued,
    /// Nothing worked, or nothing more was allowed.
    Failed,
}

impl From<ladder::Way> for Way {
    fn from(way: ladder::Way) -> Self {
        match way {
            ladder::Way::Plain => Way::Plain,
            ladder::Way::Attached => Way::Attached,
            ladder::Way::AttachedTarget => Way::AttachedTarget,
            ladder::Way::Injected => Way::Injected,
            ladder::Way::Raised => Way::Raised,
            ladder::Way::Failed => Way::Failed,
        }
    }
}

/// Why the caller may take the foreground now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entitlement {
    /// A popup of ours holds the foreground (window list): Windows always lets the foreground process set it.
    Foreground,
    /// As [`Entitlement::Foreground`], for the Alt+Tab switcher's overlay; `commit` is the hook's tick of Alt's release
    /// that chose the window (`None`: chosen with the mouse or Enter). Other input is measured from there.
    Switch { commit: Option<u32> },
    /// The user's click on one of our no-activate windows; `at` is `GetMessageTime()` of the click.
    Click { at: u32 },
}

impl Entitlement {
    /// A click being handled now: reads the time of the message in progress. Call it on the UI thread, in the handler
    /// of the user's input.
    pub fn click_now() -> Self {
        // SAFETY: a read of the time of the message being handled.
        Entitlement::Click {
            at: unsafe { GetMessageTime() } as u32,
        }
    }

    /// Milliseconds from the click to `now` (`GetTickCount`), for the log; `None` for a held foreground (no click).
    pub fn age_ms(self, now: u32) -> Option<u32> {
        match self {
            Entitlement::Foreground | Entitlement::Switch { .. } => None,
            Entitlement::Click { at } => Some(now.wrapping_sub(at)),
        }
    }

    /// The tick the user's other input is measured from: the click, Alt's release for the switcher, else `now`. Input
    /// within [`super::pending::INPUT_GRACE_MS`] of it is the same gesture (a key coming up).
    pub fn anchor(self, now: u32) -> u32 {
        match self {
            Entitlement::Click { at } => at,
            Entitlement::Switch { commit: Some(at) } => at,
            Entitlement::Foreground | Entitlement::Switch { commit: None } => now,
        }
    }

    /// The input is still the one that entitles us: always for a held foreground; for a click, when the user gave no
    /// input since (`last_input`: `GetTickCount` of the last input of the session, `None` when unknown). With other
    /// input since, only the plain call is made: Windows is left to flash the taskbar button instead of pulling the app in
    /// front of what the user types in.
    pub fn is_last_input(self, last_input: Option<u32>) -> bool {
        match self {
            Entitlement::Foreground | Entitlement::Switch { .. } => true,
            Entitlement::Click { at } => {
                last_input.is_some_and(|last| !super::pending::input_after_click(last, at))
            }
        }
    }
}

/// `GetTickCount`: the clock of `GetMessageTime` and `GetLastInputInfo`.
pub fn tick_now() -> u32 {
    // SAFETY: no preconditions.
    unsafe { GetTickCount() }
}

/// What a probe of a window says right now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Live {
    /// `IsWindow`.
    pub alive: bool,
    /// `IsWindowVisible`.
    pub visible: bool,
    /// `DWMWA_CLOAKED` is not 0 (another virtual desktop, a suspended app).
    pub cloaked: bool,
    /// `IsIconic`.
    pub minimized: bool,
}

impl Live {
    /// A window the user can be shown: alive, visible, not cloaked. Minimised counts (it is restored).
    pub fn usable(self) -> bool {
        self.alive && self.visible && !self.cloaked
    }
}

fn hwnd(h: Hwnd) -> HWND {
    HWND(h as *mut _)
}

/// Reads the state of a window now. None of the calls waits on the window's thread.
pub fn probe(h: Hwnd) -> Live {
    let w = hwnd(h);
    // SAFETY: plain calls with a handle by value; a stale handle answers false.
    let (alive, visible, minimized) = unsafe {
        (
            IsWindow(Some(w)).as_bool(),
            IsWindowVisible(w).as_bool(),
            IsIconic(w).as_bool(),
        )
    };
    if !alive {
        return Live::default();
    }
    let mut cloaked = 0u32;
    // SAFETY: `cloaked` is a live local and the size passed is that of a `u32`, which is what the attribute writes.
    let r = unsafe {
        DwmGetWindowAttribute(
            w,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
    };
    Live {
        alive,
        visible,
        cloaked: r.is_ok() && cloaked != 0,
        minimized,
    }
}

/// The root owner of a window (a dialog's owner), `0` for none.
pub fn root_owner(h: Hwnd) -> Hwnd {
    // SAFETY: a plain call with a handle by value.
    unsafe { GetAncestor(hwnd(h), GA_ROOTOWNER) }.0 as isize
}

/// The window "in front" for a foreground window `fg`: its root owner, so a dialog in front counts as its owner being in
/// front. `0` for no foreground window. `root_of` is [`root_owner`] (a parameter for the tests).
pub fn front_of(fg: Hwnd, root_of: impl Fn(Hwnd) -> Hwnd) -> Hwnd {
    if fg == 0 {
        0
    } else {
        root_of(fg)
    }
}

/// `GetAncestor(GetForegroundWindow(), GA_ROOTOWNER)`, `0` for none.
pub fn front_root() -> Hwnd {
    // SAFETY: no preconditions.
    let fg = unsafe { GetForegroundWindow() }.0 as isize;
    front_of(fg, root_owner)
}

/// The last active popup of a window, as [`plan`] wants it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Popup {
    pub hwnd: Hwnd,
    pub visible: bool,
    pub enabled: bool,
}

/// What [`plan`] decides from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts {
    pub hwnd: Hwnd,
    pub live: Live,
    /// [`front_root`] is this window.
    pub front_is_target: bool,
    /// `GetLastActivePopup(hwnd)` when it differs from the window.
    pub popup: Option<Popup>,
    /// The input that entitles us is still the last one ([`Entitlement::is_last_input`]).
    pub click_is_last_input: bool,
}

/// The steps of one activation, in the order they run: grant, then the ladder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The window to give the foreground: the window's last active popup when it is visible and enabled (a modal
    /// dialog), else the window.
    pub foreground_to: Hwnd,
    /// The entitling input is still the last one: `AllowSetForegroundWindow` for the app's processes first, and the steps
    /// of the ladder beyond the plain call (the attach, the keys, the z-order raise) are allowed. Without it only the
    /// restore and the plain call are made.
    pub grant: bool,
}

/// Pure decision of [`bring_to_front_as`]. `None`: nothing to do (dead, hidden or cloaked, or in front and not minimised).
pub fn plan(f: &Facts) -> Option<Plan> {
    if !f.live.usable() || (f.front_is_target && !f.live.minimized) {
        return None;
    }
    let foreground_to = match f.popup {
        Some(p) if p.visible && p.enabled => p.hwnd,
        _ => f.hwnd,
    };
    Some(Plan {
        foreground_to,
        grant: f.click_is_last_input,
    })
}

fn read_popup(h: Hwnd) -> Option<Popup> {
    let w = hwnd(h);
    // SAFETY: plain calls with a handle by value; a stale handle answers with the handle itself or a null.
    let p = unsafe { GetLastActivePopup(w) };
    if p == w || p.0.is_null() {
        return None;
    }
    // SAFETY: as above.
    let (visible, enabled) =
        unsafe { (IsWindowVisible(p).as_bool(), IsWindowEnabled(p).as_bool()) };
    Some(Popup {
        hwnd: p.0 as isize,
        visible,
        enabled,
    })
}

fn read_facts(h: Hwnd, e: Entitlement) -> Facts {
    let live = probe(h);
    let usable = live.usable();
    Facts {
        hwnd: h,
        live,
        front_is_target: usable && front_root() == h,
        popup: if usable { read_popup(h) } else { None },
        click_is_last_input: e.is_last_input(super::hook::last_input_tick()),
    }
}

fn process_of(w: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: `pid` is a live local the call writes through.
    unsafe { GetWindowThreadProcessId(w, Some(&mut pid)) };
    pid
}

fn allow(pid: u32) {
    // SAFETY: a plain call; a refusal only leaves the app to the normal foreground rules.
    if let Err(e) = unsafe { AllowSetForegroundWindow(pid) } {
        log::debug!("AllowSetForegroundWindow({pid}): {e}");
    }
}

/// Lets the window's process, and for a UWP frame the process of its `CoreWindow` (where the frame hands the focus),
/// take the foreground itself during the activation.
fn grant(h: Hwnd) {
    let frame = hwnd(h);
    let pid = process_of(frame);
    if pid != 0 {
        allow(pid);
    }
    // SAFETY: a plain call; no child of that class gives an error.
    let content =
        unsafe { FindWindowExW(Some(frame), None, w!("Windows.UI.Core.CoreWindow"), None) };
    if let Ok(content) = content {
        let inner = process_of(content);
        if inner != 0 && inner != pid {
            allow(inner);
        }
    }
}

/// How an activation went, with the steps for the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activated {
    pub way: Way,
    /// What each step did (the foreground before and after, why a call was refused, the attaches); empty when nothing
    /// was called.
    pub detail: String,
}

impl Activated {
    /// An activation with nothing to tell but its way.
    pub fn of(way: Way) -> Self {
        Activated {
            way,
            detail: String::new(),
        }
    }
}

/// [`bring_to_front_as`] for a caller that has no line of its own to name (a launched app's first window).
pub fn bring_to_front(h: Hwnd, e: Entitlement) -> Way {
    bring_to_front_as(h, e, "launched app").way
}

/// Brings `h`, a window of another app, to the front on the monitor it is on (it is never moved): restores it when it is
/// minimised, shows its modal dialog when it has one. Call it on the UI thread while handling the user's input; it
/// returns at once, with `Way::Queued` when the rest of the ladder runs on its thread. One `info` line, named by `who`
/// (`dock click`, `menu`, `switcher`, ...), says how it went: here, or from that thread when it is done.
pub fn bring_to_front_as(h: Hwnd, e: Entitlement, who: &'static str) -> Activated {
    let started = Instant::now();
    let after = e.age_ms(tick_now());
    let done = start(h, e, who, after, started);
    if done.way != Way::Queued {
        let ui_ms = started.elapsed().as_millis() as u32;
        log::info!("{}", line::activated(who, h, &done, after, ui_ms, None));
    }
    done
}

/// What the thread of a queued activation needs.
struct Handoff {
    who: &'static str,
    hwnd: Hwnd,
    after_click: Option<u32>,
    ui_ms: u32,
    os: WinOs,
    req: Req,
    first: Report,
}

impl Handoff {
    /// The rest of the ladder, then the activation's line.
    fn run(mut self) {
        let began = Instant::now();
        let report = ladder::finish(&mut self.os, &self.req, self.first);
        let done = Activated {
            way: report.way.into(),
            detail: report.describe(),
        };
        let ladder_ms = began.elapsed().as_millis() as u32;
        log::info!(
            "{}",
            line::activated(
                self.who,
                self.hwnd,
                &done,
                self.after_click,
                self.ui_ms,
                Some(ladder_ms)
            )
        );
    }
}

/// Asks the system whether the entitling input is still the last one, from any thread (`GetLastInputInfo`).
fn still_entitled(e: Entitlement) -> impl Fn() -> bool + Send + 'static {
    let anchor = e.anchor(tick_now());
    move || Entitlement::Click { at: anchor }.is_last_input(super::hook::last_input_tick())
}

fn start(
    h: Hwnd,
    e: Entitlement,
    who: &'static str,
    after_click: Option<u32>,
    started: Instant,
) -> Activated {
    let facts = read_facts(h, e);
    let Some(plan) = plan(&facts) else {
        let way = if facts.live.usable() {
            Way::Plain
        } else {
            Way::Failed
        };
        log::debug!("activate {h:#x}: nothing to do ({:?}): {way:?}", facts.live);
        return Activated::of(way);
    };
    // A window of an elevated program (Task Manager): Windows refuses every call of ours on it (UIPI), so the admin helper
    // makes them (docs/window-switching.md 2.8). Every other window, and every case where the helper cannot take it, goes on.
    let delegated = super::admin::activate(&super::admin::Activation {
        hwnd: h,
        grant: plan.grant,
        escalate: plan.grant,
    });
    if let Some(detail) = delegated {
        log::debug!("activate {h:#x}: {detail} ({plan:?}, {e:?})");
        return Activated {
            detail,
            ..Activated::of(Way::Delegated)
        };
    }
    if plan.grant {
        grant(plan.foreground_to);
        if plan.foreground_to != h {
            grant(h);
        }
    }
    let req = Req {
        hwnd: h,
        foreground_to: plan.foreground_to,
        plain: true,
        entitled: plan.grant,
        z_order: plan.grant,
        waits: 0,
    };
    let mut os = WinOs::entitled_while(still_entitled(e));
    let first = ladder::first(&mut os, &req);
    if first.way.took_foreground() || !plan.grant {
        // Done, or nothing beyond the plain call is allowed: no wait, no thread.
        let report = ladder::finish(&mut os, &req, first);
        return Activated {
            way: report.way.into(),
            detail: report.describe(),
        };
    }
    let detail = format!("{}; the rest runs on its thread", first.describe());
    let handoff = Handoff {
        who,
        hwnd: h,
        after_click,
        ui_ms: started.elapsed().as_millis() as u32,
        os,
        req: Req {
            waits: ladder::WAIT_TICKS,
            ..req
        },
        first,
    };
    queue(handoff, detail)
}

/// Runs the rest of the ladder on a thread of its own; `detail` is what the UI thread knows so far.
fn queue(handoff: Handoff, detail: String) -> Activated {
    match std::thread::Builder::new()
        .name("dbb-activate".into())
        .spawn(move || handoff.run())
    {
        Ok(_) => Activated {
            way: Way::Queued,
            detail,
        },
        Err(err) => {
            log::error!("activation thread: {err}");
            Activated {
                way: Way::Failed,
                detail: format!("{detail}; the thread could not start: {err}"),
            }
        }
    }
}
/// Minimises a window, asynchronously (DWM animates it when the user's setting says so).
pub fn minimize(h: Hwnd) {
    try_minimize(h);
}

/// [`minimize`], saying whether the request was queued (`false`: the window is gone).
pub fn try_minimize(h: Hwnd) -> bool {
    // A window of an elevated program goes to the admin helper (Windows drops our own request: UIPI).
    if super::admin::minimize(h) {
        return true;
    }
    // SAFETY: an asynchronous call on a handle that may be stale.
    let queued = unsafe { ShowWindowAsync(hwnd(h), SW_MINIMIZE) }.as_bool();
    if !queued {
        log::debug!("minimise {h:#x}: refused");
    }
    queued
}

/// Asks a window to close (`WM_CLOSE`), asynchronously.
pub fn close(h: Hwnd) {
    // SAFETY: `PostMessageW` takes any window handle and fails for a dead one.
    if let Err(e) = unsafe { PostMessageW(Some(hwnd(h)), WM_CLOSE, WPARAM(0), LPARAM(0)) } {
        log::debug!("WM_CLOSE to {h:#x}: {e}");
    }
}

#[cfg(test)]
mod tests;
