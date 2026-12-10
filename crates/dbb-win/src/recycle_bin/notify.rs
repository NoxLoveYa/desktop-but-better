//! The shell's change notifications for the Recycle Bin (`docs/dock-extras.md` 5.3).
//!
//! The registration is filtered on the bin's folder, recursive, with new delivery: the shell posts `msg` to the window
//! with a notification handle in `wParam` and the sender's process id in `lParam`. [`notification_event`] opens that
//! handle, reads the event id and closes it. Which event ids a given delete or empty delivers is not guaranteed, so the
//! caller treats any event as "ask [`super::query`] again".

use windows::Win32::{
    Foundation::{HANDLE, HWND, LPARAM, WPARAM},
    System::Com::CoTaskMemFree,
    UI::Shell::{
        Common::ITEMIDLIST, FOLDERID_RecycleBinFolder, SHCNRF_InterruptLevel, SHCNRF_NewDelivery,
        SHCNRF_ShellLevel, SHChangeNotification_Lock, SHChangeNotification_Unlock,
        SHChangeNotifyDeregister, SHChangeNotifyEntry, SHChangeNotifyRegister,
        SHGetKnownFolderIDList, SHCNE_CREATE, SHCNE_DELETE, SHCNE_MKDIR, SHCNE_RENAMEFOLDER,
        SHCNE_RENAMEITEM, SHCNE_RMDIR, SHCNE_UPDATEDIR, SHCNE_UPDATEITEM,
    },
};

/// A live `SHChangeNotifyRegister`. Dropping it deregisters. Create and drop it on the thread that owns the window.
#[derive(Debug)]
pub struct Registration(u32);

impl Drop for Registration {
    fn drop(&mut self) {
        // SAFETY: the id came from `SHChangeNotifyRegister` and is deregistered once.
        let _ = unsafe { SHChangeNotifyDeregister(self.0) };
    }
}

/// The events that can mean "the bin changed". `SHCNE_UPDATEIMAGE` is left out on purpose: the shell sends it for any
/// icon update anywhere, so with it every icon refresh of the system would start a walk of all bins, and its item cannot
/// be matched to the bin's icon reliably. A full/empty change that arrives as an icon update only is caught by the
/// watch on the bin's icon key ([`super::IconKeyWatch`]), and by the queries on menu open and unlock.
pub(super) fn event_mask() -> i32 {
    [
        SHCNE_CREATE,
        SHCNE_DELETE,
        SHCNE_MKDIR,
        SHCNE_RMDIR,
        SHCNE_UPDATEDIR,
        SHCNE_UPDATEITEM,
        SHCNE_RENAMEITEM,
        SHCNE_RENAMEFOLDER,
    ]
    .iter()
    .fold(0u32, |mask, e| mask | e.0) as i32
}

/// Whether `event` (an id [`notification_event`] read) is one the registration asked for. The shell can deliver others
/// to the same window (a registration's mask is a request, not a guarantee), and none of them is worth a query.
pub fn is_bin_event(event: u32) -> bool {
    event & event_mask() as u32 != 0
}

/// Registers `hwnd` for bin notifications, delivered as the window message `msg`. The error text is for the log (the
/// state then refreshes on the caller's extra triggers only).
pub fn register(hwnd: HWND, msg: u32) -> Result<Registration, String> {
    // SAFETY: the known folder id is a constant; the list is freed below.
    let pidl = unsafe { SHGetKnownFolderIDList(&FOLDERID_RecycleBinFolder, 0, None) }
        .map_err(|e| format!("SHGetKnownFolderIDList(RecycleBinFolder): {e}"))?;
    let entry = SHChangeNotifyEntry {
        pidl,
        fRecursive: true.into(),
    };
    // SAFETY: `entry` holds a valid ID list for the call; the shell copies it, so it can be freed right after.
    let id = unsafe {
        SHChangeNotifyRegister(
            hwnd,
            SHCNRF_ShellLevel | SHCNRF_InterruptLevel | SHCNRF_NewDelivery,
            event_mask(),
            msg,
            1,
            &entry,
        )
    };
    // SAFETY: the list was allocated by the shell with the COM task allocator and is freed once.
    unsafe { CoTaskMemFree(Some(pidl.cast())) };
    if id == 0 {
        Err("SHChangeNotifyRegister returned 0".into())
    } else {
        Ok(Registration(id))
    }
}

/// Reads the event id (`SHCNE_*`) of a notification message: `wParam` and `lParam` of the message `register` named.
/// `None` when the handle does not open. Always unlocks what it locked.
pub fn notification_event(wparam: WPARAM, lparam: LPARAM) -> Option<u32> {
    let mut pidls: *mut *mut ITEMIDLIST = std::ptr::null_mut();
    let mut event = 0i32;
    // SAFETY: `wparam` is the notification handle the shell posted (a bad one makes the call return null); both out
    // pointers are locals.
    let lock = unsafe {
        SHChangeNotification_Lock(
            HANDLE(wparam.0 as *mut _),
            lparam.0 as u32,
            Some(&mut pidls),
            Some(&mut event),
        )
    };
    if lock.is_invalid() {
        return None;
    }
    // SAFETY: `lock` came from `SHChangeNotification_Lock` and is released once; `pidls` is not read.
    let _ = unsafe { SHChangeNotification_Unlock(lock) };
    Some(event as u32)
}
