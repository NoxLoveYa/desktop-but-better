//! The safety net for the bin's full/empty state (`docs/dock-extras.md` 5.3): a watch on the registry key where Explorer
//! keeps the bin's icon, `HKCU\...\CLSID\{645FF040-5081-101B-9F08-00AA002F954E}\DefaultIcon`. Explorer rewrites it when the
//! bin changes state, so a change there means "ask [`super::query`] again", with no dependence on which `SHCNE_*` events
//! the shell sends for a delete or an empty (`SHCNE_UPDATEIMAGE` is sent for any icon anywhere, and its item cannot be
//! matched to the bin reliably, so it is not registered).
//!
//! No thread of ours and no timer: the key's change event is a thread-pool wait, so a quiet system costs nothing. The pool
//! thread re-arms the one-shot registry notification and calls `notify` (post a message there, nothing else).

use std::ffi::c_void;

use windows::{
    core::{HSTRING, PCWSTR},
    Win32::{
        Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
        System::{
            Registry::{
                RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
                KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME,
                REG_NOTIFY_THREAD_AGNOSTIC,
            },
            Threading::{
                CreateEventW, RegisterWaitForSingleObject, UnregisterWaitEx, INFINITE,
                WORKER_THREAD_FLAGS,
            },
        },
    },
};

/// The bin's icon key under `HKEY_CURRENT_USER`.
pub(super) const ICON_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\CLSID\{645FF040-5081-101B-9F08-00AA002F954E}\DefaultIcon";

/// What the pool thread needs: the key and its event, and what to do on a change. Lives in a box that the watch frees
/// after the wait is gone.
struct Context {
    key: HKEY,
    event: HANDLE,
    notify: Box<dyn Fn() + Send + Sync>,
}

impl Context {
    /// Asks for the next change; the registration is one-shot. Thread-agnostic: it must outlive the pool thread that
    /// re-arms it.
    fn arm(&self) -> bool {
        // SAFETY: `key` and `event` are live until the watch is dropped; asynchronous, so the call returns at once.
        unsafe {
            RegNotifyChangeKeyValue(
                self.key,
                false,
                REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_THREAD_AGNOSTIC,
                Some(self.event),
                true,
            )
        }
        .is_ok()
    }
}

/// A live watch on the bin's icon key. Dropping it ends the wait (and waits for a callback in progress).
pub struct IconKeyWatch {
    context: *mut Context,
    wait: Option<HANDLE>,
}

impl IconKeyWatch {
    /// Watches the bin's icon key; `notify` runs on a pool thread after each change. `None` when the key is missing or
    /// the wait cannot start (the other triggers then cover the state).
    pub fn start(notify: impl Fn() + Send + Sync + 'static) -> Option<Self> {
        Self::start_at(ICON_KEY, notify)
    }

    pub(super) fn start_at(
        subkey: &str,
        notify: impl Fn() + Send + Sync + 'static,
    ) -> Option<Self> {
        let path = HSTRING::from(subkey);
        let mut key = HKEY::default();
        // SAFETY: `key` is written only on success and closed on every path below or in `Drop`.
        if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &path, None, KEY_NOTIFY, &mut key) }.is_err() {
            return None;
        }
        // SAFETY: an unnamed auto-reset event, closed on every path below or in `Drop`.
        let Ok(event) = (unsafe { CreateEventW(None, false, false, PCWSTR::null()) }) else {
            // SAFETY: opened above.
            let _ = unsafe { RegCloseKey(key) };
            return None;
        };
        let context = Box::into_raw(Box::new(Context {
            key,
            event,
            notify: Box::new(notify),
        }));
        // From here `Drop` frees the context, the key and the event on every path.
        let mut watch = Self {
            context,
            wait: None,
        };
        // SAFETY: `context` stays valid until the watch is dropped, which unregisters the wait first; the callback only
        // reads it.
        if !unsafe { (*context).arm() } {
            return None;
        }
        let mut wait = HANDLE::default();
        // SAFETY: as above; `on_change` is a plain function.
        let registered = unsafe {
            RegisterWaitForSingleObject(
                &mut wait,
                event,
                Some(on_change),
                Some(context.cast::<c_void>().cast_const()),
                INFINITE,
                WORKER_THREAD_FLAGS(0),
            )
        };
        registered.ok()?;
        watch.wait = Some(wait);
        Some(watch)
    }
}

impl Drop for IconKeyWatch {
    fn drop(&mut self) {
        // SAFETY: the wait (if it registered) is unregistered, blocking for a running callback, before its context is
        // freed; the key and the event are ours and closed once.
        unsafe {
            if let Some(wait) = self.wait {
                let _ = UnregisterWaitEx(wait, Some(INVALID_HANDLE_VALUE));
            }
            let context = Box::from_raw(self.context);
            let _ = RegCloseKey(context.key);
            let _ = CloseHandle(context.event);
        }
    }
}

/// Runs on a pool thread when the key changed.
unsafe extern "system" fn on_change(context: *mut c_void, _timed_out: bool) {
    // SAFETY: the context is the box of the watch, alive until its wait is unregistered (which waits for this call).
    let context = unsafe { &*context.cast::<Context>() };
    if !context.arm() {
        log::debug!("recycle bin: icon key watch not re-armed, later icon changes are not seen");
    }
    (context.notify)();
}

#[cfg(test)]
mod tests;
