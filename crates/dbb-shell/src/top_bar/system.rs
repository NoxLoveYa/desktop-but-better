//! What the top bar asks Windows to do on a click (docs/shell-design.md 6.4, owner decisions 5 and 8): open Start and
//! the notification centre, each with a synthetic key tap as the fallback. Only ever called from the user's own click.
//!
//! * Start: `PostMessageW(Shell_TrayWnd, WM_SYSCOMMAND, SC_TASKLIST, 0)` [U: whether it opens Start in Windows 11].
//!   When the post is refused, or when Start is not in front shortly after it, one tap of the Win key does it. The tap
//!   is skipped when Start was already open at the click (the post then closed it).
//! * Notification centre: `ms-actioncenter:` through `ShellExecuteW` [U]; Win+N when that fails.
//! * Power user menu (the dock's Start button, right click): Win+X as input, no API exists; nothing when it fails.

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::{
            Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYBD_EVENT_FLAGS, VIRTUAL_KEY, VK_LWIN},
            Shell::ShellExecuteW,
            WindowsAndMessaging::{FindWindowW, GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId, PostMessageW, SW_SHOWNORMAL, WM_SYSCOMMAND},
        },
    },
};

use crate::apps::identity;

/// `SC_TASKLIST`: explorer's "open the Start menu" system command.
const SC_TASKLIST: usize = 0xF130;
/// How long after the post Start gets to come to the front before the Win key tap [U: tune on a desktop run].
pub const START_CHECK_MS: u32 = 450;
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
}

/// A window of the Start menu host: the CoreWindow of `StartMenuExperienceHost.exe` (or `SearchHost.exe`, which hosts
/// Start in some builds).
pub fn is_start_host(class: &str, image: &str) -> bool {
    let image = image.rsplit(['\\', '/']).next().unwrap_or(image).to_ascii_lowercase();
    class == "Windows.UI.Core.CoreWindow" && (image == "startmenuexperiencehost.exe" || image == "searchhost.exe")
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
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        (class, identity::image_path(pid).unwrap_or_default())
    };
    is_start_host(&class, &image)
}

/// Opens Start for a click on the monogram.
pub fn open_start() -> StartOutcome {
    let was_open = start_is_front();
    // SAFETY: plain calls; a missing window or a refused post is an error value, not a fault.
    let posted = unsafe {
        FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null())
            .and_then(|tray| PostMessageW(Some(tray), WM_SYSCOMMAND, WPARAM(SC_TASKLIST), LPARAM(0)))
            .is_ok()
    };
    match (posted, was_open) {
        (true, false) => StartOutcome::Posted,
        (true, true) => StartOutcome::Toggled,
        (false, _) => {
            log::info!("SC_TASKLIST could not be posted: tapping the Win key");
            tap_win_key();
            StartOutcome::Tapped
        }
    }
}

/// The check after [`START_CHECK_MS`]: taps the Win key when the post did not bring Start up. Returns whether it did.
pub fn finish_start() -> bool {
    if start_is_front() {
        return false;
    }
    log::info!("Start did not open after SC_TASKLIST: tapping the Win key");
    tap_win_key();
    true
}

/// Opens the notification centre; returns `true` when it asked for it with `ms-actioncenter:`.
pub fn open_notification_centre() -> bool {
    // SAFETY: plain call with literals.
    let result = unsafe { ShellExecuteW(None, w!("open"), w!("ms-actioncenter:"), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    if launch_ok(result.0 as isize) {
        return true;
    }
    log::info!("ms-actioncenter: failed ({}): sending Win+N", result.0 as isize);
    send_keys(&[(VK_LWIN, false), (VIRTUAL_KEY(b'N' as u16), false), (VIRTUAL_KEY(b'N' as u16), true), (VK_LWIN, true)]);
    false
}

/// The keys of the "power user" menu: Win+X.
const WIN_X: [(VIRTUAL_KEY, bool); 4] = [(VK_LWIN, false), (VIRTUAL_KEY(b'X' as u16), false), (VIRTUAL_KEY(b'X' as u16), true), (VK_LWIN, true)];

/// Opens the "power user" menu, which the real taskbar's Start button opens on a right click. Windows has no API for it:
/// Win+X is sent as input, and only from the user's own right click on the dock's Start button. Whether the menu opened
/// is not checked; when it did not, nothing else happens.
pub fn open_power_menu() {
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
                ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, time: 0, dwExtraInfo: 0 },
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
        assert!(is_start_host("Windows.UI.Core.CoreWindow", "c:\\windows\\systemapps\\x\\SearchHost.exe"));
        assert!(!is_start_host("Windows.UI.Core.CoreWindow", "C:\\Windows\\System32\\ShellExperienceHost.exe"));
        assert!(!is_start_host("Notepad", "C:\\Windows\\SystemApps\\StartMenuExperienceHost.exe"));
        assert!(!is_start_host("Windows.UI.Core.CoreWindow", ""));
    }

    #[test]
    fn the_power_menu_keys_are_win_x_pressed_in_order_and_released_in_reverse() {
        let keys: Vec<(u16, bool)> = WIN_X.iter().map(|(k, up)| (k.0, *up)).collect();
        assert_eq!(keys, [(VK_LWIN.0, false), (u16::from(b'X'), false), (u16::from(b'X'), true), (VK_LWIN.0, true)]);
    }

    #[test]
    fn shell_execute_succeeds_above_32() {
        assert!(launch_ok(33) && launch_ok(4000));
        assert!(!launch_ok(32) && !launch_ok(31) && !launch_ok(2) && !launch_ok(0));
    }
}
