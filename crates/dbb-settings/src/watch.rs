//! The settings file watch (docs/shell-design.md 7.1, the shell's way): a change-notification handle on the settings
//! folder, waited on by a thread that sleeps until the folder changes and then wakes the event loop. No polling. The
//! window uses it to show a key the shell changed meanwhile (an Appearance preset from the dock menu, a Pin).

use std::os::windows::ffi::OsStrExt;

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::WAIT_OBJECT_0,
        Storage::FileSystem::{
            FindFirstChangeNotificationW, FindNextChangeNotification, FILE_NOTIFY_CHANGE_FILE_NAME,
            FILE_NOTIFY_CHANGE_LAST_WRITE,
        },
        System::Threading::{WaitForSingleObject, INFINITE},
    },
};
use winit::event_loop::EventLoopProxy;

use crate::app::UserEvent;

/// Starts the watch thread. It ends when the event loop is gone. A folder that cannot be watched is logged and the
/// window then shows the file as it was when it opened.
pub fn spawn(proxy: EventLoopProxy<UserEvent>) {
    let Some(dir) = dbb_config::settings_dir() else {
        return;
    };
    let result = std::thread::Builder::new()
        .name("settings-watch".into())
        .spawn(move || run(&dir, &proxy));
    if let Err(e) = result {
        log::warn!("settings watch thread: {e}");
    }
}

fn run(dir: &std::path::Path, proxy: &EventLoopProxy<UserEvent>) {
    if let Err(e) = std::fs::create_dir_all(dir) {
        log::warn!("settings folder {}: {e}; no settings watch", dir.display());
        return;
    }
    let wide: Vec<u16> = dir
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call.
    let handle = unsafe {
        FindFirstChangeNotificationW(
            PCWSTR(wide.as_ptr()),
            false,
            FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE,
        )
    };
    let handle = match handle {
        Ok(h) => h,
        Err(e) => {
            log::warn!(
                "FindFirstChangeNotificationW({}): {e}; no settings watch",
                dir.display()
            );
            return;
        }
    };
    loop {
        // SAFETY: the handle is ours and stays valid for the life of the thread (the process ends with it).
        if unsafe { WaitForSingleObject(handle, INFINITE) } != WAIT_OBJECT_0 {
            log::warn!("settings watch: wait failed; stopped");
            return;
        }
        if proxy.send_event(UserEvent::FileChanged).is_err() {
            return;
        }
        // SAFETY: as above. Re-arms the notification.
        if let Err(e) = unsafe { FindNextChangeNotification(handle) } {
            log::warn!("FindNextChangeNotification: {e}; stopped");
            return;
        }
    }
}
