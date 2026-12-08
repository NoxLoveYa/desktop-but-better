//! What wakes the worker: change notifications on the two Start Menu program folders, the package catalog's events, and
//! the quit event. All are kernel handles the worker waits on, so nothing polls.

use windows::{
    core::{Ref, PCWSTR},
    ApplicationModel::{
        PackageCatalog, PackageInstallingEventArgs, PackageStatusChangedEventArgs,
        PackageUninstallingEventArgs, PackageUpdatingEventArgs,
    },
    Foundation::TypedEventHandler,
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        Storage::FileSystem::{
            FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
            FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
            FILE_NOTIFY_CHANGE_LAST_WRITE,
        },
        System::Threading::{CreateEventW, SetEvent},
        UI::Shell::{
            FOLDERID_CommonPrograms, FOLDERID_Programs, SHGetKnownFolderPath, KF_FLAG_DEFAULT,
        },
    },
};

use super::enumerate::take_string;

/// A Win32 event. Setting it from any thread is safe; the handle closes with the last owner.
pub(super) struct Event(HANDLE);

// SAFETY: an event handle is a process-wide kernel object; `SetEvent` and waiting on it are valid from every thread.
unsafe impl Send for Event {}
// SAFETY: as above; the type has no interior state besides the kernel object.
unsafe impl Sync for Event {}

impl Event {
    /// An event that resets itself when a wait returns (`manual`: false) or stays set until closed (`manual`: true).
    pub(super) fn new(manual: bool) -> windows::core::Result<Self> {
        // SAFETY: no security attributes, no name.
        unsafe { CreateEventW(None, manual, false, PCWSTR::null()) }.map(Self)
    }

    pub(super) fn set(&self) {
        // SAFETY: the handle is valid for the life of `self`.
        let _ = unsafe { SetEvent(self.0) };
    }

    pub(super) fn handle(&self) -> HANDLE {
        self.0
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by `self` and closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Recursive change notifications on the user's and the common Start Menu programs folders.
pub(super) struct FolderWatch(Vec<HANDLE>);

impl FolderWatch {
    /// Opens what can be opened; a folder that cannot be watched is logged and left out.
    pub(super) fn open() -> Self {
        let mut handles = Vec::new();
        for (name, id) in [
            ("Programs", &FOLDERID_Programs),
            ("CommonPrograms", &FOLDERID_CommonPrograms),
        ] {
            // SAFETY: the known-folder id is a constant; the returned string is freed by `take_string`.
            let path = match unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) } {
                Ok(p) => take_string(p),
                Err(e) => {
                    log::warn!("apps folder watch: {name} path: {e}");
                    continue;
                }
            };
            let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
            // SAFETY: `wide` is NUL-terminated and outlives the call.
            let handle = unsafe {
                FindFirstChangeNotificationW(
                    PCWSTR(wide.as_ptr()),
                    true,
                    FILE_NOTIFY_CHANGE_FILE_NAME
                        | FILE_NOTIFY_CHANGE_DIR_NAME
                        | FILE_NOTIFY_CHANGE_LAST_WRITE,
                )
            };
            match handle {
                Ok(h) => handles.push(h),
                Err(e) => log::warn!("apps folder watch: {name} ({path}): {e}"),
            }
        }
        Self(handles)
    }

    pub(super) fn handles(&self) -> &[HANDLE] {
        &self.0
    }

    /// The notification at `index` fired: arm it for the next change.
    pub(super) fn rearm(&self, index: usize) {
        if let Some(&h) = self.0.get(index) {
            // SAFETY: the handle is owned by `self`.
            if let Err(e) = unsafe { FindNextChangeNotification(h) } {
                log::warn!("apps folder watch: FindNextChangeNotification: {e}");
            }
        }
    }
}

impl Drop for FolderWatch {
    fn drop(&mut self) {
        for &h in &self.0 {
            // SAFETY: each handle is owned by `self` and closed once.
            let _ = unsafe { FindCloseChangeNotification(h) };
        }
    }
}

/// The handlers on `PackageCatalog.OpenForCurrentUser()`; each sets `event`. Dropping removes them.
pub(super) struct PackageWatch {
    catalog: PackageCatalog,
    tokens: [i64; 4],
}

impl PackageWatch {
    /// Registers the four handlers: installing, updating and uninstalling count when complete, a status change always.
    pub(super) fn register(event: &std::sync::Arc<Event>) -> windows::core::Result<Self> {
        let catalog = PackageCatalog::OpenForCurrentUser()?;
        let ev = event.clone();
        let installing = catalog.PackageInstalling(&TypedEventHandler::new(
            move |_, args: Ref<PackageInstallingEventArgs>| {
                if args
                    .as_ref()
                    .and_then(|a| a.IsComplete().ok())
                    .unwrap_or(true)
                {
                    ev.set();
                }
                Ok(())
            },
        ))?;
        let ev = event.clone();
        let updating = catalog.PackageUpdating(&TypedEventHandler::new(
            move |_, args: Ref<PackageUpdatingEventArgs>| {
                if args
                    .as_ref()
                    .and_then(|a| a.IsComplete().ok())
                    .unwrap_or(true)
                {
                    ev.set();
                }
                Ok(())
            },
        ))?;
        let ev = event.clone();
        let uninstalling = catalog.PackageUninstalling(&TypedEventHandler::new(
            move |_, args: Ref<PackageUninstallingEventArgs>| {
                if args
                    .as_ref()
                    .and_then(|a| a.IsComplete().ok())
                    .unwrap_or(true)
                {
                    ev.set();
                }
                Ok(())
            },
        ))?;
        let ev = event.clone();
        let status = catalog.PackageStatusChanged(&TypedEventHandler::new(
            move |_, _: Ref<PackageStatusChangedEventArgs>| {
                ev.set();
                Ok(())
            },
        ))?;
        Ok(Self {
            catalog,
            tokens: [installing, updating, uninstalling, status],
        })
    }
}

impl Drop for PackageWatch {
    fn drop(&mut self) {
        let [installing, updating, uninstalling, status] = self.tokens;
        let _ = self.catalog.RemovePackageInstalling(installing);
        let _ = self.catalog.RemovePackageUpdating(updating);
        let _ = self.catalog.RemovePackageUninstalling(uninstalling);
        let _ = self.catalog.RemovePackageStatusChanged(status);
    }
}
