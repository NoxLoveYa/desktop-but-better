//! Which app a window belongs to, and the facts the model needs about a window (docs/shell-design.md 6.2).
//!
//! Identity is the AppUserModelID of the window's property store, else the process image path
//! (`QueryFullProcessImageNameW`), else the process id. [`resolve`] is the pure rule; the rest reads the system.
//! Every call takes a window handle by value and treats a vanished window as "no answer".

use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use windows::{
    core::PWSTR,
    Win32::{
        Foundation::{CloseHandle, ERROR_SUCCESS, HWND, LPARAM, RECT, WPARAM},
        Graphics::{
            Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
            Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST},
        },
        Storage::{EnhancedStorage::PKEY_AppUserModel_ID, Packaging::Appx::GetApplicationUserModelId},
        System::{
            Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, StructuredStorage::PropVariantToStringAlloc, COINIT_APARTMENTTHREADED},
            Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION},
        },
        UI::{
            Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
            WindowsAndMessaging::{
                GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
                IsWindowVisible, PostMessageW, GWL_EXSTYLE, GW_OWNER, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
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

/// The window's title (empty when it has none or is gone).
pub fn title(h: Hwnd) -> String {
    let mut buf = [0u16; TITLE_UNITS];
    // SAFETY: `buf` is a live local slice the call writes into.
    let n = unsafe { GetWindowTextW(hwnd(h), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn is_cloaked(h: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: `cloaked` is a live local and the size passed is that of a `u32`, which is what the attribute writes.
    let r = unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), size_of::<u32>() as u32) };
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
/// calling thread for long and never pumps its messages ([`window_aumid_probe`]); a window that is too slow to answer
/// has its process's AUMID, if any.
pub(crate) fn window_aumid(h: HWND) -> Option<String> {
    match window_aumid_probe(h) {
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
    /// the tracker is told ([`set_notify`], [`take_ready`]).
    Slow,
}

/// How long the calling thread waits for the property store of a window.
const AUMID_WAIT: Duration = Duration::from_millis(150);
/// Answers kept for windows whose caller stopped waiting.
const LATE_KEEP: usize = 64;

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
        let (mut slot, _) = self.1.wait_timeout_while(slot, wait, |s| matches!(s, Slot::Waiting)).unwrap_or_else(|e| e.into_inner());
        match std::mem::replace(&mut *slot, Slot::Abandoned) {
            Slot::Done(answer) => Some(answer),
            _ => None,
        }
    }
}

/// What came after its asker stopped waiting.
struct Late {
    /// Windows with a read under way: a second ask does not start another read (a hung app would pile up threads).
    in_flight: Vec<isize>,
    /// The answers, oldest first.
    answers: Vec<(isize, Option<String>)>,
    /// Windows with an answer the tracker has not been told about.
    ready: Vec<isize>,
    /// The window and message that tell the tracker.
    notify: Option<(isize, u32)>,
}

static LATE: Mutex<Late> = Mutex::new(Late { in_flight: Vec::new(), answers: Vec::new(), ready: Vec::new(), notify: None });

fn late() -> std::sync::MutexGuard<'static, Late> {
    LATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Where the tracker is told that a slow window answered (`hwnd` 0: nowhere).
pub(crate) fn set_notify(hwnd: isize, msg: u32) {
    late().notify = (hwnd != 0).then_some((hwnd, msg));
}

/// The windows that answered after their asker stopped waiting; ask again ([`window_aumid_probe`] has the answer).
pub(crate) fn take_ready() -> Vec<Hwnd> {
    std::mem::take(&mut late().ready)
}

/// The worker's end: hand the answer over, or keep it for the next ask and tell the tracker.
fn finish(key: isize, meeting: &Meeting, answer: Option<String>) {
    let delivered = meeting.deliver(answer);
    let notify = {
        let mut l = late();
        l.in_flight.retain(|k| *k != key);
        let Err(answer) = delivered else { return };
        l.answers.push((key, answer));
        if l.answers.len() > LATE_KEEP {
            l.answers.remove(0);
        }
        if !l.ready.contains(&key) {
            l.ready.push(key);
        }
        l.notify
    };
    if let Some((hwnd, msg)) = notify {
        // SAFETY: a plain call; a window that is gone makes it fail, which is fine.
        let _ = unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), msg, WPARAM(0), LPARAM(0)) };
    }
}

/// The AUMID of a window (its property, else its process's) read on a worker thread of its own, waited for at most
/// [`AUMID_WAIT`] without pumping messages. The property store of another process's window answers through COM; asked
/// on the UI thread (an STA) a call that waits on a busy app runs a message loop, and our window procedure is entered
/// again inside the handler that asked.
pub(crate) fn window_aumid_probe(h: HWND) -> Aumid {
    let key = h.0 as isize;
    {
        let mut l = late();
        if let Some(i) = l.answers.iter().position(|(k, _)| *k == key) {
            let (_, answer) = l.answers.remove(i);
            drop(l);
            return Aumid::Found(answer.or_else(|| process_aumid(process_id(h))));
        }
        if l.in_flight.contains(&key) {
            return Aumid::Slow;
        }
        l.in_flight.push(key);
    }
    let meeting = Arc::new(Meeting::new());
    let worker = meeting.clone();
    let spawned = std::thread::Builder::new().name("dbb-aumid".into()).spawn(move || {
        // SAFETY: balanced below; the shell's property handlers expect an STA.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        let answer = aumid(HWND(key as *mut _));
        if com {
            // SAFETY: pairs with the successful `CoInitializeEx` above.
            unsafe { CoUninitialize() };
        }
        finish(key, &worker, answer);
    });
    if let Err(e) = spawned {
        log::warn!("identity worker: {e}");
        late().in_flight.retain(|k| *k != key);
        return Aumid::Slow;
    }
    match meeting.wait(AUMID_WAIT) {
        Some(answer) => Aumid::Found(answer.or_else(|| process_aumid(process_id(h)))),
        None => {
            log::debug!("window {key:#x} did not answer for its AppUserModelID in {} ms; reading it again when it does", AUMID_WAIT.as_millis());
            Aumid::Slow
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
        let r = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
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
            monitorInfo: MONITORINFO { cbSize: size_of::<MONITORINFOEXW>() as u32, rcMonitor: RECT::default(), rcWork: RECT::default(), dwFlags: 0 },
            szDevice: [0; 32],
        };
        if !GetMonitorInfoW(m, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
            return None;
        }
        let len = info.szDevice.iter().position(|&c| c == 0).unwrap_or(info.szDevice.len());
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
            return Some(Candidate { visible, ..Default::default() });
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
            let Aumid::Found(aumid) = window_aumid_probe(w) else { return None };
            resolve(aumid.as_deref(), image_path(pid).as_deref(), pid, &class_name(w))
        }
    };
    // SAFETY: a plain call with a handle by value.
    let minimized = unsafe { IsIconic(w) }.as_bool();
    // A minimised window has no useful position (its restored one is not what `MonitorFromWindow` looks at).
    let monitor = if minimized { None } else { monitor_device(h) };
    Some(Facts { id, title: title(h), monitor, minimized })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_aumid_wins_over_the_path() {
        assert_eq!(resolve(Some("Foo.Bar"), Some("C:\\x.exe"), 7, "Foo"), AppId::Aumid("foo.bar".into()));
    }

    #[test]
    fn the_path_is_used_without_an_aumid_or_with_an_empty_one() {
        assert_eq!(resolve(None, Some("C:\\X.EXE"), 7, ""), AppId::Path("c:\\x.exe".into()));
        assert_eq!(resolve(Some("  "), Some("C:\\X.EXE"), 7, ""), AppId::Path("c:\\x.exe".into()));
    }

    #[test]
    fn the_process_is_the_last_resort() {
        assert_eq!(resolve(None, None, 7, ""), AppId::Process(7));
        assert_eq!(resolve(Some(""), Some(""), 7, ""), AppId::Process(7));
    }

    #[test]
    fn an_explorer_folder_window_is_file_explorer_whatever_it_reports() {
        let exe = Some(r"C:\Windows\explorer.exe");
        for class in ["CabinetWClass", "ExploreWClass"] {
            for aumid in [None, Some(""), Some("Microsoft.Windows.Explorer"), Some("{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\explorer.exe")] {
                assert_eq!(resolve(aumid, exe, 7, class), AppId::explorer(), "{class} {aumid:?}");
            }
        }
        // The class alone is not enough: the image must be explorer.exe.
        assert_eq!(resolve(None, Some(r"C:\x\other.exe"), 7, "CabinetWClass"), AppId::Path(r"c:\x\other.exe".into()));
        assert_eq!(resolve(None, None, 7, "CabinetWClass"), AppId::Process(7));
        // Other windows of explorer.exe (the desktop, popups) keep their image identity.
        assert_eq!(resolve(None, exe, 7, "Progman"), AppId::Path(r"c:\windows\explorer.exe".into()));
        assert_eq!(resolve(None, exe, 7, "#32770"), AppId::Path(r"c:\windows\explorer.exe".into()));
    }

    #[test]
    fn a_window_that_is_gone_has_no_facts() {
        assert!(candidate(1, 0).is_none());
        assert!(read(1, 0, None).is_none());
        assert_eq!(title(1), "");
        assert!(image_path(0xFFFF_FFF0).is_none());
    }

    /// Read-only dump of every top-level window of a process whose image path contains `DBB_DIAG_EXE` (default
    /// `WindowsApps`): class, title, styles, AUMID, cloaking, and what `resolve` makes of it.
    /// `cargo test -p dbb-shell windows_dry_run -- --ignored --nocapture`
    #[test]
    #[ignore = "reads the windows of this PC"]
    fn windows_dry_run() {
        use windows::Win32::{
            Foundation::LPARAM,
            System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED},
            UI::WindowsAndMessaging::EnumWindows,
        };
        unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> windows::core::BOOL {
            // SAFETY: `lp` is the `&mut Vec<isize>` below, alive for the whole call.
            unsafe { &mut *(lp.0 as *mut Vec<isize>) }.push(h.0 as isize);
            windows::core::BOOL(1)
        }
        let needle = std::env::var("DBB_DIAG_EXE").unwrap_or_else(|_| "WindowsApps".into()).to_lowercase();
        // SAFETY: COM for the property store; never uninitialised (the test process ends).
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let mut list: Vec<isize> = Vec::new();
        // SAFETY: the callback only pushes into `list`.
        let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut list as *mut Vec<isize> as isize)) };
        for h in list {
            let w = hwnd(h);
            let pid = process_id(w);
            let Some(image) = image_path(pid) else { continue };
            if !image.to_lowercase().contains(&needle) {
                continue;
            }
            let cand = candidate(h, 0).unwrap_or_default();
            let class = class_name(w);
            let (a, proc_a) = (aumid(w), process_aumid(pid));
            let a = a.or_else(|| proc_a.clone());
            // SAFETY: plain calls.
            let (owner, ex) = unsafe { (GetWindow(w, GW_OWNER).map(|o| o.0 as isize).unwrap_or(0), GetWindowLongPtrW(w, GWL_EXSTYLE) as u32) };
            println!(
                "hwnd={h:#x} pid={pid} class={class:?} title={:?} visible={} cloaked={} owner={owner:#x} ex={ex:#x} counts={}\n    image={image}\n    window aumid={:?} process aumid={proc_a:?}\n    resolve={:?}",
                title(h),
                cand.visible,
                cand.cloaked,
                cand.counts(),
                aumid(w),
                resolve(a.as_deref(), Some(&image), pid, &class),
            );
        }
    }

    #[test]
    fn an_answer_in_time_is_taken() {
        let m = Arc::new(Meeting::new());
        let worker = m.clone();
        let t = std::thread::spawn(move || assert!(worker.deliver(Some("A!B".into())).is_ok()));
        assert_eq!(m.wait(Duration::from_secs(5)), Some(Some("A!B".to_string())));
        t.join().unwrap();
    }

    #[test]
    fn an_answer_that_comes_after_the_asker_gave_up_goes_to_the_late_store_and_is_read_once() {
        const KEY: isize = 0x7E57_0001;
        let m = Meeting::new();
        assert_eq!(m.wait(Duration::from_millis(5)), None, "no answer: the asker gives up");
        late().in_flight.push(KEY);
        finish(KEY, &m, Some("Late!App".into()));
        assert!(!late().in_flight.contains(&KEY));
        assert!(take_ready().contains(&KEY), "the tracker is told");
        // The next ask finds the answer without reading the window again.
        assert_eq!(window_aumid_probe(HWND(KEY as *mut _)), Aumid::Found(Some("Late!App".into())));
        assert!(!late().answers.iter().any(|(k, _)| *k == KEY), "an answer is used once");
    }

    #[test]
    fn a_read_that_is_under_way_is_not_started_again() {
        const KEY: isize = 0x7E57_0002;
        late().in_flight.push(KEY);
        assert_eq!(window_aumid_probe(HWND(KEY as *mut _)), Aumid::Slow);
        late().in_flight.retain(|k| *k != KEY);
    }

    #[test]
    fn a_window_that_is_gone_answers_at_once_with_no_aumid() {
        let t = std::time::Instant::now();
        assert_eq!(window_aumid_probe(HWND(0x7E57_0003 as *mut _)), Aumid::Found(None));
        assert!(t.elapsed() < AUMID_WAIT);
    }

    #[test]
    fn a_classic_process_has_no_package_aumid() {
        assert_eq!(process_aumid(std::process::id()), None);
        assert_eq!(process_aumid(0xFFFF_FFF0), None);
    }

    #[test]
    fn our_own_process_has_an_image_path() {
        let p = image_path(std::process::id()).expect("own image path");
        assert!(p.to_lowercase().ends_with(".exe"));
    }
}
