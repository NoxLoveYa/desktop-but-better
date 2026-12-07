//! Explorer's own tray window, the z-order of ours and the `TaskbarCreated` broadcast.

use std::collections::HashMap;
use std::sync::atomic::Ordering;

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Accessibility::{
    SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK, WINEVENTPROC,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowW, GetClassNameW, GetDesktopWindow, RegisterWindowMessageW,
    SendNotifyMessageW, SetTimer, SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE,
};

use dbb_win::tray::trace::Kind;

use super::forward::calls;
use super::refusals::{is_uipi_refusal, Refusals};
use super::settle;
use super::steps::{
    broadcast_target, check_when, needs_raise, raise_verdict, window_target, CheckWhen,
    RebroadcastGate, Verdict,
};
use super::{
    bump, guarded, hwnd_of, pid_of, raw, wide, with_state, CLASS, HOST_HWND, RAISE_ARMED,
    RAISE_DEBOUNCE_MS, REBROADCAST_AFTER_RESTART_MS, TIMER_RAISE, TIMER_RESTART,
};
// --- explorer, z-order ----------------------------------------------------------------------------------------------

/// Explorer's own `Shell_TrayWnd` (`dbb_taskbar`'s lookup: the one owned by the process of the shell window; while there is
/// no shell window, explorer restarting, the first whose process image is explorer's), never `skip` (ours).
pub fn find_explorer_tray(skip: isize) -> Option<(isize, u32)> {
    explorer_tray_not(dbb_taskbar::os::windows::explorer_primary_taskbar(), skip)
        .map(|h| (h, pid_of(h)))
}

/// `found` unless it is `skip`: our own window must never be taken for explorer's (it would forward every call to itself).
pub(super) fn explorer_tray_not(found: Option<isize>, skip: isize) -> Option<isize> {
    found.filter(|h| *h != skip)
}

/// What `FindWindow("Shell_TrayWnd")` returns now: the window an app that looks the taskbar up reaches first.
pub(super) fn first_tray() -> isize {
    let class = wide(CLASS);
    // SAFETY: `class` is NUL-terminated and outlives the call.
    unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) }
        .map(raw)
        .unwrap_or(0)
}

pub(super) fn raise_to_top(ours: isize) -> bool {
    bump(|c| &c.raises);
    // SAFETY: our own window; no activation, no move, no resize.
    unsafe {
        SetWindowPos(
            hwnd_of(ours),
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    }
    .is_ok()
}

/// The z-order check: raises the window when an app would find another `Shell_TrayWnd` first. Only a needed raise is
/// rate-limited, and not at all in the re-add window of a broadcast (`raise_verdict`). When the other window got above ours
/// *inside* that window, the apps that re-added their icons meanwhile reached explorer instead of us: the raise is followed
/// by one more broadcast (a few per start, `RebroadcastGate::retry`).
pub(super) fn raise_if_needed() {
    let first = first_tray();
    let Some((ours, now, in_settle, verdict)) = with_state(|s| {
        let now = s.start.elapsed().as_millis() as u64;
        let ours = s.ours;
        let in_settle = s.gate.in_settle(now);
        let verdict = raise_verdict(first, ours, in_settle, &mut s.limiter, now);
        (ours, now, in_settle, verdict)
    }) else {
        return;
    };
    match verdict {
        Verdict::Fine => {}
        Verdict::Throttled => {
            log::warn!(
                "tray host: explorer's taskbar keeps getting above ours; not raising again for a moment"
            );
        }
        Verdict::Raise => {
            // The program's name costs a process lookup: asked only when the line is written (the log macros do not
            // evaluate their arguments for a level that is off).
            if in_settle {
                // A handful per start at most: it names the program whose taskbar window got above ours.
                log::info!(
                    "tray host: {first:#x} ({}) was found before our window {ours:#x} in the re-add window: raising it",
                    super::forward::calls::who(pid_of(first))
                );
            } else {
                log::debug!(
                    "tray host: {first:#x} ({}) was found before our window {ours:#x}: raising it",
                    super::forward::calls::who(pid_of(first))
                );
            }
            raise_to_top(ours);
            if in_settle && with_state(|s| s.gate.retry(now)) == Some(true) {
                settle::broadcast(
                    "explorer's taskbar got above ours while the apps were re-adding their icons",
                    true,
                );
            }
        }
    }
}

// --- the z-order hooks ----------------------------------------------------------------------------------------------
//
// Our window can only fall below explorer's taskbar when something raises explorer's. Two hooks cover that and nothing
// else (a desktop-wide `EVENT_OBJECT_REORDER` woke this thread about 130 times a second at idle, for every process):
//
// * `EVENT_OBJECT_REORDER` for **explorer's process only** (`idProcess`): the taskbar raising itself (auto-hide, a
//   full-screen app closing, `TaskbarCreated`) is a `SetWindowPos` call from an explorer thread. Another program that
//   raises itself goes above both topmost windows and does not change their order.
// * `EVENT_SYSTEM_FOREGROUND`, desktop-wide: a click on the taskbar makes it the foreground window, which raises it
//   within the topmost band from the input path, not necessarily from an explorer thread. Foreground changes are a few per
//   user action and none at idle.
//
// The reorder hook follows explorer: it is made again for the new pid when explorer restarts (`follow_explorer`).

pub(super) const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
pub(super) const EVENT_OBJECT_REORDER: u32 = 0x8004;
pub(super) const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
pub(super) const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;

/// The process the reorder hook listens to: explorer's (`pid` of its taskbar window), `None` while there is none. `0` would
/// make `SetWinEventHook` listen to every process, the very thing this avoids.
pub(super) fn explorer_hook_pid(pid: u32) -> Option<u32> {
    (pid != 0).then_some(pid)
}

/// The reorder hook must be made again: explorer runs now (`now` is not 0) under another pid than the hooked one (`hooked`,
/// 0: none).
pub(super) fn needs_rehook(hooked: u32, now: u32) -> bool {
    now != 0 && now != hooked
}

/// Whether a hook call arms the z-order check: a reorder only when it is the desktop's own (its children's are not about
/// the top-level order); a foreground change always.
pub(super) fn arms_check(event: u32, on_desktop: bool) -> bool {
    match event {
        EVENT_OBJECT_REORDER => on_desktop,
        EVENT_SYSTEM_FOREGROUND => true,
        _ => false,
    }
}

fn set_hook(event: u32, proc: WINEVENTPROC, pid: u32) -> Option<HWINEVENTHOOK> {
    // SAFETY: a plain call; the callback is a plain function that only arms a timer. Out of context: it runs on this thread
    // between two messages. Our own process's windows are skipped.
    let hook = unsafe {
        SetWinEventHook(
            event,
            event,
            None,
            proc,
            pid,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };
    (!hook.is_invalid()).then_some(hook)
}

/// The reorder hook for explorer's process `pid` (`None`: no explorer to listen to, or the hook failed).
pub(super) fn reorder_hook(pid: u32) -> Option<HWINEVENTHOOK> {
    set_hook(
        EVENT_OBJECT_REORDER,
        Some(on_z_event),
        explorer_hook_pid(pid)?,
    )
}

/// The foreground hook (every process).
pub(super) fn foreground_hook() -> Option<HWINEVENTHOOK> {
    set_hook(EVENT_SYSTEM_FOREGROUND, Some(on_z_event), 0)
}

/// Explorer may run under a new pid (it restarted): the reorder hook listens to the new one. A hook that cannot be made keeps
/// the old one (harmless: it hears nothing).
fn follow_explorer() {
    let Some((ours, hooked)) = with_state(|s| s.real.then_some((s.ours, s.reorder_pid))).flatten()
    else {
        return;
    };
    let pid = find_explorer_tray(ours).map_or(0, |(_, p)| p);
    if !needs_rehook(hooked, pid) {
        return;
    }
    let Some(new) = reorder_hook(pid) else {
        log::warn!("tray host: no z-order hook for explorer's process {pid}");
        return;
    };
    let old = with_state(|s| {
        s.reorder_pid = pid;
        s.reorder_hook.replace(new)
    })
    .flatten();
    if let Some(old) = old {
        // SAFETY: the hook came from `SetWinEventHook` on this thread and is not used again.
        let _ = unsafe { UnhookWinEvent(old) };
    }
    log::debug!("tray host: z-order hook now listens to explorer's process {pid}");
}

/// A z-order event: one timer checks the order shortly after the first of a burst. Every call is a wake-up of the thread: it
/// is counted (`Counters::reorder_events` and `foreground_events`, `DBB_TRACE`'s `tray-reorder` and `tray-foreground`).
unsafe extern "system" fn on_z_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    guarded("the z-order hook", (), || z_event(event, hwnd));
}

fn z_event(event: u32, hwnd: HWND) {
    if event == EVENT_SYSTEM_FOREGROUND {
        bump(|c| &c.foreground_events);
        crate::trace::count("tray-foreground", 0);
    } else {
        bump(|c| &c.reorder_events);
        crate::trace::count("tray-reorder", 0);
    }
    // SAFETY: a plain call.
    let on_desktop = hwnd == unsafe { GetDesktopWindow() };
    if !arms_check(event, on_desktop) {
        return;
    }
    if event == EVENT_OBJECT_REORDER {
        bump(|c| &c.reorder_desktop);
    }
    let ours = HOST_HWND.load(Ordering::Acquire);
    if ours == 0 {
        return;
    }
    // In the re-add window of a broadcast an app's `NIM_ADD` lands on whichever taskbar `FindWindow` finds first, so the
    // check is made now, in this call (the hook runs on the host's thread between two messages), not after the debounce.
    // The timer below stays as the backstop (a state that is borrowed answers nothing here).
    let now = with_state(|s| s.gate.in_settle(s.start.elapsed().as_millis() as u64));
    if check_when(now.unwrap_or(false)) == CheckWhen::Now {
        raise_if_needed();
    }
    if !RAISE_ARMED.swap(true, Ordering::AcqRel) {
        // SAFETY: a one-shot timer on our own window (this thread), killed when it fires.
        unsafe { SetTimer(Some(hwnd_of(ours)), TIMER_RAISE, RAISE_DEBOUNCE_MS, None) };
    }
}

// --- the broadcast --------------------------------------------------------------------------------------------------

pub(super) fn taskbar_created() -> u32 {
    // SAFETY: the name is a NUL-terminated literal.
    unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
}

/// What one `TaskbarCreated` broadcast did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Posted {
    /// Windows that were sent the message (each once).
    pub windows: u32,
    /// Raises of our window made between two posts because explorer's was found first.
    pub raises: u32,
    /// Windows that refused it with `ERROR_ACCESS_DENIED` (UIPI: a process of a higher integrity level that did not open the
    /// message with `ChangeWindowMessageFilterEx`).
    pub refused: Refusals,
}

impl Posted {
    /// What the broadcast line adds about the windows that refused: empty when none did.
    pub fn refusal_text(&self) -> String {
        if self.refused.is_empty() {
            String::new()
        } else {
            format!("; {}", self.refused.describe(super::forward::calls::who))
        }
    }
}

/// Sends `TaskbarCreated` once to every top-level window except those of the processes in `skip` and **explorer's taskbar
/// windows** ([`taskbar_class`]), with `SendNotifyMessageW`: to a window of another thread it returns at once like a post,
/// but the message is a *sent* one, which `GetMessage` and `PeekMessage` dispatch whatever filter the app's loop uses, before
/// its posted messages; and it reports a refusal of UIPI (`ERROR_ACCESS_DENIED`), which a post left unseen
/// ([`Posted::refused`]). Explorer's taskbar answering the message by taking the top of the z-order put it above ours right
/// after every broadcast, so the apps' re-adds went to it; explorer's other windows (the ones that add the shell's own
/// icons) are told. Not `HWND_BROADCAST`. `ours` (0: none, the last broadcast after our window is gone): before each post the
/// lookup is checked and our window raised when another taskbar is first. `retry`: a repeat of a broadcast, which leaves out
/// the processes that own an icon we hold ([`window_target`]). `None` when the message is not registered or the enumeration
/// failed.
pub fn broadcast_taskbar_created(skip: &[u32], ours: isize, retry: bool) -> Option<Posted> {
    let msg = taskbar_created();
    if msg == 0 {
        return None;
    }
    let mut args = PostArgs {
        msg,
        skip: skip.to_vec(),
        ours,
        retry,
        held: HashMap::new(),
        posted: Posted::default(),
    };
    // SAFETY: `args` outlives the call, which is synchronous; the callback is the only user of it meanwhile.
    unsafe { EnumWindows(Some(post_to), LPARAM(&mut args as *mut PostArgs as isize)) }
        .is_ok()
        .then_some(args.posted)
}

struct PostArgs {
    msg: u32,
    skip: Vec<u32>,
    ours: isize,
    retry: bool,
    /// Per process: does it own an icon we hold (asked once).
    held: HashMap<u32, bool>,
    posted: Posted,
}

fn class_of(h: HWND) -> String {
    let mut class = [0u16; 64];
    // SAFETY: `class` is a live buffer; any handle value is accepted.
    let n = unsafe { GetClassNameW(h, &mut class) };
    String::from_utf16_lossy(&class[..n.max(0) as usize])
}

/// One window of the enumeration: posted the message when [`window_target`] says so, after the check of the z-order.
unsafe extern "system" fn post_to(h: HWND, lp: LPARAM) -> BOOL {
    // SAFETY: `lp` is the address of the `PostArgs` the caller keeps alive during the synchronous enumeration; only this
    // callback touches it meanwhile.
    let args = unsafe { &mut *(lp.0 as *mut PostArgs) };
    let pid = pid_of(raw(h));
    // A process that is skipped is not asked about (nor is its class read).
    if !broadcast_target(pid, &args.skip) {
        return BOOL(1);
    }
    let held = args.retry
        && *args
            .held
            .entry(pid)
            .or_insert_with(|| crate::tray::holds_pid(pid));
    if !window_target(pid, &class_of(h), &args.skip, held) {
        return BOOL(1);
    }
    if args.ours != 0 && needs_raise(first_tray(), args.ours) {
        raise_to_top(args.ours);
        args.posted.raises += 1;
    }
    // SAFETY: a notify message of a registered id to a top-level window of another process (this one is in `skip`); a
    // window that went away fails harmlessly.
    match unsafe { SendNotifyMessageW(h, args.msg, WPARAM(0), LPARAM(0)) } {
        Ok(()) => args.posted.windows += 1,
        Err(e) if is_uipi_refusal(e.code()) => {
            args.posted.refused.note(pid);
            bump(|c| &c.uipi_refused);
        }
        Err(_) => {}
    }
    BOOL(1)
}

/// Whether a `TaskbarCreated` is explorer's: its taskbar window (`found`, `None`: there is none) is not the one the last start
/// or restart saw (`seen`, window and process; `(0, 0)`: none). Any program can send the message (apps that lost their tray,
/// ones that answer it with their own); only a new explorer taskbar window means a restart. No window: nothing to follow.
pub(super) fn is_restart(seen: (isize, u32), found: Option<(isize, u32)>) -> bool {
    found.is_some_and(|f| f != seen)
}

/// `TaskbarCreated` reached our window. Only when explorer's taskbar is a new one (`is_restart`, against the window the host
/// saw at its start or at the last restart: not the cache of `forward`, which a call may have refreshed already) it is a
/// restart: its new taskbar may be above ours, so ours goes up at once; explorer's window is looked up again; and one timer
/// later the window is raised again and the other programs are told once more (apps first re-added their icons to explorer's
/// new taskbar). Another program's `TaskbarCreated` changes nothing.
pub(super) fn on_taskbar_created(h: HWND) -> LRESULT {
    let Some((real, ours, seen)) = with_state(|s| (s.real, s.ours, s.seen_explorer)) else {
        return LRESULT(0);
    };
    // An isolated host (tests) has no explorer to compare with: every message counts, as there is nothing else to do.
    let found = real.then(|| find_explorer_tray(ours)).flatten();
    if real && !is_restart(seen, found) {
        if calls::allowed(0, Kind::Chatter) {
            log::info!(
                "tray host: TaskbarCreated from another program; explorer's taskbar window is still {:#x}, not a restart",
                seen.0
            );
        }
        return LRESULT(0);
    }
    bump(|c| &c.restarts);
    let allowed = with_state(|s| {
        // Every app adds its icon to the new explorer by itself: the saved ones are not put back (a pass that runs stops; what it did not
        // decide stays in the file for the next start).
        s.restore = None;
        s.restore_pass = None;
        s.explorer = found.map_or(0, |(hwnd, _)| hwnd);
        s.seen_explorer = found.unwrap_or((0, 0));
        s.limiter.allow(s.start.elapsed().as_millis() as u64)
    })
    .unwrap_or(false);
    if real {
        // The new explorer has its own pid: the reorder hook listens to it from now on, and the observer's hook (which died with
        // the old tray thread) goes on the new one, well before the apps are told again.
        follow_explorer();
        super::observe::follow();
        if calls::allowed(0, Kind::Structural) {
            log::info!(
                "tray host: explorer restarted (TaskbarCreated, taskbar window now {:#x}): raising the window, telling the apps again in {REBROADCAST_AFTER_RESTART_MS} ms",
                found.map_or(0, |(hwnd, _)| hwnd)
            );
        }
        // Through the same limiter as every raise: a program that sends `TaskbarCreated` in a loop cannot make us raise in one.
        if allowed {
            raise_to_top(raw(h));
        } else {
            log::warn!(
                "tray host: too many raises just now; the window is not raised for this TaskbarCreated"
            );
        }
        // SAFETY: a one-shot timer on our own window; a second `TaskbarCreated` in the meantime moves it.
        unsafe { SetTimer(Some(h), TIMER_RESTART, REBROADCAST_AFTER_RESTART_MS, None) };
    }
    LRESULT(0)
}

/// The timer after a restart: tell the apps again (at most once per [`RebroadcastGate::MIN_GAP_MS`]); the window is put above
/// explorer's before the message goes out, and the re-add window is watched like the first one (`settle::broadcast`).
pub(super) fn on_restart_timer() {
    // Explorer's window may not have existed yet at `TaskbarCreated`: look again (no-op when the hook already follows it).
    follow_explorer();
    super::observe::follow();
    let Some(allowed) = with_state(|s| s.gate.allow(s.start.elapsed().as_millis() as u64)) else {
        return;
    };
    if allowed {
        settle::broadcast("after the restart", false);
    } else {
        log::warn!(
            "tray host: TaskbarCreated came again within {} ms; not telling the apps again",
            RebroadcastGate::MIN_GAP_MS
        );
    }
}
