//! The audio service watch (`docs/audio-items.md` 7.4). After `Audiosrv` restarts the Core Audio objects of a worker fail
//! and its callbacks may stop, and nothing would wake a worker that blocks on its channel. One subscription to the
//! service's status (`SubscribeServiceChangeNotifications`) lives while any worker holds a [`Watch`]; its callback runs
//! each worker's `rebuild` function, which only sends a job. Between events it costs nothing.

use std::ffi::c_void;
use std::sync::{Arc, Mutex, MutexGuard};

use windows::{
    core::{w, PCWSTR},
    Win32::System::Services::{
        CloseServiceHandle, OpenSCManagerW, OpenServiceW, SubscribeServiceChangeNotifications,
        UnsubscribeServiceChangeNotifications, PSC_NOTIFICATION_REGISTRATION,
        SC_EVENT_STATUS_CHANGE, SC_HANDLE, SC_MANAGER_CONNECT, SERVICE_NOTIFY_RUNNING,
        SERVICE_NOTIFY_STOPPED, SERVICE_QUERY_STATUS,
    },
};

type Callback = Arc<dyn Fn() + Send + Sync>;

/// The workers that want to know, by id.
struct Registry {
    next: u64,
    entries: Vec<(u64, Callback)>,
}

impl Registry {
    const fn new() -> Self {
        Self {
            next: 1,
            entries: Vec::new(),
        }
    }

    /// Adds a callback; the result is its id and whether it is the only one now.
    fn add(&mut self, callback: Callback) -> (u64, bool) {
        let id = self.next;
        self.next += 1;
        self.entries.push((id, callback));
        (id, self.entries.len() == 1)
    }

    /// Removes a callback; `true` when none is left.
    fn remove(&mut self, id: u64) -> bool {
        self.entries.retain(|(i, _)| *i != id);
        self.entries.is_empty()
    }

    fn callbacks(&self) -> Vec<Callback> {
        self.entries.iter().map(|(_, c)| c.clone()).collect()
    }
}

/// The open service handle and the registration of the subscription.
struct Subscription {
    service: SC_HANDLE,
    registration: PSC_NOTIFICATION_REGISTRATION,
}

// SAFETY: both are plain handles; the service API allows unsubscribing from any thread.
unsafe impl Send for Subscription {}

/// Lock order: `SUBSCRIPTION`, then `REGISTRY`. The callback takes `REGISTRY` only, and nothing holds `REGISTRY`
/// during an operating system call, so `UnsubscribeServiceChangeNotifications` (which waits for a callback in flight)
/// cannot deadlock.
static SUBSCRIPTION: Mutex<Option<Subscription>> = Mutex::new(None);
static REGISTRY: Mutex<Registry> = Mutex::new(Registry::new());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A status change that is worth a rebuild: the service stopped or is running again. The `*_PENDING` steps in between
/// are not. A notification without flags is taken as a change.
fn wants_rebuild(notify: u32) -> bool {
    notify == 0 || notify & (SERVICE_NOTIFY_STOPPED.0 | SERVICE_NOTIFY_RUNNING.0) != 0
}

/// The `HRESULT`s that say the audio service is not there (stopped, restarted, or its RPC connection died): a call that
/// returns one is worth a rebuild of the worker.
pub fn is_service_error(hr: i32) -> bool {
    matches!(
        hr as u32,
        0x8889_0010 // AUDCLNT_E_SERVICE_NOT_RUNNING
        | 0x8007_06BA // RPC_S_SERVER_UNAVAILABLE
        | 0x8007_06BE // RPC_S_CALL_FAILED
        | 0x8001_0108 // RPC_E_DISCONNECTED
        | 0x8001_0007 // RPC_E_SERVER_DIED
    )
}

unsafe extern "system" fn on_change(notify: u32, _: *const c_void) {
    if !wants_rebuild(notify) {
        return;
    }
    // The callbacks run outside the lock: they only send a job, but a slow one must not hold up the registry.
    let callbacks = lock(&REGISTRY).callbacks();
    for callback in callbacks {
        callback();
    }
}

fn subscribe() -> Option<Subscription> {
    // SAFETY: plain service control calls; the manager handle is closed at once, the service handle stays open until
    // `unsubscribe`.
    unsafe {
        let manager = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT).ok()?;
        let service = OpenServiceW(manager, w!("Audiosrv"), SERVICE_QUERY_STATUS);
        let _ = CloseServiceHandle(manager);
        let service = service.ok()?;
        let mut registration = PSC_NOTIFICATION_REGISTRATION(0);
        let code = SubscribeServiceChangeNotifications(
            service,
            SC_EVENT_STATUS_CHANGE,
            Some(on_change),
            None,
            &mut registration,
        );
        if code != 0 {
            log::warn!("audio: cannot watch the audio service (error {code}); workers rebuild on a service error only");
            let _ = CloseServiceHandle(service);
            return None;
        }
        Some(Subscription {
            service,
            registration,
        })
    }
}

fn unsubscribe(s: Subscription) {
    // SAFETY: the registration and handle are the ones `subscribe` made; both are used once.
    unsafe {
        UnsubscribeServiceChangeNotifications(s.registration);
        let _ = CloseServiceHandle(s.service);
    }
}

/// A worker's interest in the audio service. Dropping it ends the interest; the last one ends the subscription.
pub struct Watch(u64);

/// Calls `rebuild` (from a thread-pool thread; it must only send a job) each time the audio service stopped or is
/// running again. The first watch subscribes; a failed subscription is logged and the watch stays harmless.
pub fn watch(rebuild: impl Fn() + Send + Sync + 'static) -> Watch {
    let mut subscription = lock(&SUBSCRIPTION);
    let (id, first) = lock(&REGISTRY).add(Arc::new(rebuild));
    if first && subscription.is_none() {
        *subscription = subscribe();
    }
    Watch(id)
}

impl Drop for Watch {
    fn drop(&mut self) {
        let mut subscription = lock(&SUBSCRIPTION);
        let empty = lock(&REGISTRY).remove(self.0);
        if empty {
            if let Some(s) = subscription.take() {
                unsubscribe(s);
            }
        }
    }
}

#[cfg(test)]
mod tests;
