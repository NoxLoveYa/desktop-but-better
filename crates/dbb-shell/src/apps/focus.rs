//! Bringing a window of another app to the front (docs/window-switching.md 2.5). One routine for every "show me this
//! window" of the shell: the dock click, the dock window list, the menus' window rows (`launch::activate`), the first
//! window of a launched app, the Alt+Tab switcher.
//!
//! The decision ([`plan`]) is pure and takes the facts read at the call; [`bring_to_front`] reads them, grants, raises,
//! restores and logs the way it went. Nothing waits on the target: `ShowWindowAsync` and `PostMessageW` only queue, and
//! the raise never attaches to a hung thread. Never `SwitchToThisWindow`, never synthetic input, except the one opt-in
//! key over a fullscreen app (`switcher.in_fullscreen`, [`MaskKey`]) of the Alt+Tab switcher, the dock click and the dock
//! window list ([`dock_key`]). The dock waits for a visible Start to close before it asks (`dock::menus::activate`). The
//! switcher's and the dock click's activation may be tried once more after it was refused (`retry`, which sends no key);
//! a raise refused to the end brings the window to the top of the z-order without activating it (`zorder`,
//! `Way::Raised`). A window of an elevated program goes to the admin helper instead (`super::admin`, `Way::Delegated`).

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
                GetLastActivePopup, GetMessageTime, GetWindowThreadProcessId, IsHungAppWindow,
                IsIconic, IsWindow, IsWindowVisible, PostMessageW, ShowWindowAsync, GA_ROOTOWNER,
                SW_MINIMIZE, SW_RESTORE, WM_CLOSE,
            },
        },
    },
};

use super::Hwnd;
pub use crate::glass_window::{MaskKey, Way};

/// Why the caller may take the foreground now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entitlement {
    /// A popup of ours holds the foreground (window list): Windows always lets the foreground process set it.
    Foreground,
    /// As [`Entitlement::Foreground`], for the Alt+Tab switcher's overlay; `commit` is the hook's tick of Alt's release
    /// that chose the window (`None`: chosen with the mouse or Enter). The retry measures other input from there.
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

    /// The tick the one retry measures the user's other input from: the click, Alt's release for the switcher, else `now`
    /// (the refusal). Input within [`super::pending::INPUT_GRACE_MS`] of it is the same gesture (a key coming up).
    pub fn anchor(self, now: u32) -> u32 {
        match self {
            Entitlement::Click { at } => at,
            Entitlement::Switch { commit: Some(at) } => at,
            Entitlement::Foreground | Entitlement::Switch { commit: None } => now,
        }
    }

    /// The input is still the one that entitles us: always for a held foreground; for a click, when the user gave no
    /// input since (`last_input`: `GetTickCount` of the last input of the session, `None` when unknown). With other
    /// input since, Windows is left to flash the taskbar button instead of pulling the app in front of what the user
    /// types in.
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
    /// `IsHungAppWindow` of the window.
    pub target_hung: bool,
}

/// The steps of one activation, in the order they run: grant, raise (`foreground_to`), restore.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The window to give the foreground: the window's last active popup when it is visible and enabled (a modal
    /// dialog), else the window.
    pub foreground_to: Hwnd,
    /// Restore the window afterwards (it is minimised; only then: `SW_RESTORE` would un-maximise a maximised window).
    pub restore: bool,
    /// The fallback may borrow the foreground thread's input state ([`crate::glass_window::raise_foreground_keyed`]): only
    /// while the entitling input is the last one, and never to a hung window.
    pub attach: bool,
    /// `AllowSetForegroundWindow` for the app's processes first: only while we are entitled.
    pub grant: bool,
}

/// Pure decision of [`bring_to_front`]. `None`: nothing to do (dead, hidden or cloaked, or in front and not minimised).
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
        restore: f.live.minimized,
        attach: f.click_is_last_input && !f.target_hung,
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
        // SAFETY: a plain call that does not wait on the window.
        target_hung: usable && unsafe { IsHungAppWindow(hwnd(h)) }.as_bool(),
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

/// Brings `h`, a window of another app, to the front on the monitor it is on (it is never moved): restores it when it is
/// minimised, shows its modal dialog when it has one. Call it on the UI thread while handling the user's input.
/// The way it went is logged at debug level (`Plain`, `Attached`, `Raised` or `Failed`): a dead, hidden or cloaked window is
/// `Failed`; a window already in front and not minimised is `Plain` and nothing is called.
pub fn bring_to_front(h: Hwnd, e: Entitlement) -> Way {
    bring_to_front_with(h, e, false).way
}

/// How an activation went, with the steps for the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activated {
    pub way: Way,
    /// What each step did (the foreground before and after, why a call was refused, the attaches); empty when nothing
    /// was called.
    pub detail: String,
    /// Mask key pairs the raise sent over a fullscreen app (the switcher's opt-in; 0 or 1), and whether the foreground
    /// came after it.
    pub mask_keys: u8,
    pub after_mask: Option<bool>,
}

impl Activated {
    /// An activation with nothing to tell but its way.
    pub fn of(way: Way) -> Self {
        Activated {
            way,
            detail: String::new(),
            mask_keys: 0,
            after_mask: None,
        }
    }
}

/// [`bring_to_front`] with the steps reported. `retry`: a refused raise is tried once more, a few ms later, from a
/// one-shot timer ([`on_retry_timer`]): the Alt+Tab switcher asks for it, because the overlay that held the foreground is
/// gone by then, and the dock click does (`launch::activate`); only while the user gives no other input meanwhile.
pub fn bring_to_front_with(h: Hwnd, e: Entitlement, retry: bool) -> Activated {
    bring_to_front_keyed(h, e, retry, None)
}

/// The one mask key pair of a dock click or a dock window-list pick (`allowed`: `switcher.in_fullscreen`, read with
/// [`crate::switcher::keys_in_fullscreen`]); `None` when the setting is off. The raise sends it only over a fullscreen app
/// of another process ([`crate::glass_window::rungs`]).
pub fn dock_key(allowed: bool) -> Option<MaskKey> {
    allowed.then_some(MaskKey {
        left: 1,
        send: crate::switcher::send_mask_key,
    })
}

/// [`bring_to_front_with`] with `key`, the one injected key over a fullscreen app of the Alt+Tab switcher, the dock click
/// and the dock window list (`None`: the menus never inject). The order of a refused activation: the plain call, the mask
/// key and the plain call again, the attach to the target's thread, the one retry (without a key), the z-order raise.
pub fn bring_to_front_keyed(
    h: Hwnd,
    e: Entitlement,
    retry: bool,
    key: Option<MaskKey>,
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
        foreground_to: plan.foreground_to,
        restore: plan.restore,
        grant: plan.grant,
        attach: plan.attach,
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
    let raise =
        crate::glass_window::raise_foreground_keyed(hwnd(plan.foreground_to), plan.attach, key);
    let mut way = raise.way;
    let mut detail = raise.describe();
    let next = zorder::after_first_raise(way, retry, plan.grant);
    if next == zorder::Next::ZOrder {
        // No retry for this caller: the raise without activation is all that is left. It restores a minimised window
        // itself, without activating it, so the `SW_RESTORE` below (which would activate) is not sent.
        let (z_way, z_detail) = zorder::fallback(h, plan.foreground_to, facts.live.minimized);
        detail.push_str(&format!("; {z_detail}"));
        way = z_way;
    } else if plan.restore {
        // SAFETY: posts to the window's thread and returns at once; it does not wait for a hung window. After the
        // raise on purpose: the window's own activation then runs in a process that owns the foreground.
        let _ = unsafe { ShowWindowAsync(hwnd(h), SW_RESTORE) };
    }
    if next == zorder::Next::Retry {
        retry::schedule(retry::Pending {
            target: h,
            foreground_to: plan.foreground_to,
            since: e.anchor(tick_now()),
        });
        detail.push_str(&format!("; retry in {} ms", retry::RETRY_MS));
    }
    log::debug!("activate {h:#x}: {way:?} ({plan:?}, {e:?})");
    Activated {
        way,
        detail,
        mask_keys: raise.mask_keys,
        after_mask: raise.after_mask,
    }
}

pub use retry::on_timer as on_retry_timer;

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

mod retry;
mod zorder;

#[cfg(test)]
mod tests;
