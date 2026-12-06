//! The hub thread: the hook callback, the install of the hooks and the loop that keeps them matching the registry.

use std::{
    cell::RefCell,
    sync::{atomic::Ordering, mpsc, Arc},
};

use windows::Win32::{
    Foundation::HWND,
    System::Threading::GetCurrentThreadId,
    UI::{
        Accessibility::{SetWinEventHook, HWINEVENTHOOK},
        WindowsAndMessaging::{
            DispatchMessageW, GetMessageW, PeekMessageW, TranslateMessage, MSG, PM_NOREMOVE, WM_APP,
        },
    },
};

use super::{lock, Shared, WM_SYNC};
use crate::{
    backdrop::win_events::{
        classify, count_callback, unhook_all, ALL_RANGES, WINEVENT_OUTOFCONTEXT,
    },
    clock::qpc_100ns,
};

thread_local! {
    /// The hook callback runs on the hub thread, so what it needs lives here.
    static HUB: RefCell<Option<Arc<Shared>>> = const { RefCell::new(None) };
}

unsafe extern "system" fn on_hub_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    h: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    // The time the callback was entered is what the animations count from.
    let at = qpc_100ns();
    count_callback(event);
    let Some(kind) = classify(event, h, id_object, id_child) else {
        return;
    };
    HUB.with(|hub| {
        if let Ok(hub) = hub.try_borrow() {
            if let Some(shared) = hub.as_ref() {
                shared.fan_out(kind, h.0 as isize, at);
            }
        }
    });
}

/// The hooks of the hub thread, all or none.
pub(super) fn install_hooks() -> Vec<HWINEVENTHOOK> {
    let hooks: Vec<HWINEVENTHOOK> = ALL_RANGES
        .iter()
        .map(|&(lo, hi)| {
            // SAFETY: `on_hub_event` has the `WINEVENTPROC` signature and only touches this thread's `HUB`;
            // out-of-context hooks run it from this thread's message loop.
            unsafe {
                SetWinEventHook(
                    lo,
                    hi,
                    None,
                    Some(on_hub_event),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            }
        })
        .collect();
    if hooks.iter().any(|h| h.0.is_null()) {
        unhook_all(&hooks);
        return Vec::new();
    }
    hooks
}

/// Makes the hooks match the registry and says so.
fn reconcile(shared: &Shared, hooks: &mut Vec<HWINEVENTHOOK>) {
    let requested = lock(&shared.sync).requested;
    let wanted = lock(&shared.registry).hooks_wanted();
    let mut installed = false;
    if wanted && hooks.is_empty() {
        *hooks = (shared.install)();
        installed = !hooks.is_empty();
        if hooks.is_empty() {
            log::warn!("win event hub: the hooks could not be made; window events are lost");
        }
    } else if !wanted && !hooks.is_empty() {
        unhook_all(hooks);
        hooks.clear();
    }
    shared.hooks_on.store(!hooks.is_empty(), Ordering::SeqCst);
    if installed {
        // Events were lost while the hooks were off, and a subscriber may have listed the windows before they came
        // back (a tracker that resumed, or was made, while this pass removed the hooks): every active subscriber lists
        // them again, now that nothing can be missed.
        shared.resync_active();
    }
    let mut sync = lock(&shared.sync);
    sync.done = requested;
    sync.hooks_ok = !wanted || !hooks.is_empty();
    sync.installed_once |= !hooks.is_empty();
    shared.changed.notify_all();
}

pub(super) fn hub_thread(shared: Arc<Shared>, ready: mpsc::Sender<u32>) {
    HUB.with(|h| *h.borrow_mut() = Some(shared.clone()));
    // A thread has no message queue until it asks for a message: the first subscriber posts to it.
    let mut msg = MSG::default();
    // SAFETY: `msg` is a live local the call writes into.
    let _ = unsafe { PeekMessageW(&mut msg, None, WM_APP, WM_APP, PM_NOREMOVE) };
    // SAFETY: no preconditions.
    let _ = ready.send(unsafe { GetCurrentThreadId() });
    let mut hooks = Vec::new();
    // `GetMessageW` returns 0 on WM_QUIT and -1 on error: both end the loop.
    // SAFETY: `msg` is a live local the call writes into.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        if msg.hwnd.0.is_null() && msg.message == WM_SYNC {
            reconcile(&shared, &mut hooks);
            continue;
        }
        // SAFETY: `msg` was filled by `GetMessageW`.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    unhook_all(&hooks);
    shared.hooks_on.store(false, Ordering::SeqCst);
    HUB.with(|h| *h.borrow_mut() = None);
}
