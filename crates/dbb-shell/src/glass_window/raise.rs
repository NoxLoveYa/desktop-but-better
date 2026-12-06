//! Raising a window to the foreground (docs/window-switching.md 2.5, 3.7): the plan is pure ([`attach_plan`]), the calls
//! are here, and every step leaves a note in the [`Raise`] the caller logs.
//!
//! Windows only lets a process take the foreground when it received the last input event, or already is the foreground
//! process, or the foreground process is not in menu mode and the lock is not held, among others. The order of the steps:
//!
//! 0. for a click only (we just received the input): `LockSetForegroundWindow(LSFW_UNLOCK)`, which enables calls to
//!    `SetForegroundWindow` again when the foreground process left the lock set (a closed Start); the result is logged;
//! 1. the plain `SetForegroundWindow`, made at once;
//! 2. when it is refused over a fullscreen app of another process and the Alt+Tab switcher offers its [`MaskKey`] (opt-in,
//!    `switcher.in_fullscreen`): one unassigned key (never Alt), then the plain call once more;
//! 3. when it is still refused, join the input state of another thread for the length of one call (`AttachThreadInput`): the
//!    thread of the foreground window when another program is in front, then the thread of the **target** (the only
//!    thread left to join when our own window is in front: its own thread is the one that is refused). The thread of a
//!    **fullscreen app** is never joined (a kernel anti-cheat may read it as tampering), and neither is the thread of a
//!    **fullscreen target** (restored frame for a minimised one); `BringWindowToTop` is skipped when it would put the
//!    target over a fullscreen app in front on the same monitor;
//! 4. every step is checked with `GetForegroundWindow`, because `SetForegroundWindow` reports success for some refusals.
//!
//! Never `SwitchToThisWindow`, never synthetic input except that one opt-in key, never an attach to a hung thread.

use windows::Win32::{
    Foundation::{GetLastError, SetLastError, HWND, WIN32_ERROR},
    Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST},
    System::Threading::{AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId},
    UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId,
        IsHungAppWindow, LockSetForegroundWindow, SetForegroundWindow, GUITHREADINFO,
        GUI_INMENUMODE, GUI_POPUPMENUMODE, GUI_SYSTEMMENUMODE, LSFW_UNLOCK,
    },
};

/// How a raise got the foreground.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// `SetForegroundWindow` was enough: our process had the last input, or was the foreground process.
    Plain,
    /// It needed our thread to share the input state of the foreground thread for the call.
    Attached,
    /// It needed our thread to share the input state of the target's own thread (our window was in front).
    AttachedTarget,
    /// The foreground was refused to the end, so the window was only brought to the top of the z-order without being
    /// activated (`apps::focus::zorder`): it shows on its monitor, the keyboard stays where it was. Never set by
    /// `acquire`.
    Raised,
    /// Nothing worked: the keyboard will not reach the window.
    Failed,
}

/// `true` when the call has to be made from the foreground thread's input state: there is another thread in front.
pub(super) fn needs_attach(foreground_thread: u32, our_thread: u32) -> bool {
    foreground_thread != 0 && foreground_thread != our_thread
}

/// The threads a raise knows about, as the plan wants them. `0`: none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Threads {
    pub ours: u32,
    /// The thread of the foreground window.
    pub front: u32,
    /// `IsHungAppWindow` of the foreground window.
    pub front_hung: bool,
    /// The foreground window is a fullscreen app (`fullscreen::is_fullscreen_app`).
    pub front_fullscreen: bool,
    /// The thread of the window to raise.
    pub target: u32,
    pub target_hung: bool,
    /// The window to raise is a fullscreen app, or a minimised one whose restored frame covers its monitor
    /// (`fullscreen::is_fullscreen_target`).
    pub target_fullscreen: bool,
}

/// Whether bringing a window of monitor `target_monitor` to the top would cover the fullscreen app in front, which is on
/// monitor `front_monitor` (`HMONITOR`s as numbers; 0: unknown, never equal).
pub fn covers_fullscreen_front(
    front_fullscreen: bool,
    front_monitor: isize,
    target_monitor: isize,
) -> bool {
    front_fullscreen && front_monitor != 0 && front_monitor == target_monitor
}

/// Whose input state a refused raise joins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Join {
    /// The thread of the foreground window (another program's).
    Front(u32),
    /// The thread of the window to raise.
    Target(u32),
}

/// What a refused plain raise tries next, in order, none when the target is hung (the raise would wait on its thread).
/// Another program in front: its thread first, then the target's. Our own window (or none) in front: the target's thread.
/// A fullscreen app in front is never joined, whoever calls: the target's thread is all that is left, unless the target is
/// a fullscreen app itself (a kernel anti-cheat may read the attach as tampering): then nothing is joined.
pub fn attach_plan(t: &Threads) -> Vec<Join> {
    let mut plan = Vec::with_capacity(2);
    if t.target_hung {
        return plan;
    }
    // A hung foreground window never reads its input queue: attaching to its thread would stall ours with it.
    let front = needs_attach(t.front, t.ours) && !t.front_hung && !t.front_fullscreen;
    if front {
        plan.push(Join::Front(t.front));
    }
    if t.target != 0 && t.target != t.ours && t.target != t.front && !t.target_fullscreen {
        plan.push(Join::Target(t.target));
    }
    plan
}

/// The one injected key of a raise, offered by the Alt+Tab switcher only when the owner opted in (`switcher.in_fullscreen`):
/// a fullscreen app of another process in front refuses `SetForegroundWindow`, and one unassigned key (not Alt) sent just
/// before the second call is what lets Windows through. The game's anti-cheat sees it.
#[derive(Clone, Copy, Debug)]
pub struct MaskKey {
    /// Key pairs the session may still send; `0`: none.
    pub left: u8,
    /// Sends one pair; `true` when both events were taken.
    pub send: fn() -> bool,
}

/// One step of a refused plain raise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rung {
    /// One mask key, then the plain call again (never joins a thread).
    MaskKey,
    Attach(Join),
}

/// The steps after a refused plain call, in order: the mask key first (only with a pair left, and only when a fullscreen
/// app of another process is in front), then the attaches of [`attach_plan`]. The caller's one retry and the z-order
/// raise come after these (`apps::focus::zorder::after_first_raise`).
pub fn rungs(
    keys_left: u8,
    front_fullscreen: bool,
    front_ours: bool,
    attach: Vec<Join>,
) -> Vec<Rung> {
    let mut steps = Vec::with_capacity(attach.len() + 1);
    if keys_left > 0 && front_fullscreen && !front_ours {
        steps.push(Rung::MaskKey);
    }
    steps.extend(attach.into_iter().map(Rung::Attach));
    steps
}

/// A fullscreen app of another process is the foreground window (`fullscreen::is_fullscreen_app`).
pub fn foreground_other_fullscreen() -> bool {
    let front = Front::read();
    front.hwnd != 0 && !front.ours && crate::fullscreen::is_fullscreen_app(front.hwnd)
}

/// Who is in front.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Front {
    pub hwnd: isize,
    pub pid: u32,
    pub thread: u32,
    /// The window belongs to this process.
    pub ours: bool,
}

impl Front {
    fn read() -> Front {
        // SAFETY: plain calls; `pid` is a live local the call writes through.
        unsafe {
            let w = GetForegroundWindow();
            if w.0.is_null() {
                return Front::default();
            }
            let mut pid = 0u32;
            let thread = GetWindowThreadProcessId(w, Some(&mut pid));
            Front {
                hwnd: w.0 as isize,
                pid,
                thread,
                ours: pid == GetCurrentProcessId(),
            }
        }
    }

    fn describe(&self) -> String {
        if self.hwnd == 0 {
            "none".into()
        } else {
            format!(
                "{:#x} pid {} ({})",
                self.hwnd,
                self.pid,
                if self.ours { "ours" } else { "other" }
            )
        }
    }
}

/// The menu state of a thread (`GetGUIThreadInfo`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MenuMode {
    pub menu: bool,
    pub system_menu: bool,
    pub popup_menu: bool,
}

impl MenuMode {
    /// The state of `thread`; `None` when it cannot be read (0, a thread that is gone).
    fn read(thread: u32) -> Option<MenuMode> {
        if thread == 0 {
            return None;
        }
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `info` is a live local with its size set.
        unsafe { GetGUIThreadInfo(thread, &mut info) }.ok()?;
        let f = info.flags.0;
        Some(MenuMode {
            menu: f & GUI_INMENUMODE.0 != 0,
            system_menu: f & GUI_SYSTEMMENUMODE.0 != 0,
            popup_menu: f & GUI_POPUPMENUMODE.0 != 0,
        })
    }

    fn describe(m: Option<MenuMode>) -> String {
        match m {
            None => "unread".into(),
            Some(m) if !(m.menu || m.system_menu || m.popup_menu) => "none".into(),
            Some(m) => format!(
                "IN MENU MODE (menu {}, system {}, popup {})",
                m.menu, m.system_menu, m.popup_menu
            ),
        }
    }
}

/// How one attach attempt went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Taken,
    /// `AttachThreadInput` itself failed.
    NotAttached,
    /// Attached, and `SetForegroundWindow` was refused (the last error).
    Refused(u32),
}

/// What a raise did, for the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Raise {
    pub way: Way,
    /// The foreground before the first call.
    pub before: Front,
    /// The foreground before the first call is a shell surface that is closed (cloaked): a Start that Windows left as the
    /// foreground window.
    pub front_cloaked_shell: bool,
    /// The `LockSetForegroundWindow(LSFW_UNLOCK)` made before the plain call (a click only): `None` when it was not made,
    /// else `Err` with the error code of a refusal.
    pub unlock: Option<Result<(), u32>>,
    /// `GetLastError` after the plain call when it was refused, `None` when it worked.
    pub plain_error: Option<u32>,
    /// The menu state of the foreground thread when the plain call was refused (`None`: not read, or unreadable).
    pub menu: Option<MenuMode>,
    pub attempts: Vec<(Join, Outcome)>,
    /// The attach fallback was not allowed (the input that entitles us is no longer the last one).
    pub attach_denied: bool,
    /// The foreground was a fullscreen app when the plain call was refused: its thread was not joined.
    pub front_fullscreen: bool,
    /// The window to raise is a fullscreen app (or comes back as one): its thread was not joined.
    pub target_fullscreen: bool,
    /// Mask key pairs sent over the fullscreen app in front (0 or 1), and whether the foreground came after it.
    pub mask_keys: u8,
    pub after_mask: Option<bool>,
    /// The foreground after the last call.
    pub after: Front,
}

impl Raise {
    /// One short phrase for the session's log line.
    pub fn describe(&self) -> String {
        let plain = match self.plain_error {
            None => "plain ok".to_string(),
            Some(e) => format!(
                "plain refused (error {e}, foreground menu mode {})",
                MenuMode::describe(self.menu)
            ),
        };
        let mut s = format!("front before {}", self.before.describe());
        if self.front_cloaked_shell {
            s.push_str("; front is a closed shell window (cloaked)");
        }
        match self.unlock {
            None => {}
            Some(Ok(())) => s.push_str("; unlock: ok"),
            Some(Err(e)) => s.push_str(&format!("; unlock: refused({e})")),
        }
        s.push_str(&format!("; {plain}"));
        if self.attach_denied {
            s.push_str("; attach not allowed (other input since)");
        }
        if self.front_fullscreen {
            s.push_str("; front is a fullscreen app: its thread is not joined");
        }
        if self.target_fullscreen {
            s.push_str("; target is a fullscreen app: its thread is not joined");
        }
        if let Some(taken) = self.after_mask {
            s.push_str(&format!(
                "; mask key sent over the fullscreen app (its anti-cheat sees it); fg after mask: {}",
                if taken { "taken" } else { "refused" }
            ));
        }
        for (join, outcome) in &self.attempts {
            let what = match join {
                Join::Front(t) => format!("front thread {t}"),
                Join::Target(t) => format!("target thread {t}"),
            };
            s.push_str(&format!("; attach {what}: {outcome:?}"));
        }
        if self.plain_error.is_some() && self.attempts.is_empty() && !self.attach_denied {
            s.push_str("; no thread to attach to");
        }
        s.push_str(&format!("; front after {}", self.after.describe()));
        s
    }
}

fn is_foreground(h: HWND) -> bool {
    // SAFETY: a plain call.
    let front = unsafe { GetForegroundWindow() };
    front == h
}

/// `SetForegroundWindow`, then whether `h` is in front; the last error after a refusal.
fn set_foreground(h: HWND) -> (bool, u32) {
    // SAFETY: plain calls with a handle by value (ours, or another app's: a stale handle fails).
    let error = unsafe {
        SetLastError(WIN32_ERROR(0));
        let _ = SetForegroundWindow(h);
        GetLastError().0
    };
    (is_foreground(h), error)
}

fn hung(h: HWND) -> bool {
    // SAFETY: a plain call that does not wait on the window.
    !h.0.is_null() && unsafe { IsHungAppWindow(h) }.as_bool()
}

fn thread_of(h: HWND) -> u32 {
    if h.0.is_null() {
        return 0;
    }
    // SAFETY: a plain call.
    unsafe { GetWindowThreadProcessId(h, None) }
}

fn monitor_of(h: HWND) -> isize {
    // SAFETY: a plain call; a stale handle answers the nearest monitor.
    unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) }.0 as isize
}

/// One attached `SetForegroundWindow`: our thread joins `other` for the call and leaves it again, whatever the result.
/// `to_top`: `BringWindowToTop` first (not over a fullscreen app on the same monitor).
fn attached_set(h: HWND, other: u32, to_top: bool) -> Outcome {
    // SAFETY: plain calls; the attachment is undone before returning.
    unsafe {
        let ours = GetCurrentThreadId();
        if !AttachThreadInput(ours, other, true).as_bool() {
            return Outcome::NotAttached;
        }
        if to_top {
            let _ = BringWindowToTop(h);
        }
        let (taken, error) = set_foreground(h);
        let _ = AttachThreadInput(ours, other, false);
        if taken {
            Outcome::Taken
        } else {
            Outcome::Refused(error)
        }
    }
}

/// `LockSetForegroundWindow(LSFW_UNLOCK)`: enables calls to `SetForegroundWindow` again after a Start that closed left its
/// lock in place. The error code of a refusal in `Err`. Only ever called while handling a click of the user's.
fn unlock_foreground() -> Result<(), u32> {
    // SAFETY: a plain call with a constant. The code of the Win32 error is the low word of the HRESULT.
    unsafe { LockSetForegroundWindow(LSFW_UNLOCK) }.map_err(|e| (e.code().0 & 0xFFFF) as u32)
}

/// Makes `h` the foreground window, and says how. `attach`: the fallback may join another thread's input state.
pub(super) fn acquire(h: HWND, attach: bool) -> Raise {
    acquire_keyed(h, attach, None, false)
}

/// [`acquire`] with the switcher's one injected key (`key`): after a refused plain call, over a fullscreen app of another
/// process, one mask key is sent and the plain call is made once more, before any attach. Needs `attach` (the input that
/// entitles us is still the last one). `unlock`: `LSFW_UNLOCK` first, before the plain call (a dock click: we just
/// received the input; never the switcher's or the retry's).
pub(super) fn acquire_keyed(h: HWND, attach: bool, key: Option<MaskKey>, unlock: bool) -> Raise {
    let before = Front::read();
    let unlock = unlock.then(unlock_foreground);
    let (taken, error) = set_foreground(h);
    let mut raise = Raise {
        way: Way::Plain,
        before,
        front_cloaked_shell: crate::fullscreen::is_cloaked_surface(before.hwnd),
        unlock,
        plain_error: None,
        menu: None,
        attempts: Vec::new(),
        attach_denied: false,
        front_fullscreen: false,
        target_fullscreen: false,
        mask_keys: 0,
        after_mask: None,
        after: before,
    };
    if taken {
        raise.after = Front::read();
        return raise;
    }
    raise.way = Way::Failed;
    raise.plain_error = Some(error);
    raise.menu = MenuMode::read(before.thread);
    if !attach {
        raise.attach_denied = true;
    } else {
        // Read only now that the plain call was refused: a raise that works pays nothing for it.
        raise.front_fullscreen = !before.ours && crate::fullscreen::is_fullscreen_app(before.hwnd);
        raise.target_fullscreen = crate::fullscreen::is_fullscreen_target(h.0 as isize);
        run_rungs(h, key, &mut raise);
    }
    raise.after = Front::read();
    raise
}

/// The steps after the refused plain call ([`rungs`]), until one takes the foreground.
fn run_rungs(h: HWND, key: Option<MaskKey>, raise: &mut Raise) {
    let before = raise.before;
    // SAFETY: a plain call.
    let ours = unsafe { GetCurrentThreadId() };
    let plan = attach_plan(&Threads {
        ours,
        front: before.thread,
        front_hung: hung(HWND(before.hwnd as *mut _)),
        front_fullscreen: raise.front_fullscreen,
        target: thread_of(h),
        target_hung: hung(h),
        target_fullscreen: raise.target_fullscreen,
    });
    let to_top = !covers_fullscreen_front(
        raise.front_fullscreen,
        monitor_of(HWND(before.hwnd as *mut _)),
        monitor_of(h),
    );
    let keys_left = key.map_or(0, |k| k.left);
    for rung in rungs(keys_left, raise.front_fullscreen, before.ours, plan) {
        match rung {
            Rung::MaskKey => {
                let Some(key) = key else { continue };
                if !(key.send)() {
                    continue;
                }
                raise.mask_keys = 1;
                let (taken, _) = set_foreground(h);
                raise.after_mask = Some(taken);
                if taken {
                    raise.way = Way::Plain;
                    return;
                }
            }
            Rung::Attach(join) => {
                let other = match join {
                    Join::Front(t) | Join::Target(t) => t,
                };
                let outcome = attached_set(h, other, to_top);
                raise.attempts.push((join, outcome));
                if outcome == Outcome::Taken {
                    raise.way = match join {
                        Join::Front(_) => Way::Attached,
                        Join::Target(_) => Way::AttachedTarget,
                    };
                    return;
                }
            }
        }
    }
}

/// Brings `h`, a window of **another app** (a launched app's new window, a switcher target), to the front. As
/// `take_foreground` but without the keyboard focus, which only the window's own thread may set. `attach`: the fallback may
/// borrow another thread's input state; the caller passes `false` when the user has given input elsewhere since the click
/// that entitles us (Windows then flashes the taskbar button instead of pulling the app in front of what they type in).
pub fn raise_foreground(h: HWND, attach: bool) -> Raise {
    raise_foreground_keyed(h, attach, None, false)
}

/// [`raise_foreground`] for the Alt+Tab switcher's commit, which may send the one mask key over a fullscreen app
/// ([`MaskKey`]; `None` for every other caller: the dock click and the window list never inject), and for a click, which
/// asks for the `LSFW_UNLOCK` first (`unlock`; `apps::focus::Plan::unlock`).
pub fn raise_foreground_keyed(h: HWND, attach: bool, key: Option<MaskKey>, unlock: bool) -> Raise {
    let raise = acquire_keyed(h, attach, key, unlock);
    log::debug!(
        "app window {:#x} to the front: {:?} (attach allowed: {attach}): {}",
        h.0 as isize,
        raise.way,
        raise.describe()
    );
    raise
}

#[cfg(test)]
mod tests;
