//! The calls behind the hot corner actions (`docs/dock-extras.md` 6.5). Each one is a single documented call and returns
//! `Err(text)` when it failed; `corners::actions` decides which calls run and what a failure means. Nothing here waits
//! on another app except `ShellExecuteExW` and `ToggleDesktop`, which run on the worker thread of `corners::actions`
//! with the apartment of [`super::exec::Apartment`].

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{LPARAM, WPARAM},
        System::{
            Com::{CoCreateInstance, CLSCTX_ALL},
            Registry::{
                RegGetValueW, HKEY, HKEY_CURRENT_USER, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
            },
        },
        UI::{
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
                KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU,
                VK_RWIN, VK_SHIFT, VK_TAB,
            },
            Shell::{
                IShellDispatch4, Shell, ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC,
                SHELLEXECUTEINFOW,
            },
            WindowsAndMessaging::{
                PostMessageW, SystemParametersInfoW, SPI_GETSCREENSAVEACTIVE, SW_SHOWNORMAL,
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WM_SYSCOMMAND,
            },
        },
    },
};

use dbb_launcher::winkey::SYNTH_TAG;
use dbb_win::session::{self, PowerAction};

use crate::bar::Rect;

/// `SC_SCREENSAVE`: "execute the screen saver application".
const SC_SCREENSAVE: usize = 0xF140;
/// Task View's shell folder, as `ShellExecuteExW` takes it.
const TASK_VIEW: &str = "shell:::{3080F90E-D7AD-11D9-BD98-0000947B0257}";
/// The notification centre's URI.
const ACTION_CENTER: &str = "ms-actioncenter:";

/// Runs `f` on a short-lived thread of its own with an STA, for the calls that may take a while (`ShellExecuteExW`, the
/// shell automation object): the UI thread never waits on the shell.
pub(crate) fn spawn_with_apartment(f: impl FnOnce() + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("dbb-corner-action".into())
        .spawn(move || {
            let _apartment = super::exec::Apartment::enter();
            f();
        });
    if let Err(e) = spawned {
        log::warn!("hot corner action: cannot start the worker thread: {e}");
    }
}

/// Our launcher, opened on the monitor `monitor` (the same toggle as the Windows glyph). Only a post.
pub(crate) fn launcher_start(monitor: Rect) -> Result<(), String> {
    if crate::msgs::post_launcher_start(Some(monitor)) {
        Ok(())
    } else {
        Err("the launcher message could not be posted".into())
    }
}

/// Windows' Start on `monitor`: the `SC_TASKLIST` post of the top bar, without its Win key tap.
pub(crate) fn windows_start(monitor: Rect) -> Result<(), String> {
    if crate::top_bar::close_start(Some(monitor)) {
        Ok(())
    } else {
        Err("SC_TASKLIST could not be posted".into())
    }
}

/// Task View through its shell folder. Needs an apartment on the calling thread.
pub(crate) fn task_view() -> Result<(), String> {
    shell_open(TASK_VIEW)
}

/// The notification centre through `ms-actioncenter:`. Needs an apartment on the calling thread.
pub(crate) fn action_center() -> Result<(), String> {
    shell_open(ACTION_CENTER)
}

/// Show the desktop, or bring the windows back (`IShellDispatch4::ToggleDesktop`). Needs an STA on the calling thread.
pub(crate) fn toggle_desktop() -> Result<(), String> {
    // SAFETY: `Shell` is the shell's automation object; the interface is released when `dispatch` drops.
    let dispatch: IShellDispatch4 = unsafe { CoCreateInstance(&Shell, None, CLSCTX_ALL) }
        .map_err(|e| format!("Shell object: {e}"))?;
    // SAFETY: a plain call on a live interface.
    unsafe { dispatch.ToggleDesktop() }.map_err(|e| format!("ToggleDesktop: {e}"))
}

/// Locks the session, as the launcher's power row does.
pub(crate) fn lock() -> Result<(), String> {
    session::perform(PowerAction::Lock).map_err(|e| format!("{e:?}"))
}

/// Starts the screensaver: `WM_SYSCOMMAND` / `SC_SCREENSAVE` to the app window, whose procedure hands it to
/// `DefWindowProcW`.
pub(crate) fn post_screensaver() -> Result<(), String> {
    let app = crate::msgs::app_hwnd();
    if app == 0 {
        return Err("no app window".into());
    }
    let hwnd = windows::Win32::Foundation::HWND(app as *mut _);
    // SAFETY: `PostMessageW` takes any window handle and fails for a dead one.
    unsafe { PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(SC_SCREENSAVE), LPARAM(0)) }
        .map_err(|e| format!("PostMessageW: {e}"))
}

/// The two values the "screensaver configured" check reads: `SPI_GETSCREENSAVEACTIVE` and `SCRNSAVE.EXE` under
/// `HKCU\Control Panel\Desktop`.
pub(crate) fn screensaver_state() -> (bool, Option<String>) {
    let mut active = 0u32;
    // SAFETY: `SPI_GETSCREENSAVEACTIVE` writes one `BOOL` through `pvParam`.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETSCREENSAVEACTIVE,
            0,
            Some((&mut active as *mut u32).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    let exe = reg_string(
        HKEY_CURRENT_USER,
        w!("Control Panel\\Desktop"),
        w!("SCRNSAVE.EXE"),
    );
    (read.is_ok() && active != 0, exe)
}

/// Win+Tab as input: the fallback of Task View (decision D3). Skipped while a modifier key is held.
pub(crate) fn win_tab() -> Result<(), String> {
    win_combo(VK_TAB)
}

/// Win+N as input: the fallback of the notification centre (decision D3). Skipped while a modifier key is held.
pub(crate) fn win_n() -> Result<(), String> {
    win_combo(VIRTUAL_KEY(b'N' as u16))
}

fn win_combo(key: VIRTUAL_KEY) -> Result<(), String> {
    if modifier_held() {
        return Err("a modifier key is held".into());
    }
    send_keys(&[(VK_LWIN, false), (key, false), (key, true), (VK_LWIN, true)])
}

fn modifier_held() -> bool {
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
        .into_iter()
        .any(|vk| {
            // SAFETY: a plain call with a key code by value.
            (unsafe { GetAsyncKeyState(i32::from(vk.0)) } as u16 & 0x8000) != 0
        })
}

/// One batch of key events `(key, up)`, tagged [`SYNTH_TAG`] so the hook's Win key machine takes them for ours.
fn send_keys(keys: &[(VIRTUAL_KEY, bool)]) -> Result<(), String> {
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
                    dwExtraInfo: SYNTH_TAG,
                },
            },
        })
        .collect();
    // SAFETY: `inputs` is a live slice of fully initialised `INPUT`s and the size passed is that of one.
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) } as usize;
    if sent == inputs.len() {
        Ok(())
    } else {
        Err(format!(
            "SendInput sent {sent} of {} key events",
            inputs.len()
        ))
    }
}

fn shell_open(target: &str) -> Result<(), String> {
    let file: Vec<u16> = target.encode_utf16().chain(Some(0)).collect();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // NOASYNC: the worker thread ends right after the call, so the shell must not hand the work to another thread.
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: `info` and the string it points at live across the call; the shell does not keep them.
    unsafe { ShellExecuteExW(&mut info) }.map_err(|e| format!("ShellExecuteExW({target}): {e}"))
}

/// A string value (`REG_SZ`, or `REG_EXPAND_SZ` expanded by the API); `None` when missing or empty.
fn reg_string(root: HKEY, key: PCWSTR, name: PCWSTR) -> Option<String> {
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
    let mut bytes = 0u32;
    // SAFETY: the first call only asks for the size; the strings are static.
    let r = unsafe { RegGetValueW(root, key, name, flags, None, None, Some(&mut bytes)) };
    if r.is_err() || bytes < 2 {
        return None;
    }
    let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: `buf` holds `len` bytes; the strings are static.
    let r = unsafe {
        RegGetValueW(
            root,
            key,
            name,
            flags,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if r.is_err() {
        return None;
    }
    let chars = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let text = String::from_utf16_lossy(&buf[..chars]);
    (!text.trim().is_empty()).then_some(text)
}
