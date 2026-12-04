//! LB2b-2: a recorder of the WinEvents of one window, for the delay between a Win32 call and the
//! moment the event reaches a hook thread (what the animator of LB2b-3 starts its clock from).
//!
//! It is not `windows_set::WinEventWatcher`: that one hands the tracker only events of windows that
//! are still top-level when the callback runs, which drops `EVENT_OBJECT_DESTROY` and the `HIDE` of
//! a window that is being destroyed (the window is gone by then, `GetAncestor` fails). This one
//! records the raw event code, window and clock of every event of the current window, nothing else,
//! so the measurement can say what the tracker would and would not see.

use std::{
    sync::{
        atomic::{AtomicIsize, Ordering},
        mpsc, Mutex,
    },
    thread::{self, JoinHandle},
};

use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, PostThreadMessageW, TranslateMessage, MSG, WM_QUIT,
    },
};

use crate::sys::win::qpc_100ns;

#[link(name = "user32")]
unsafe extern "system" {
    fn SetWinEventHook(
        event_min: u32,
        event_max: u32,
        module: isize,
        proc: Option<unsafe extern "system" fn(isize, u32, HWND, i32, i32, u32, u32)>,
        process: u32,
        thread: u32,
        flags: u32,
    ) -> isize;
    fn UnhookWinEvent(hook: isize) -> windows::core::BOOL;
}

/// The window whose events are recorded (0: none).
static CURRENT: AtomicIsize = AtomicIsize::new(0);
/// `(win::qpc_100ns at the callback, event code)`.
static EVENTS: Mutex<Vec<(i64, u32)>> = Mutex::new(Vec::new());

const OBJID_WINDOW: i32 = 0;

unsafe extern "system" fn on_event(
    _hook: isize,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != OBJID_WINDOW || hwnd.0 as isize != CURRENT.load(Ordering::SeqCst) {
        return;
    }
    let at = qpc_100ns();
    EVENTS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push((at, event));
}

/// The event name for a code, `None` for the ones nothing here cares about.
pub fn event_name(code: u32) -> &'static str {
    match code {
        0x0003 => "Foreground",
        0x000A => "MoveSizeStart",
        0x000B => "MoveSizeEnd",
        0x0016 => "MinimizeStart",
        0x0017 => "MinimizeEnd",
        0x8000 => "Create",
        0x8001 => "Destroy",
        0x8002 => "Show",
        0x8003 => "Hide",
        0x8004 => "Reorder",
        0x800B => "LocationChange",
        0x8017 => "Cloaked",
        0x8018 => "Uncloaked",
        _ => "Other",
    }
}

/// The hook thread. Dropping it unhooks and joins.
pub struct HookRecorder {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl HookRecorder {
    pub fn start() -> Result<Self, String> {
        let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
        let thread = thread::Builder::new()
            .name("anim-hook".into())
            .spawn(move || {
                // Out of context: the callbacks arrive as messages on this thread.
                let ranges = [(0x0003u32, 0x0017u32), (0x8000, 0x8018)];
                let hooks: Vec<isize> = ranges
                    .iter()
                    .map(|&(lo, hi)| unsafe { SetWinEventHook(lo, hi, 0, Some(on_event), 0, 0, 0) })
                    .collect();
                if hooks.contains(&0) {
                    let _ = ready_tx.send(Err("SetWinEventHook failed".into()));
                    return;
                }
                let tid = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
                let _ = ready_tx.send(Ok(tid));
                let mut msg = MSG::default();
                while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
                    unsafe {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                for hook in hooks {
                    let _ = unsafe { UnhookWinEvent(hook) };
                }
            })
            .map_err(|e| format!("spawn hook thread: {e}"))?;
        let thread_id = ready_rx
            .recv()
            .map_err(|e| format!("hook thread ended early: {e}"))??;
        Ok(Self {
            thread_id,
            thread: Some(thread),
        })
    }

    /// Records the events of `hwnd` from now on and forgets what was recorded.
    pub fn watch(&self, hwnd: isize) {
        self.events();
        CURRENT.store(hwnd, Ordering::SeqCst);
    }

    /// The events recorded since the last call, oldest first.
    pub fn events(&self) -> Vec<(i64, u32)> {
        std::mem::take(&mut *EVENTS.lock().unwrap_or_else(|p| p.into_inner()))
    }
}

impl Drop for HookRecorder {
    fn drop(&mut self) {
        CURRENT.store(0, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
            let _ = t.join();
        }
    }
}

/// The first event of `codes` at or after `call` (the time of the Win32 call, qpc 100 ns): its
/// delay in ms and its name.
pub fn first_of(events: &[(i64, u32)], call: i64, codes: &[u32]) -> Option<(f64, &'static str)> {
    events
        .iter()
        .find(|(t, code)| *t >= call - 5_000 && codes.contains(code))
        .map(|(t, code)| ((*t - call) as f64 / 10_000.0, event_name(*code)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_matching_event_after_the_call_is_found() {
        let events = [
            (900, 0x8004),
            (1_000, 0x0003),
            (2_500, 0x8002),
            (4_000, 0x8002),
        ];
        // The call was at 1_000 (100 ns units): the Show came 150 us later.
        let (ms, name) = first_of(&events, 1_000, &[0x8002]).expect("show");
        assert!((ms - 0.15).abs() < 1e-9);
        assert_eq!(name, "Show");
        assert!(first_of(&events, 1_000, &[0x8003]).is_none());
        // An event half a millisecond before the call counts (clock granularity), an earlier one does not.
        assert!(first_of(&[(10_000, 0x8002)], 20_000, &[0x8002]).is_none());
        assert!(first_of(&[(15_500, 0x8002)], 20_000, &[0x8002]).is_some());
    }

    #[test]
    fn the_recorder_starts_and_stops() {
        let rec = HookRecorder::start().expect("hook");
        rec.watch(0x1234);
        assert!(rec.events().is_empty());
    }
}
