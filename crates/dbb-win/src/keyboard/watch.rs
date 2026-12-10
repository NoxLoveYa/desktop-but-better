//! The keyboard thread (`docs/status-items-extra.md` 4.8): STA, a message-only window for the language bar sink, and
//! one wait on the job event, the registry events and the message queue. No timer: the only timeout is the 300 ms
//! debounce, and only while a registry change waits for it.

use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_SUCCESS, HANDLE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    RegNotifyChangeKeyValue, HKEY_CURRENT_USER, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME,
    REG_NOTIFY_THREAD_AGNOSTIC,
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MsgWaitForMultipleObjects,
    PeekMessageW, RegisterClassW, TranslateMessage, HWND_MESSAGE, MSG, PM_REMOVE, QS_ALLINPUT,
    WINDOW_EX_STYLE, WNDCLASSW, WS_POPUP,
};

use super::names::Key;
use super::{is_current, publish, read_list, shown, tsf, Change, Entry};

/// The wait after the last registry change before the list is read again: Settings writes several values in a row.
pub(super) const DEBOUNCE: Duration = Duration::from_millis(300);

/// Where Windows 8 and later keep the user's input methods, and the older preload list.
const WATCHED: [&str; 2] = [
    "Control Panel\\International\\User Profile",
    "Keyboard Layout\\Preload",
];

/// `INFINITE` for `MsgWaitForMultipleObjects`.
const INFINITE: u32 = u32::MAX;
const WAIT_TIMEOUT: u32 = 0x102;

/// What the UI (and the TSF sink) asks of the thread.
pub(super) enum Job {
    /// Read the list now.
    Relist,
    /// Read the list 300 ms after the last such request.
    RelistSoon,
    /// The language bar sink fired: tell the UI.
    Layout,
    /// Activate a TIP for the session (`docs/status-items-extra.md` 4.5 B).
    Activate(Box<Entry>),
    Stop,
}

/// An auto-reset event that wakes the thread when a job is queued. Shared between the service and the thread; the
/// handle closes when the last owner is gone, so a late `set` after the thread ended never touches a closed handle.
pub(super) struct Event(HANDLE);

// SAFETY: a kernel event handle may be used from any thread.
unsafe impl Send for Event {}
// SAFETY: as above; `SetEvent` is thread safe.
unsafe impl Sync for Event {}

impl Event {
    pub(super) fn new() -> Result<Event, String> {
        // SAFETY: a plain call; the handle is closed in `Drop`.
        unsafe { CreateEventW(None, false, false, None) }
            .map(Event)
            .map_err(|e| format!("CreateEventW: {e}"))
    }

    pub(super) fn set(&self) {
        // SAFETY: the handle is open as long as `self` lives.
        let _ = unsafe { SetEvent(self.0) };
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: closes the handle created in `new`.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Everything the thread is given.
pub(super) struct Context {
    pub generation: u64,
    pub queue: Receiver<Job>,
    pub jobs: Sender<Job>,
    pub wake: Arc<Event>,
    pub notify: Box<dyn Fn(Change) + Send>,
}

// --- pure steps ---------------------------------------------------------------------------------------------------

/// The 300 ms debounce of registry changes: every change moves the deadline, so a burst is one read after its end.
#[derive(Debug, Default)]
pub(super) struct Debounce {
    due: Option<Instant>,
}

impl Debounce {
    pub(super) fn touch(&mut self, now: Instant) {
        self.due = Some(now + DEBOUNCE);
    }

    /// `true` once (and the debounce is idle again) when the deadline has come.
    pub(super) fn take_due(&mut self, now: Instant) -> bool {
        match self.due {
            Some(due) if due <= now => {
                self.due = None;
                true
            }
            _ => false,
        }
    }

    /// The `MsgWaitForMultipleObjects` timeout: milliseconds to the deadline, rounded up, or infinite when idle.
    pub(super) fn timeout_ms(&self, now: Instant) -> u32 {
        match self.due {
            None => INFINITE,
            Some(due) => {
                let left = due.saturating_duration_since(now);
                (left.as_millis() as u32)
                    .saturating_add(u32::from(left.subsec_nanos() % 1_000_000 != 0))
            }
        }
    }
}

/// What woke the wait.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Woken {
    /// The handle at this index of the wait (0 is the job event).
    Handle(usize),
    /// A message is in the queue.
    Message,
    Timeout,
    Failed,
}

/// Reads the result of `MsgWaitForMultipleObjects` for `count` handles.
pub(super) fn classify(code: u32, count: usize) -> Woken {
    match code {
        c if (c as usize) < count => Woken::Handle(c as usize),
        c if c as usize == count => Woken::Message,
        WAIT_TIMEOUT => Woken::Timeout,
        _ => Woken::Failed,
    }
}

/// What the language bar sink needs after the list was read.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum SinkStep {
    Advise,
    Unadvise,
    Keep,
}

/// The sink is worth its wake-ups only while the item is shown (two entries or more: with one there is nothing to
/// switch to, and every focus or layout event of every app would wake this thread for an item nobody sees).
pub(super) fn sink_step(shown: bool, advised: bool) -> SinkStep {
    match (shown, advised) {
        (true, false) => SinkStep::Advise,
        (false, true) => SinkStep::Unadvise,
        _ => SinkStep::Keep,
    }
}

// --- the system ---------------------------------------------------------------------------------------------------

/// A registry key whose changes signal an event. It must be armed again after every signal.
struct RegWatch {
    key: Key,
    event: Event,
}

impl RegWatch {
    fn open(path: &str) -> Option<RegWatch> {
        let key = Key::open(HKEY_CURRENT_USER, path)?;
        let event = Event::new().ok()?;
        let watch = RegWatch { key, event };
        watch.arm().then_some(watch)
    }

    fn arm(&self) -> bool {
        // SAFETY: the key and the event are open as long as `self` lives; the call returns at once (asynchronous).
        let r = unsafe {
            RegNotifyChangeKeyValue(
                self.key.0,
                true,
                REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_THREAD_AGNOSTIC,
                Some(self.event.0),
                true,
            )
        };
        r == ERROR_SUCCESS
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: default handling of a message of our own window.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// A message-only window: the host the language bar manager wants for its sink.
fn create_window() -> Option<HWND> {
    // SAFETY: registers a class (a second registration after a restart fails and is fine) and creates a window that
    // is never shown; every pointer outlives the calls.
    unsafe {
        let hinstance = GetModuleHandleW(None).ok()?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance.into(),
            lpszClassName: w!("dbb-keyboard-sink"),
            ..Default::default()
        };
        RegisterClassW(&class);
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("dbb-keyboard-sink"),
            w!("dbb-keyboard"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(hinstance.into()),
            None,
        )
        .ok()
    }
}

/// Handles the messages that wait (the TSF sink's callbacks arrive through them).
fn pump() {
    let mut msg = MSG::default();
    // SAFETY: `msg` outlives each call.
    while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
        // SAFETY: a message just taken from our queue.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn wait(handles: &[HANDLE], timeout: u32) -> Woken {
    // SAFETY: the handles are open for the call; it wakes on a signal, a queued message or the timeout.
    let code = unsafe { MsgWaitForMultipleObjects(Some(handles), false, timeout, QS_ALLINPUT) };
    classify(code.0, handles.len())
}

// --- the loop -----------------------------------------------------------------------------------------------------

/// The language bar sink: its window and, while the list has two entries or more, the advice.
struct Bar {
    window: Option<HWND>,
    advice: Option<tsf::Advice>,
}

impl Bar {
    /// Advises or unadvises the sink to match the published list. A failed advice is tried again at the next read.
    fn follow(&mut self, ctx: &Context) {
        match sink_step(shown(), self.advice.is_some()) {
            SinkStep::Advise => {
                let Some(window) = self.window else { return };
                match tsf::advise(window, ctx.jobs.clone()) {
                    Ok(advice) => self.advice = Some(advice),
                    Err(e) => log::debug!("keyboard: no language bar sink: {e}"),
                }
            }
            SinkStep::Unadvise => {
                if let Some(advice) = self.advice.take() {
                    advice.unadvise();
                }
            }
            SinkStep::Keep => {}
        }
    }
}

/// Reads and publishes the list, and has the sink follow it. `false` when the thread was stopped meanwhile.
fn relist(ctx: &Context, bar: &mut Bar) -> bool {
    match publish(ctx.generation, read_list()) {
        None => false,
        Some(changed) => {
            bar.follow(ctx);
            if changed {
                (ctx.notify)(Change::List);
            }
            true
        }
    }
}

/// Applies the queued jobs (a burst of sink calls is one `Layout` notice). `false` ends the thread.
fn apply_jobs(ctx: &Context, bar: &mut Bar, debounce: &mut Debounce) -> bool {
    let mut layout = false;
    loop {
        match ctx.queue.try_recv() {
            Ok(Job::Relist) => {
                if !relist(ctx, bar) {
                    return false;
                }
            }
            Ok(Job::RelistSoon) => debounce.touch(Instant::now()),
            Ok(Job::Layout) => layout = true,
            Ok(Job::Activate(entry)) => {
                if let Err(e) = tsf::activate(&entry) {
                    log::warn!("keyboard: activating {} failed: {e}", entry.code);
                }
            }
            Ok(Job::Stop) | Err(TryRecvError::Disconnected) => return false,
            Err(TryRecvError::Empty) => break,
        }
    }
    // A layout notice below two entries has nothing to redraw (the item is hidden).
    if layout && is_current(ctx.generation) && shown() {
        (ctx.notify)(Change::Layout);
    }
    true
}

fn run(ctx: &Context) {
    let mut bar = Bar {
        window: create_window(),
        advice: None,
    };
    let mut watches: Vec<RegWatch> = WATCHED.iter().filter_map(|p| RegWatch::open(p)).collect();
    let mut debounce = Debounce::default();
    if relist(ctx, &mut bar) {
        loop {
            pump();
            if !apply_jobs(ctx, &mut bar, &mut debounce) {
                break;
            }
            if debounce.take_due(Instant::now()) && !relist(ctx, &mut bar) {
                break;
            }
            let mut handles = vec![ctx.wake.0];
            handles.extend(watches.iter().map(|w| w.event.0));
            match wait(&handles, debounce.timeout_ms(Instant::now())) {
                Woken::Handle(0) | Woken::Message | Woken::Timeout => {}
                Woken::Handle(i) => {
                    debounce.touch(Instant::now());
                    if !watches[i - 1].arm() {
                        watches.remove(i - 1);
                    }
                }
                Woken::Failed => {
                    log::warn!("keyboard: the wait failed; the thread ends");
                    break;
                }
            }
        }
    }
    if let Some(advice) = bar.advice.take() {
        advice.unadvise();
    }
    if let Some(window) = bar.window {
        // SAFETY: destroys the window created above, on its own thread.
        let _ = unsafe { DestroyWindow(window) };
    }
}

pub(super) fn worker(ctx: Context) {
    // SAFETY: balanced by the `CoUninitialize` below.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    run(&ctx);
    if com {
        // SAFETY: balances the successful `CoInitializeEx`; every COM object of the thread is gone.
        unsafe { CoUninitialize() };
    }
}
