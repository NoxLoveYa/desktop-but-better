//! What the top bar asks Windows to do on a click (docs/shell-design.md 6.4, owner decisions 5 and 8): open Start and
//! the notification centre, each with a synthetic key tap as the fallback. Only ever called from the user's own click.
//!
//! * Start: `PostMessageW(Shell_TrayWnd, WM_SYSCOMMAND, SC_TASKLIST, 0)` [U: whether it opens Start in Windows 11].
//!   When the post is refused, or when Start is not in front shortly after it, one tap of the Win key does it. The tap
//!   is skipped when Start was already open at the click (the post then closed it), when the foreground window changed
//!   since the click (the user moved on), when another click came first, and when Shift/Ctrl/Alt/Win is held.
//! * Notification centre: `ms-actioncenter:` through `ShellExecuteW` [U]; Win+N when that fails.
//! * Power user menu (the dock's Start button, right click): Win+X as input, no API exists; nothing when it fails.

use std::sync::Mutex;

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, POINT, WPARAM},
        Graphics::Gdi::{MonitorFromPoint, MonitorFromWindow, MONITOR_DEFAULTTONULL},
        UI::{
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
                KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU,
                VK_RWIN, VK_SHIFT,
            },
            Shell::ShellExecuteW,
            WindowsAndMessaging::{
                FindWindowExW, GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId,
                PostMessageW, SW_SHOWNORMAL, WM_SYSCOMMAND,
            },
        },
    },
};

use crate::apps::identity;
use crate::bar::Rect;

/// `SC_TASKLIST`: explorer's "open the Start menu" system command.
const SC_TASKLIST: usize = 0xF130;
/// How long after the post Start gets to come to the front before the Win key tap [U: tune on a desktop run].
pub const START_CHECK_MS: u32 = 450;
/// The window class of Start's host window.
const START_CLASS: &str = "Windows.UI.Core.CoreWindow";
/// `ShellExecuteW` returns a value above this on success.
const SHELL_EXECUTE_OK: isize = 32;

/// What a click on the monogram did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartOutcome {
    /// The post went out; check [`start_is_front`] after [`START_CHECK_MS`] and tap the Win key if it is not.
    Posted,
    /// Start was already open at the click: the post closed it, nothing to check.
    Toggled,
    /// The post was refused and the Win key was tapped.
    Tapped,
    /// The post was refused and a modifier key was held: no synthetic input, nothing happened.
    Skipped,
}

/// A window of the Start menu host: the CoreWindow of `StartMenuExperienceHost.exe` (or `SearchHost.exe`, which hosts
/// Start in some builds).
pub fn is_start_host(class: &str, image: &str) -> bool {
    let image = image
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(image)
        .to_ascii_lowercase();
    class == START_CLASS && (image == "startmenuexperiencehost.exe" || image == "searchhost.exe")
}

/// `ShellExecuteW` result to success.
pub fn launch_ok(result: isize) -> bool {
    result > SHELL_EXECUTE_OK
}

/// Whether the foreground window is Start.
pub fn start_is_front() -> bool {
    // SAFETY: plain calls; `buf` is a live local slice the class call writes into.
    let (class, image) = unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        let mut buf = [0u16; 128];
        let n = GetClassNameW(fg, &mut buf);
        let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        // Read at every foreground event by the dock: the image is looked up only for the one class Start has.
        if class != START_CLASS {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        (class, identity::image_path(pid).unwrap_or_default())
    };
    is_start_host(&class, &image)
}

/// The foreground window the click found, while a check after [`START_CHECK_MS`] is pending; `None` when no check is
/// pending (the post toggled Start, no post went out, a newer click or the power menu took over, or a modifier key was
/// held at the click). Only the UI thread touches it; a `Mutex` because a `static` needs one.
static PENDING: Mutex<Option<isize>> = Mutex::new(None);

fn pending() -> std::sync::MutexGuard<'static, Option<isize>> {
    PENDING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Drops the pending check: the user's click did something else since (or Start is toggled by this one).
pub fn cancel_start() {
    *pending() = None;
}

/// Whether the check taps the Win key: only when a check is pending for a click that posted (`pending`: the foreground
/// window at that click), Start is not in front, and the foreground is still the window of the click. A foreground that
/// changed means the user moved on (Esc, another app, a menu), so a tap would open Start or close their menu for nothing.
pub fn tap_needed(pending: Option<isize>, start_in_front: bool, foreground_now: isize) -> bool {
    pending.is_some_and(|at_click| !start_in_front && at_click == foreground_now)
}

/// A virtual-key state of `GetAsyncKeyState` says the key is down (the high bit, so a negative value).
fn is_down(state: i16) -> bool {
    state < 0
}

/// Shift, Ctrl, Alt or a Win key is held: a synthetic Win key tap or Win+X would combine with it.
fn modifier_held() -> bool {
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
        .into_iter()
        .any(|vk| {
            // SAFETY: a plain call with a key code by value.
            is_down(unsafe { GetAsyncKeyState(i32::from(vk.0)) })
        })
}

fn foreground() -> isize {
    // SAFETY: a plain call.
    unsafe { GetForegroundWindow() }.0 as isize
}

/// The window to post `SC_TASKLIST` to: the `Shell_SecondaryTrayWnd` on `monitor`'s monitor when there is one, else the
/// primary taskbar [U: with explorer's taskbar hidden by the guard, the secondary window may be gone or may still route
/// Start to the primary monitor].
fn tray_for(monitor: Option<Rect>) -> Option<HWND> {
    // SAFETY: plain calls with handles by value; a missing window is an error value or a null handle.
    unsafe {
        if let Some(m) = monitor {
            let target = MonitorFromPoint(
                POINT {
                    x: (m.left + m.right) / 2,
                    y: (m.top + m.bottom) / 2,
                },
                MONITOR_DEFAULTTONULL,
            );
            let mut after = None;
            while let Ok(tray) =
                FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), PCWSTR::null())
            {
                if !target.is_invalid() && MonitorFromWindow(tray, MONITOR_DEFAULTTONULL) == target
                {
                    return Some(tray);
                }
                after = Some(tray);
            }
        }
    }
    // Not `FindWindowW`: it returns the topmost window of the class, which is ours when the tray host runs (S3).
    dbb_taskbar::os::windows::explorer_primary_taskbar().map(|h| HWND(h as *mut std::ffi::c_void))
}

/// Opens Start for a click on the monogram or on a dock whose monitor is `monitor` (`None`: the primary taskbar). The post goes to that
/// monitor's secondary taskbar window when explorer has one. A check of the foreground is pending only when the post went
/// out and Start was not already open; any older pending check is dropped first.
pub fn open_start_on(monitor: Option<Rect>) -> StartOutcome {
    cancel_start();
    let was_open = start_is_front();
    let fg = foreground();
    // SAFETY: plain calls; a missing window or a refused post is an error value, not a fault.
    let posted = unsafe {
        tray_for(monitor).is_some_and(|tray| {
            PostMessageW(Some(tray), WM_SYSCOMMAND, WPARAM(SC_TASKLIST), LPARAM(0)).is_ok()
        })
    };
    let keys_free = !modifier_held();
    if !keys_free {
        log::debug!("a modifier key is held at the Start click: no synthetic Win key");
    }
    match (posted, was_open) {
        (true, false) => {
            if keys_free {
                *pending() = Some(fg);
            }
            StartOutcome::Posted
        }
        (true, true) => StartOutcome::Toggled,
        (false, _) if keys_free => {
            log::info!("SC_TASKLIST could not be posted: tapping the Win key");
            tap_win_key();
            StartOutcome::Tapped
        }
        (false, _) => StartOutcome::Skipped,
    }
}

/// Closes the open Start menu for a menu of ours: the same `SC_TASKLIST` post as [`open_start_on`], which toggles (the
/// caller saw Start in front). No pending check, no synthetic key. `false` when the post was refused (the menu then opens
/// at once, behind Start, as before).
pub fn close_start_on(monitor: Option<Rect>) -> bool {
    cancel_start();
    // SAFETY: plain calls; a missing window or a refused post is an error value, not a fault.
    unsafe {
        tray_for(monitor).is_some_and(|tray| {
            PostMessageW(Some(tray), WM_SYSCOMMAND, WPARAM(SC_TASKLIST), LPARAM(0)).is_ok()
        })
    }
}

/// The check after [`START_CHECK_MS`]: taps the Win key when the post did not bring Start up and the user has not moved
/// on ([`tap_needed`]). Returns whether it did.
pub fn finish_start() -> bool {
    let pending = pending().take();
    if !tap_needed(pending, start_is_front(), foreground()) {
        return false;
    }
    if modifier_held() {
        log::debug!("a modifier key is held: no synthetic Win key after SC_TASKLIST");
        return false;
    }
    log::info!("Start did not open after SC_TASKLIST: tapping the Win key");
    tap_win_key();
    true
}

/// Opens the notification centre; returns `true` when it asked for it with `ms-actioncenter:`.
pub fn open_notification_centre() -> bool {
    // SAFETY: plain call with literals.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("ms-actioncenter:"),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if launch_ok(result.0 as isize) {
        return true;
    }
    log::info!(
        "ms-actioncenter: failed ({}): sending Win+N",
        result.0 as isize
    );
    send_keys(&[
        (VK_LWIN, false),
        (VIRTUAL_KEY(b'N' as u16), false),
        (VIRTUAL_KEY(b'N' as u16), true),
        (VK_LWIN, true),
    ]);
    false
}

/// The keys of the "power user" menu: Win+X.
const WIN_X: [(VIRTUAL_KEY, bool); 4] = [
    (VK_LWIN, false),
    (VIRTUAL_KEY(b'X' as u16), false),
    (VIRTUAL_KEY(b'X' as u16), true),
    (VK_LWIN, true),
];

/// Opens the "power user" menu, which the real taskbar's Start button opens on a right click. Windows has no API for it:
/// Win+X is sent as input, and only from the user's own right click on the dock's Start button. Whether the menu opened
/// is not checked; when it did not, nothing else happens.
pub fn open_power_menu() {
    cancel_start();
    if modifier_held() {
        log::debug!("a modifier key is held at the Start right click: no Win+X");
        return;
    }
    log::debug!("Start right click: sending Win+X");
    send_keys(&WIN_X);
}

fn tap_win_key() {
    send_keys(&[(VK_LWIN, false), (VK_LWIN, true)]);
}

/// Sends key events, `(key, up)`, as one batch.
fn send_keys(keys: &[(VIRTUAL_KEY, bool)]) {
    let inputs: Vec<INPUT> = keys
        .iter()
        .map(|&(vk, up)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: if up {
                        KEYEVENTF_KEYUP
                    } else {
                        KEYBD_EVENT_FLAGS(0)
                    },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        })
        .collect();
    // SAFETY: `inputs` is a live slice of fully initialised `INPUT`s and the size passed is that of one.
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        log::warn!("SendInput sent {sent} of {} key events", inputs.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_is_the_core_window_of_its_host_process() {
        assert!(is_start_host("Windows.UI.Core.CoreWindow", "C:\\Windows\\SystemApps\\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\\StartMenuExperienceHost.exe"));
        assert!(is_start_host(
            "Windows.UI.Core.CoreWindow",
            "c:\\windows\\systemapps\\x\\SearchHost.exe"
        ));
        assert!(!is_start_host(
            "Windows.UI.Core.CoreWindow",
            "C:\\Windows\\System32\\ShellExperienceHost.exe"
        ));
        assert!(!is_start_host(
            "Notepad",
            "C:\\Windows\\SystemApps\\StartMenuExperienceHost.exe"
        ));
        assert!(!is_start_host("Windows.UI.Core.CoreWindow", ""));
    }

    #[test]
    fn the_power_menu_keys_are_win_x_pressed_in_order_and_released_in_reverse() {
        let keys: Vec<(u16, bool)> = WIN_X.iter().map(|(k, up)| (k.0, *up)).collect();
        assert_eq!(
            keys,
            [
                (VK_LWIN.0, false),
                (u16::from(b'X'), false),
                (u16::from(b'X'), true),
                (VK_LWIN.0, true)
            ]
        );
    }

    #[test]
    fn the_check_taps_only_when_start_is_missing_and_the_user_has_not_moved_on() {
        // Post went out, nothing changed, Start is not up: tap.
        assert!(tap_needed(Some(7), false, 7));
        // Start came up (or toggled open by the post): no tap.
        assert!(!tap_needed(Some(7), true, 7));
        // The foreground changed since the click (Esc, another app, a menu): the user moved on.
        assert!(!tap_needed(Some(7), false, 8));
        assert!(!tap_needed(Some(7), false, 0));
    }

    #[test]
    fn no_pending_check_means_no_tap() {
        // Start was already open at the click (the post toggled it), a right click, a newer click or a modifier key
        // cancelled the check: `pending` is `None`.
        assert!(!tap_needed(None, false, 7));
        assert!(!tap_needed(None, false, 0));
        // No window in front at the click and still none: that is "unchanged", so a pending check taps.
        assert!(tap_needed(Some(0), false, 0));
    }

    #[test]
    fn cancel_start_drops_the_pending_check_and_finish_takes_it_once() {
        *pending() = Some(5);
        cancel_start();
        assert_eq!(*pending(), None);
        *pending() = Some(5);
        assert_eq!(pending().take(), Some(5));
        assert_eq!(
            pending().take(),
            None,
            "a second timer tick has nothing to check"
        );
    }

    #[test]
    fn a_key_is_down_when_the_high_bit_of_its_state_is_set() {
        assert!(is_down(i16::MIN));
        assert!(is_down(-32767));
        assert!(!is_down(0));
        assert!(!is_down(1), "only the 'pressed since the last call' bit");
    }

    #[test]
    fn shell_execute_succeeds_above_32() {
        assert!(launch_ok(33) && launch_ok(4000));
        assert!(!launch_ok(32) && !launch_ok(31) && !launch_ok(2) && !launch_ok(0));
    }
}
