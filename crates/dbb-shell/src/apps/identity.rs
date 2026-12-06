//! Which app a window belongs to, and the facts the model needs about a window (docs/shell-design.md 6.2).
//!
//! Identity is the AppUserModelID of the window's property store, else the process image path
//! (`QueryFullProcessImageNameW`), else the process id. [`resolve`] is the pure rule; the rest reads the system.
//! Every call takes a window handle by value and treats a vanished window as "no answer".

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use windows::{
    core::PWSTR,
    Win32::{
        Foundation::{CloseHandle, ERROR_SUCCESS, HWND, LPARAM, RECT, WPARAM},
        Graphics::{
            Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
            Gdi::{
                GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITORINFOEXW,
                MONITOR_DEFAULTTONEAREST,
            },
        },
        Storage::{
            EnhancedStorage::PKEY_AppUserModel_ID, Packaging::Appx::GetApplicationUserModelId,
        },
        System::{
            Com::{
                CoInitializeEx, CoTaskMemFree, CoUninitialize,
                StructuredStorage::PropVariantToStringAlloc, COINIT_APARTMENTTHREADED,
            },
            Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
        UI::{
            Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
            WindowsAndMessaging::{
                GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowThreadProcessId,
                InternalGetWindowText, IsIconic, IsWindow, IsWindowVisible, PostMessageW,
                GWL_EXSTYLE, GW_OWNER, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            },
        },
    },
};

use super::model::{Candidate, Facts};
use super::{AppId, Hwnd};

/// Longest title kept, in UTF-16 units. The bar truncates with an ellipsis long before this.
const TITLE_UNITS: usize = 512;

/// Window classes of File Explorer's folder windows (the classic one and the older explorer-view one).
fn is_explorer_class(class: &str) -> bool {
    matches!(class, "CabinetWClass" | "ExploreWClass")
}

/// The identity from what could be read: a folder window of `explorer.exe` is File Explorer (its windows carry no
/// AUMID that matches the pin, and the process image alone would also cover the desktop and the taskbar), else the
/// AUMID wins, then the image path, then the process. An empty AUMID counts as none.
pub fn resolve(aumid: Option<&str>, image_path: Option<&str>, pid: u32, class: &str) -> AppId {
    if is_explorer_class(class) && image_path.is_some_and(AppId::is_explorer_image) {
        return AppId::explorer();
    }
    aumid
        .and_then(AppId::from_aumid)
        .or_else(|| image_path.and_then(AppId::from_path))
        .unwrap_or(AppId::Process(pid))
}

fn hwnd(h: Hwnd) -> HWND {
    HWND(h as *mut _)
}

pub(crate) fn process_id(h: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: `pid` is a live local the call writes through.
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: `buf` is a live local slice the call writes into.
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// The window's title (empty when it has none or is gone). The stored caption: `InternalGetWindowText` never sends
/// `WM_GETTEXT` to the window, so an app that is hung or busy cannot hold the UI thread here (`GetWindowText` sends it
/// for a window of the calling process).
pub fn title(h: Hwnd) -> String {
    let mut buf = [0u16; TITLE_UNITS];
    // SAFETY: `buf` is a live local slice the call writes into.
    let n = unsafe { InternalGetWindowText(hwnd(h), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn is_cloaked(h: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: `cloaked` is a live local and the size passed is that of a `u32`, which is what the attribute writes.
    let r = unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
    };
    r.is_ok() && cloaked != 0
}

/// The AppUserModelID of the window's property store, when it has a non-empty one [U: availability per app]. WinUI
/// windows of packaged apps (Arc, Dia) answer with an empty value: that is no AUMID. COM must be initialised on the
/// calling thread (a window of another process answers through COM, so this can block on an app that is busy
/// starting: the UI thread asks through [`window_aumid_probe`] instead).
pub(crate) fn aumid(h: HWND) -> Option<String> {
    // SAFETY: plain calls; the interface and the string are released here. If COM is not initialised on the thread
    // the call fails and the image path is used.
    let text = unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(h).ok()?;
        let value = store.GetValue(&PKEY_AppUserModel_ID).ok()?;
        let text = PropVariantToStringAlloc(&value).ok()?;
        let s = text.to_string().ok();
        CoTaskMemFree(Some(text.0 as *const _));
        s
    };
    text.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// The AppUserModelID of a packaged (MSIX/UWP) process, `<package family>!<app id>`; `None` for a classic process
/// (`APPMODEL_ERROR_NO_APPLICATION`) or one that cannot be opened.
pub(crate) fn process_aumid(pid: u32) -> Option<String> {
    // SAFETY: the handle is closed before returning; `buf` outlives the call and `len` is its capacity in units.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 130]; // APPLICATION_USER_MODEL_ID_MAX_LENGTH
        let mut len = buf.len() as u32;
        let r = GetApplicationUserModelId(process, &mut len, Some(PWSTR(buf.as_mut_ptr())));
        let _ = CloseHandle(process);
        if r != ERROR_SUCCESS || len < 2 {
            return None;
        }
        let s = String::from_utf16_lossy(&buf[..len as usize - 1]);
        let s = s.trim();
        (!s.is_empty()).then(|| s.to_string())
    }
}

/// The AUMID of a window: its own property, else the one of its process when that is packaged. Never blocks the
/// calling thread for long and never pumps its messages ([`probe`]); a window that is too slow to answer has its
/// process's AUMID, if any. It looks at an answer the tracker has not taken yet but never uses it up: the tracker's
/// [`window_aumid_probe`] is the only reader that consumes one.
pub(crate) fn window_aumid(h: HWND) -> Option<String> {
    match probe(h, false) {
        Aumid::Found(a) => a,
        Aumid::Slow => process_aumid(process_id(h)),
    }
}

/// The answer of [`window_aumid_probe`].
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Aumid {
    /// The window's identity: its AUMID, or none.
    Found(Option<String>),
    /// The window did not answer in time (it is busy, usually still starting). The answer is kept when it arrives and
    /// the tracker is told ([`set_notify`], [`take_ready`]). After [`SLOW_FALLBACK`] of this the window is given its
    /// process's AUMID instead (`Found`), so a hung app still shows in the dock.
    Slow,
}

/// How long the UI thread waits for the property store of a window: a window that is up answers in well under a
/// millisecond; one that does not is read on, and the tracker hears of the answer.
const AUMID_WAIT: Duration = Duration::from_millis(5);
/// How long a window may stay [`Aumid::Slow`] before it is resolved without its property store.
const SLOW_FALLBACK: Duration = Duration::from_secs(2);
/// Most `dbb-aumid` threads at once (each can block forever in a hung app).
const MAX_WORKERS: usize = 4;
/// Requests that wait for a free worker; more are turned away as slow.
const MAX_QUEUED: usize = 16;
/// Answers kept for windows whose caller stopped waiting.
const LATE_KEEP: usize = 64;
/// Windows remembered as slow.
const SLOW_KEEP: usize = 256;

/// A window and the process it belonged to when it was asked about (a handle can be reused by another process).
type Key = (isize, u32);

/// The meeting point of the thread that asks and the worker that reads the property store.
#[derive(Debug)]
enum Slot {
    Waiting,
    Done(Option<String>),
    /// The asker gave up; the answer goes to [`Late`].
    Abandoned,
}

struct Meeting(Mutex<Slot>, Condvar);

impl Meeting {
    fn new() -> Self {
        Self(Mutex::new(Slot::Waiting), Condvar::new())
    }

    /// A meeting nobody waits at (a queued request).
    fn abandoned() -> Self {
        Self(Mutex::new(Slot::Abandoned), Condvar::new())
    }

    /// The worker has the answer. `Err` gives it back when the asker is gone.
    fn deliver(&self, answer: Option<String>) -> Result<(), Option<String>> {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*slot, Slot::Abandoned) {
            return Err(answer);
        }
        *slot = Slot::Done(answer);
        self.1.notify_one();
        Ok(())
    }

    /// Waits up to `wait` for the answer; `None` when it did not come (it will be handed to [`Late`] then).
    fn wait(&self, wait: Duration) -> Option<Option<String>> {
        let slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let (mut slot, _) = self
            .1
            .wait_timeout_while(slot, wait, |s| matches!(s, Slot::Waiting))
            .unwrap_or_else(|e| e.into_inner());
        match std::mem::replace(&mut *slot, Slot::Abandoned) {
            Slot::Done(answer) => Some(answer),
            _ => None,
        }
    }
}

/// A window the tracker was turned away from.
struct SlowSince {
    key: Key,
    since: Instant,
    /// The watcher put it in `ready` when [`SLOW_FALLBACK`] ran out.
    fired: bool,
}

/// What [`Late::begin`] decided for a request.
#[derive(Debug, PartialEq, Eq)]
enum Begin {
    /// An answer that was kept.
    Answer(Option<String>),
    /// Slow for [`SLOW_FALLBACK`]: resolve without the property store.
    Fallback,
    /// Not now: a read of this process is running, or every worker is busy and the queue is full.
    Slow,
    /// Read it on a new worker and wait [`AUMID_WAIT`] for it.
    Spawn,
    /// Waits in the queue for a worker; nobody waits for it.
    Queued,
}

/// Reads that outlive their asker, and the bookkeeping that keeps them bounded.
struct Late {
    /// Reads running or queued. A second request for the same process does not start another read (a hung app would
    /// pile up threads, and every window of it would hang the UI thread in turn).
    in_flight: Vec<Key>,
    /// Requests waiting for a worker, oldest first.
    queue: VecDeque<Key>,
    /// Worker threads alive.
    workers: usize,
    /// The answers, oldest first.
    answers: Vec<(Key, Option<String>)>,
    /// Windows with an answer, or a fallback due, that the tracker has not been told about.
    ready: Vec<Key>,
    /// Windows that were answered `Slow` and not yet resolved.
    slow: Vec<SlowSince>,
    /// Windows resolved by [`Begin::Fallback`] (with their process's AUMID or image): when their real answer arrives
    /// the tracker reads them again ([`Late::take_ready`]), so the window does not stay a second dock icon.
    fallbacks: Vec<Key>,
    /// The window and message that tell the tracker.
    notify: Option<(isize, u32)>,
    /// The watcher thread (it wakes the tracker when a slow window's time is up) is running.
    watching: bool,
}

impl Late {
    const fn new() -> Self {
        Self {
            in_flight: Vec::new(),
            queue: VecDeque::new(),
            workers: 0,
            answers: Vec::new(),
            ready: Vec::new(),
            slow: Vec::new(),
            fallbacks: Vec::new(),
            notify: None,
            watching: false,
        }
    }

    /// Decides a request for `key` at `now`. `consume`: the tracker asks (it takes the answer, queues, and counts the
    /// window as slow); otherwise it is a look that leaves everything as it is.
    fn begin(&mut self, key: Key, consume: bool, now: Instant) -> Begin {
        if let Some(i) = self.answers.iter().position(|(k, _)| *k == key) {
            if !consume {
                return Begin::Answer(self.answers[i].1.clone());
            }
            self.slow.retain(|s| s.key != key);
            self.ready.retain(|k| *k != key);
            self.fallbacks.retain(|k| *k != key);
            return Begin::Answer(self.answers.remove(i).1);
        }
        if self
            .slow
            .iter()
            .any(|s| s.key == key && now.saturating_duration_since(s.since) >= SLOW_FALLBACK)
        {
            if consume {
                self.slow.retain(|s| s.key != key);
                self.mark_fallback(key);
            }
            return Begin::Fallback;
        }
        if self.in_flight.iter().any(|k| k.1 == key.1) {
            if consume {
                self.mark_slow(key, now);
            }
            return Begin::Slow;
        }
        if self.workers < MAX_WORKERS {
            self.in_flight.push(key);
            self.workers += 1;
            return Begin::Spawn;
        }
        if !consume {
            return Begin::Slow;
        }
        self.mark_slow(key, now);
        if self.queue.len() < MAX_QUEUED {
            self.in_flight.push(key);
            self.queue.push_back(key);
            return Begin::Queued;
        }
        Begin::Slow
    }

    fn mark_slow(&mut self, key: Key, now: Instant) {
        if self.slow.iter().any(|s| s.key == key) {
            return;
        }
        if self.slow.len() >= SLOW_KEEP {
            self.slow.remove(0);
        }
        self.slow.push(SlowSince {
            key,
            since: now,
            fired: false,
        });
    }

    fn mark_fallback(&mut self, key: Key) {
        if self.fallbacks.contains(&key) {
            return;
        }
        if self.fallbacks.len() >= SLOW_KEEP {
            self.fallbacks.remove(0);
        }
        self.fallbacks.push(key);
    }

    /// `true` when the watcher must be started (and is then counted as running).
    fn want_watcher(&mut self) -> bool {
        let wanted = !self.watching && self.slow.iter().any(|s| !s.fired);
        self.watching |= wanted;
        wanted
    }

    /// Slow windows whose time is up are put in `ready`. Returns how long until the next one is due (`None`: none is
    /// waiting) and whether `ready` grew.
    fn expire(&mut self, now: Instant) -> (Option<Duration>, bool) {
        let mut next: Option<Duration> = None;
        let mut grew = false;
        for s in self.slow.iter_mut().filter(|s| !s.fired) {
            let age = now.saturating_duration_since(s.since);
            if age >= SLOW_FALLBACK {
                s.fired = true;
                if !self.ready.contains(&s.key) {
                    self.ready.push(s.key);
                    grew = true;
                }
            } else {
                let left = SLOW_FALLBACK - age;
                next = Some(next.map_or(left, |n| n.min(left)));
            }
        }
        (next, grew)
    }

    /// The worker is done with `key`: `delivered` is `Err(answer)` when the asker had given up. Returns whether
    /// `ready` grew.
    fn finished(&mut self, key: Key, delivered: Result<(), Option<String>>) -> bool {
        self.in_flight.retain(|k| *k != key);
        let mut grew = false;
        match delivered {
            Ok(()) => {
                // A look (names, menus) read a window the tracker had been turned away from: the look used the answer up,
                // so the tracker is still owed a turn for it.
                let was_slow = self.slow.iter().any(|s| s.key == key);
                self.slow.retain(|s| s.key != key);
                if was_slow && !self.ready.contains(&key) {
                    self.ready.push(key);
                    grew = true;
                }
            }
            Err(answer) => {
                self.answers.retain(|(k, _)| *k != key);
                self.answers.push((key, answer));
                if self.answers.len() > LATE_KEEP {
                    self.answers.remove(0);
                }
                if !self.ready.contains(&key) {
                    self.ready.push(key);
                    grew = true;
                }
            }
        }
        // Windows of the same process that were turned away while this read ran can ask for themselves now.
        let siblings: Vec<Key> = self
            .slow
            .iter()
            .map(|s| s.key)
            .filter(|k| {
                k.1 == key.1 && *k != key && !self.in_flight.contains(k) && !self.ready.contains(k)
            })
            .collect();
        grew |= !siblings.is_empty();
        // Their wait ends here: a read that times out again starts a new one (an old entry would end it early).
        self.slow.retain(|s| !siblings.contains(&s.key));
        self.ready.extend(siblings);
        grew
    }

    /// The windows the tracker is owed a turn for, each once; `true` for a window that was resolved by the fallback and
    /// whose real answer is kept now: the tracker reads it again, without the identity it has.
    fn take_ready(&mut self) -> Vec<(Hwnd, bool)> {
        let mut out: Vec<(Hwnd, bool)> = Vec::new();
        for key in std::mem::take(&mut self.ready) {
            let recheck =
                self.fallbacks.contains(&key) && self.answers.iter().any(|(k, _)| *k == key);
            if recheck {
                self.fallbacks.retain(|k| *k != key);
            }
            match out.iter_mut().find(|(h, _)| *h == key.0) {
                Some(e) => e.1 |= recheck,
                None => out.push((key.0, recheck)),
            }
        }
        out
    }

    /// A worker finished a read: the next queued request, or `None` (the worker ends and is no longer counted).
    fn next_job(&mut self) -> Option<Key> {
        let next = self.queue.pop_front();
        if next.is_none() {
            self.workers = self.workers.saturating_sub(1);
        }
        next
    }

    /// The window is gone: nothing about it is kept (a read that is running ends by itself).
    fn forget(&mut self, hwnd: isize) {
        self.answers.retain(|(k, _)| k.0 != hwnd);
        self.ready.retain(|k| k.0 != hwnd);
        self.slow.retain(|s| s.key.0 != hwnd);
        self.fallbacks.retain(|k| k.0 != hwnd);
        let dropped: Vec<Key> = self.queue.iter().copied().filter(|k| k.0 == hwnd).collect();
        self.queue.retain(|k| k.0 != hwnd);
        self.in_flight.retain(|k| !dropped.contains(k));
    }
}

static LATE: Mutex<Late> = Mutex::new(Late::new());

fn late() -> std::sync::MutexGuard<'static, Late> {
    LATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Where the tracker is told that a slow window answered (`hwnd` 0: nowhere).
pub(crate) fn set_notify(hwnd: isize, msg: u32) {
    late().notify = (hwnd != 0).then_some((hwnd, msg));
}

/// The windows that answered after their asker stopped waiting, or whose slow time ran out; the tracker asks again
/// ([`window_aumid_probe`] has the answer or the fallback). The flag is `true` for a window it already tracks under the
/// fallback identity: its real answer is kept now and must be read again even though the tracker knows the window.
pub(crate) fn take_ready() -> Vec<(Hwnd, bool)> {
    late().take_ready()
}

/// A window is gone: its kept answer and its wait are dropped.
pub(crate) fn forget(h: Hwnd) {
    late().forget(h);
}

fn tell(notify: Option<(isize, u32)>) {
    if let Some((hwnd, msg)) = notify {
        // SAFETY: a plain call; a window that is gone makes it fail, which is fine (the tracker looks at `ready` on
        // its next turn anyway).
        let _ = unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), msg, WPARAM(0), LPARAM(0)) };
    }
}

/// The worker's end: hand the answer over, or keep it for the next ask and tell the tracker.
fn finish(key: Key, meeting: &Meeting, answer: Option<String>) {
    let delivered = meeting.deliver(answer);
    // A window that closed while it was read has no use for the answer (and its destroy event may have been handled
    // already, so nothing else would drop it).
    // SAFETY: a plain call with a handle by value.
    let gone = !unsafe { IsWindow(Some(HWND(key.0 as *mut _))) }.as_bool();
    let notify = {
        let mut l = late();
        let grew = l.finished(key, delivered);
        if gone {
            l.forget(key.0);
        }
        (grew && !gone).then_some(l.notify).flatten()
    };
    tell(notify);
}

/// A worker thread: reads `first`, then whatever waits in the queue, then ends.
fn worker(first: (Key, Arc<Meeting>)) {
    // SAFETY: balanced below; the shell's property handlers expect an STA.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    worker_loop(first, |key| aumid(HWND(key.0 as *mut _)));
    if com {
        // SAFETY: pairs with the successful `CoInitializeEx` above.
        unsafe { CoUninitialize() };
    }
}

/// The worker's loop with the read passed in. A read that panics counts as "no answer": the request is settled, the
/// worker goes on, and the counts in [`Late`] stay right (a lost worker would hold a slot and its process's reads for
/// good).
fn worker_loop(first: (Key, Arc<Meeting>), read: impl Fn(Key) -> Option<String>) {
    let mut job = Some(first);
    while let Some((key, meeting)) = job {
        let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read(key)))
            .unwrap_or_else(|_| {
                log::error!("reading the AppUserModelID of window {:#x} panicked", key.0);
                None
            });
        finish(key, &meeting, answer);
        job = late()
            .next_job()
            .map(|k| (k, Arc::new(Meeting::abandoned())));
    }
}

/// Wakes the tracker when a slow window's [`SLOW_FALLBACK`] is up (nothing else would: a window that never answers
/// sends no event). One thread at most; it ends when no slow window waits.
fn watch() {
    loop {
        let (wait, notify) = {
            let mut l = late();
            let (wait, grew) = l.expire(Instant::now());
            l.watching = wait.is_some();
            (wait, grew.then_some(l.notify).flatten())
        };
        tell(notify);
        match wait {
            Some(d) => std::thread::sleep(d),
            None => return,
        }
    }
}

fn start_watcher() {
    if let Err(e) = std::thread::Builder::new()
        .name("dbb-aumid-watch".into())
        .spawn(watch)
    {
        log::warn!("identity watcher: {e}");
        late().watching = false;
    }
}

/// The tracker's read of the AUMID of a window: it takes a kept answer (used once). See [`probe`].
pub(crate) fn window_aumid_probe(h: HWND) -> Aumid {
    probe(h, true)
}

/// The AUMID of a window (its property, else its process's) read on a worker thread, waited for at most
/// [`AUMID_WAIT`] without pumping messages. The property store of another process's window answers through COM; asked
/// on the UI thread (an STA) a call that waits on a busy app runs a message loop, and our window procedure is entered
/// again inside the handler that asked. A read of the same process that is still running, or four reads running,
/// answers [`Aumid::Slow`] at once; `consume` is the tracker's (see [`Late::begin`]).
fn probe(h: HWND, consume: bool) -> Aumid {
    let pid = process_id(h);
    if pid == 0 {
        // The window is gone.
        return Aumid::Found(None);
    }
    let key: Key = (h.0 as isize, pid);
    let (begin, watch) = {
        let mut l = late();
        let begin = l.begin(key, consume, Instant::now());
        (begin, l.want_watcher())
    };
    if watch {
        start_watcher();
    }
    match begin {
        Begin::Answer(answer) => Aumid::Found(answer.or_else(|| process_aumid(pid))),
        Begin::Fallback => {
            log::warn!("window {:#x} (process {pid}) did not answer for its AppUserModelID in {} s; using its process's", key.0, SLOW_FALLBACK.as_secs());
            Aumid::Found(process_aumid(pid))
        }
        Begin::Slow | Begin::Queued => Aumid::Slow,
        Begin::Spawn => {
            let meeting = Arc::new(Meeting::new());
            let job = (key, meeting.clone());
            if let Err(e) = std::thread::Builder::new()
                .name("dbb-aumid".into())
                .spawn(move || worker(job))
            {
                log::warn!("identity worker: {e}");
                let mut l = late();
                l.in_flight.retain(|k| *k != key);
                l.workers = l.workers.saturating_sub(1);
                return Aumid::Slow;
            }
            match meeting.wait(AUMID_WAIT) {
                Some(answer) => Aumid::Found(answer.or_else(|| process_aumid(pid))),
                None => {
                    log::debug!("window {:#x} did not answer for its AppUserModelID in {} ms; reading it again when it does", key.0, AUMID_WAIT.as_millis());
                    if consume {
                        let watch = {
                            let mut l = late();
                            l.mark_slow(key, Instant::now());
                            l.want_watcher()
                        };
                        if watch {
                            start_watcher();
                        }
                    }
                    Aumid::Slow
                }
            }
        }
    }
}

/// The full image path of process `pid`, when it can be opened with limited rights.
pub(crate) fn image_path(pid: u32) -> Option<String> {
    // SAFETY: the handle is closed before returning; `buf` outlives the call and `len` is its capacity in units.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let r = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        r.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// Device name (`\\.\DISPLAY1`) of the monitor the window is mostly on.
pub fn monitor_device(h: Hwnd) -> Option<String> {
    // SAFETY: plain calls; `info` is a live local whose `cbSize` is set, as the call requires.
    unsafe {
        let m = MonitorFromWindow(hwnd(h), MONITOR_DEFAULTTONEAREST);
        if m.is_invalid() {
            return None;
        }
        let mut info = MONITORINFOEXW {
            monitorInfo: MONITORINFO {
                cbSize: size_of::<MONITORINFOEXW>() as u32,
                rcMonitor: RECT::default(),
                rcWork: RECT::default(),
                dwFlags: 0,
            },
            szDevice: [0; 32],
        };
        if !GetMonitorInfoW(m, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
            return None;
        }
        let len = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        Some(String::from_utf16_lossy(&info.szDevice[..len]))
    }
}

/// What the system says about the window, for the taskbar-button rule. `None` when the window is gone.
pub fn candidate(h: Hwnd, our_pid: u32) -> Option<Candidate> {
    let w = hwnd(h);
    // SAFETY: plain calls with a handle by value.
    unsafe {
        if !IsWindow(Some(w)).as_bool() {
            return None;
        }
        let visible = IsWindowVisible(w).as_bool();
        if !visible {
            // Nothing else matters: it does not count. Skip the other calls (hidden windows are most of the events).
            return Some(Candidate {
                visible,
                ..Default::default()
            });
        }
        let ex = GetWindowLongPtrW(w, GWL_EXSTYLE) as u32;
        Some(Candidate {
            visible,
            owned: GetWindow(w, GW_OWNER).is_ok_and(|o| !o.0.is_null()),
            appwindow: ex & WS_EX_APPWINDOW.0 != 0,
            toolwindow: ex & WS_EX_TOOLWINDOW.0 != 0,
            noactivate: ex & WS_EX_NOACTIVATE.0 != 0,
            cloaked: is_cloaked(w),
            ours: process_id(w) == our_pid,
            class: class_name(w),
        })
    }
}

/// The facts of a window that counts as a taskbar window; `None` when it is gone or does not count. `known` is
/// the identity the model already has: it is kept instead of asking the property store again (a window's app does
/// not change, and `HSHELL_REDRAW` arrives for every title change).
pub fn read(h: Hwnd, our_pid: u32, known: Option<&AppId>) -> Option<Facts> {
    if !candidate(h, our_pid)?.counts() {
        return None;
    }
    let w = hwnd(h);
    let id = match known {
        Some(id) => id.clone(),
        None => {
            let pid = process_id(w);
            // A window that is slow to answer does not count yet: giving it an identity from its image alone would
            // make it a second app next to its pin. The answer is read again when it arrives (`take_ready`).
            let Aumid::Found(aumid) = window_aumid_probe(w) else {
                return None;
            };
            resolve(
                aumid.as_deref(),
                image_path(pid).as_deref(),
                pid,
                &class_name(w),
            )
        }
    };
    // SAFETY: a plain call with a handle by value.
    let minimized = unsafe { IsIconic(w) }.as_bool();
    // A minimised window has no useful position (its restored one is not what `MonitorFromWindow` looks at).
    let monitor = if minimized { None } else { monitor_device(h) };
    Some(Facts {
        id,
        title: title(h),
        monitor,
        minimized,
    })
}

#[cfg(test)]
mod tests;
