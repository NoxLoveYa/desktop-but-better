//! The worker thread's body: read once, then wait and re-read after changes.

use std::sync::Arc;
use std::time::Instant;

use windows::Win32::{
    Foundation::HANDLE,
    UI::WindowsAndMessaging::{
        DispatchMessageW, MsgWaitForMultipleObjectsEx, PeekMessageW, TranslateMessage, MSG,
        MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT, WM_QUIT,
    },
};

use super::{
    enumerate::{enumerate, Background, Sta},
    plan::{decode, is_news, timeout_ms, Debounce, Wake},
    watch::{Event, FolderWatch, PackageWatch},
    AppEntry, AppsEvent,
};

/// Handles before the folder notifications in the wait list: the quit event, then the package event.
const QUIT: usize = 0;
const PACKAGES: usize = 1;
const FIXED: usize = 2;

pub(super) fn run(notify: &dyn Fn(AppsEvent), quit: &Arc<Event>) {
    crate::apartment::keep_mta_alive();
    let _sta = Sta::enter();
    let packages = match Event::new(false) {
        Ok(e) => Arc::new(e),
        Err(e) => {
            notify(AppsEvent::Failed(format!("CreateEventW: {e}")));
            return;
        }
    };
    // Dropped (handlers removed) before the apartment is left, because `_sta` was declared first.
    let _package_watch = match PackageWatch::register(&packages) {
        Ok(w) => Some(w),
        Err(e) => {
            log::warn!("apps folder: package catalog events unavailable ({e}); installs of packaged apps are not seen");
            None
        }
    };
    let folders = FolderWatch::open();
    let mut handles: Vec<HANDLE> = vec![quit.handle(), packages.handle()];
    handles.extend_from_slice(folders.handles());

    let mut last: Option<Arc<Vec<AppEntry>>> = None;
    refresh(notify, &mut last);
    let mut debounce = Debounce::default();
    loop {
        let timeout = timeout_ms(debounce.timeout(Instant::now()));
        // SAFETY: the handles stay valid for the whole loop (owned by `quit`, `packages` and `folders`).
        let result = unsafe {
            MsgWaitForMultipleObjectsEx(Some(&handles), timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
        };
        match decode(result.0, handles.len()) {
            Wake::Signal(QUIT) => break,
            Wake::Signal(PACKAGES) => debounce.mark(Instant::now()),
            Wake::Signal(i) => {
                folders.rearm(i - FIXED);
                debounce.mark(Instant::now());
            }
            Wake::Messages => {
                if pump() {
                    break;
                }
            }
            Wake::Timeout => {
                if debounce.due(Instant::now()) {
                    debounce.clear();
                    refresh(notify, &mut last);
                }
            }
            Wake::Failed => {
                log::warn!("apps folder: wait failed; worker stopped");
                notify(AppsEvent::Failed(
                    "MsgWaitForMultipleObjectsEx failed".into(),
                ));
                break;
            }
        }
    }
}

/// Reads the folder at background priority and posts the list when it is new.
fn refresh(notify: &dyn Fn(AppsEvent), last: &mut Option<Arc<Vec<AppEntry>>>) {
    let result = {
        let _background = Background::enter();
        enumerate()
    };
    match result {
        Ok(list) => {
            if is_news(last.as_ref().map(|l| l.as_slice()), &list) {
                let list = Arc::new(list);
                *last = Some(list.clone());
                notify(AppsEvent::List(list));
            }
        }
        Err(e) => {
            log::warn!("apps folder: {e}");
            notify(AppsEvent::Failed(e));
        }
    }
}

/// Dispatches the queued messages (the apartment's COM calls arrive as messages). True when `WM_QUIT` was among them.
fn pump() -> bool {
    let mut msg = MSG::default();
    // SAFETY: `msg` is ours; the loop handles what it takes from this thread's own queue.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                return true;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    false
}
