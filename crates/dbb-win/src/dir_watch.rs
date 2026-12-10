//! A change notification on one folder (`docs/dock-extras.md` 4.7).
//!
//! [`DirWatch`] wraps `FindFirstChangeNotificationW(dir, FALSE, FILE_NAME | DIR_NAME | LAST_WRITE)`: a kernel handle
//! the caller puts in its wait set. A signal means "something in the folder changed"; the caller calls [`DirWatch::rearm`]
//! (`FindNextChangeNotification`) and re-lists the folder. `ReadDirectoryChangesW` is not needed: the caller lists the
//! folder again anyway, and the plain notification needs no buffer or overlapped I/O. Dropping the watch closes the handle.

use std::path::Path;

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
            FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
            FILE_NOTIFY_CHANGE_LAST_WRITE,
        },
    },
};

#[cfg(test)]
mod tests;

/// A change notification on one folder (not its sub-folders). The handle belongs to the thread that waits on it.
pub struct DirWatch(HANDLE);

impl DirWatch {
    /// Starts watching `dir`; the error text is for the log (a missing folder, access denied).
    pub fn open(dir: &Path) -> Result<Self, String> {
        let wide: Vec<u16> = dir
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `wide` is NUL-terminated and outlives the call.
        let handle = unsafe {
            FindFirstChangeNotificationW(
                PCWSTR(wide.as_ptr()),
                false,
                FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_DIR_NAME
                    | FILE_NOTIFY_CHANGE_LAST_WRITE,
            )
        };
        handle
            .map(Self)
            .map_err(|e| format!("FindFirstChangeNotificationW({}): {e}", dir.display()))
    }

    /// The handle to wait on; it is signaled while a change is pending and stays signaled until [`DirWatch::rearm`].
    pub fn handle(&self) -> HANDLE {
        self.0
    }

    /// The signal was taken: arm the notification for the next change.
    pub fn rearm(&self) -> Result<(), String> {
        // SAFETY: the handle is owned by `self` and open.
        unsafe { FindNextChangeNotification(self.0) }
            .map_err(|e| format!("FindNextChangeNotification: {e}"))
    }
}

impl Drop for DirWatch {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by `self` and closed once.
        let _ = unsafe { FindCloseChangeNotification(self.0) };
    }
}
