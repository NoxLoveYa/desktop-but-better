//! The worker's loop: enumerate, wait on registry changes (no polling), enumerate again 2 s after the last change.

use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Registry::{
    RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentThread, SetThreadPriority, INFINITE, THREAD_MODE_BACKGROUND_BEGIN,
    THREAD_MODE_BACKGROUND_END,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MsgWaitForMultipleObjectsEx, PeekMessageW, TranslateMessage, MSG, MWMO_NONE,
    PM_REMOVE, QS_ALLINPUT,
};

use super::modules::Snapshot;
use super::{enumerate, CplEvent, CplItem};

/// A change is read again this long after the **last** change (a registration writes several values in a row).
pub(super) const DEBOUNCE: Duration = Duration::from_secs(2);

/// The keys where Control Panel items are registered, under HKLM and HKCU.
const SUBKEYS: [&str; 2] = [
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\ControlPanel\NameSpace",
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Control Panel\Cpls",
];

/// "Dirty since the last change": decides how long the wait may last, and when the re-read is due.
#[derive(Debug, Default)]
pub(super) struct Debounce {
    last_change: Option<Instant>,
}

impl Debounce {
    /// A change happened now; the re-read moves to `DEBOUNCE` after it.
    pub(super) fn mark(&mut self, now: Instant) {
        self.last_change = Some(now);
    }

    /// How long the wait may last: `None` while nothing changed (wait forever), zero when the re-read is due.
    pub(super) fn timeout(&self, now: Instant) -> Option<Duration> {
        self.last_change
            .map(|at| (at + DEBOUNCE).saturating_duration_since(now))
    }

    /// True once, when the re-read is due; clears the dirty state.
    pub(super) fn take_due(&mut self, now: Instant) -> bool {
        if self.timeout(now) == Some(Duration::ZERO) {
            self.last_change = None;
            true
        } else {
            false
        }
    }
}

/// The wait's timeout in milliseconds: rounded up, so the wait never ends before the re-read is due.
pub(super) fn wait_ms(timeout: Option<Duration>) -> u32 {
    timeout.map_or(INFINITE, |t| {
        u32::try_from(t.as_millis() + u128::from(t.subsec_nanos() % 1_000_000 != 0))
            .unwrap_or(u32::MAX - 1)
    })
}

/// One watched key and the event its changes signal.
struct KeyWatch {
    key: HKEY,
    event: HANDLE,
}

impl KeyWatch {
    fn open(root: HKEY, subkey: &str) -> Option<KeyWatch> {
        let path = HSTRING::from(subkey);
        let mut key = HKEY::default();
        // SAFETY: `key` is written only on success and closed in `Drop`.
        if unsafe { RegOpenKeyExW(root, &path, None, KEY_NOTIFY, &mut key) }.is_err() {
            return None;
        }
        // SAFETY: an unnamed auto-reset event, closed in `Drop`.
        let Ok(event) = (unsafe { CreateEventW(None, false, false, PCWSTR::null()) }) else {
            // SAFETY: the key was opened above.
            unsafe {
                let _ = RegCloseKey(key);
            }
            return None;
        };
        let watch = KeyWatch { key, event };
        watch.arm().then_some(watch)
    }

    /// Asks for the next change. A notification is one-shot, so this runs again after every signal.
    fn arm(&self) -> bool {
        // SAFETY: `key` and `event` are live; asynchronous, so the call returns at once and the event is set on a change.
        unsafe {
            RegNotifyChangeKeyValue(
                self.key,
                true,
                REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET,
                Some(self.event),
                true,
            )
        }
        .is_ok()
    }
}

impl Drop for KeyWatch {
    fn drop(&mut self) {
        // SAFETY: both handles are ours and no wait is running.
        unsafe {
            let _ = RegCloseKey(self.key);
            let _ = CloseHandle(self.event);
        }
    }
}

/// The keys that exist, watched. A missing key is skipped; a key that cannot be armed again is dropped.
struct Watches(Vec<KeyWatch>);

impl Watches {
    fn open() -> Watches {
        let mut out = Vec::new();
        for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
            for subkey in SUBKEYS {
                if let Some(w) = KeyWatch::open(root, subkey) {
                    out.push(w);
                }
            }
        }
        log::info!("control panel: watching {} registry keys", out.len());
        Watches(out)
    }

    fn events(&self) -> impl Iterator<Item = HANDLE> + '_ {
        self.0.iter().map(|w| w.event)
    }

    fn rearm(&mut self, index: usize) {
        if !self.0[index].arm() {
            log::debug!("control panel: a watched key went away; no longer watched");
            self.0.remove(index);
        }
    }
}

/// Balances a successful `CoInitializeEx`.
struct ComApartment(bool);

impl ComApartment {
    fn enter() -> ComApartment {
        // SAFETY: a plain call; balanced by `CoUninitialize` in `Drop` when it succeeded.
        ComApartment(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful `CoInitializeEx`; every COM object of the thread is gone.
            unsafe { CoUninitialize() };
        }
    }
}

/// Background mode (low CPU, I/O and memory priority) for the thread while it reads the folder.
struct BackgroundMode(bool);

impl BackgroundMode {
    fn enter() -> BackgroundMode {
        // SAFETY: affects only the calling thread; undone in `Drop`.
        BackgroundMode(
            unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) }.is_ok(),
        )
    }
}

impl Drop for BackgroundMode {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful `THREAD_MODE_BACKGROUND_BEGIN` of the same thread.
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END);
            }
        }
    }
}

/// Reads the folder and reports it unless it equals what was reported last.
fn publish(notify: &dyn Fn(CplEvent), last: &mut Option<Arc<Vec<CplItem>>>) {
    let result = {
        let _background = BackgroundMode::enter();
        let modules = Snapshot::take();
        let result = enumerate::list();
        modules.warn_new_outside_windows();
        result
    };
    report(result, notify, last);
}

/// Sends a read's outcome: a list only when it differs from the last one sent, a failure always (and it forgets the last
/// list, so the next good read is sent even if it equals the one before the failure).
pub(super) fn report(
    result: Result<Vec<CplItem>, String>,
    notify: &dyn Fn(CplEvent),
    last: &mut Option<Arc<Vec<CplItem>>>,
) {
    match result {
        Ok(items) if last.as_deref() == Some(&items) => {
            log::debug!("control panel: list unchanged")
        }
        Ok(items) => {
            log::info!("control panel: {} items", items.len());
            let list = Arc::new(items);
            *last = Some(Arc::clone(&list));
            notify(CplEvent::List(list));
        }
        Err(e) => {
            *last = None;
            log::warn!("control panel: {e}");
            notify(CplEvent::Failed(e));
        }
    }
}

/// Handles the thread's window messages (the single-threaded apartment needs them pumped).
fn pump_messages() {
    let mut msg = MSG::default();
    // SAFETY: `msg` outlives each call; the messages belong to this thread's queue.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// The worker thread's body: returns when `quit` is signalled.
pub(super) fn run(notify: &dyn Fn(CplEvent), quit: HANDLE) {
    let _com = ComApartment::enter();
    let mut watches = Watches::open();
    let mut last = None;
    publish(notify, &mut last);
    let mut debounce = Debounce::default();
    loop {
        let handles: Vec<HANDLE> = std::iter::once(quit).chain(watches.events()).collect();
        let wait = wait_ms(debounce.timeout(Instant::now()));
        // SAFETY: every handle in `handles` is live for the call.
        let result =
            unsafe { MsgWaitForMultipleObjectsEx(Some(&handles), wait, QS_ALLINPUT, MWMO_NONE) };
        let signalled = result.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
        if result == WAIT_TIMEOUT {
            if debounce.take_due(Instant::now()) {
                publish(notify, &mut last);
            }
        } else if signalled == 0 {
            return;
        } else if signalled < handles.len() {
            watches.rearm(signalled - 1);
            debounce.mark(Instant::now());
        } else if signalled == handles.len() {
            pump_messages();
        } else {
            log::warn!("control panel: wait failed ({}); worker ends", result.0);
            return;
        }
    }
}
