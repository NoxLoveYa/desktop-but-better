//! The thin OS boundary (docs/taskbar-hide-restore.md 9.2). Logic reaches the OS only through [`Shell`].

use crate::Result;

#[cfg(windows)]
pub mod windows;

/// One taskbar window kept by discovery (5.1): the cache entry `{ hwnd, is_primary }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Taskbar {
    pub hwnd: isize,
    /// Class `Shell_TrayWnd` (owns the auto-hide setting); `Shell_SecondaryTrayWnd` is `false`.
    pub is_primary: bool,
}

pub trait Shell {
    /// Cached; refreshed when stale (5.1).
    fn taskbars(&mut self) -> &[Taskbar];
    /// Force a rebuild on the next call.
    fn invalidate(&mut self);
    fn is_visible(&self, t: &Taskbar) -> bool;
    fn is_hung(&self, t: &Taskbar) -> bool;
    /// `None` if there is no taskbar.
    fn autohide(&self) -> Option<bool>;
    fn set_autohide(&self, on: bool) -> Result<()>;
    fn hide_async(&self, t: &Taskbar) -> Result<()>;
    fn show_async(&self, t: &Taskbar) -> Result<()>;
    fn taskbar_is_foreground(&self) -> bool;
    fn move_focus_to_desktop(&self) -> Result<()>;
    /// Give the focus to the taskbar on the monitor of `point`, or the primary taskbar (3.6): explorer then keeps an
    /// auto-hidden taskbar slid in.
    fn focus_taskbar(&self, point: Option<crate::reveal::Point>) -> Result<()>;
    /// How the guard sees the foreground window now (3.6); nothing in the foreground is `Ignored`.
    fn foreground_surface(&self) -> crate::reveal::Surface;
}

/// Pixel rectangle (`RECT` without the OS type).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// One top-level window that looks like a taskbar (a class match), with the verdict of the 5.1 filter.
#[derive(Debug, Clone)]
pub struct TaskbarInfo {
    pub hwnd: isize,
    pub class: String,
    pub title: String,
    pub pid: u32,
    pub tid: u32,
    pub visible: bool,
    pub rect: Rect,
    /// `None`: kept as a taskbar. `Some(reason)`: dropped by the title or process check.
    pub rejected: Option<&'static str>,
}

#[derive(Debug, Clone)]
pub struct MonitorInfo {
    pub primary: bool,
    pub device: String,
    pub rc_monitor: Rect,
    pub rc_work: Rect,
}

/// A window picked by handle only (the foreground window).
#[derive(Debug, Clone)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub class: String,
    pub title: String,
    pub pid: u32,
}

/// Windows version from `RtlGetVersion` (14).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowsVersion {
    pub major: u32,
    pub minor: u32,
    pub build: u32,
}

/// Everything `dbb --diag` reads from the OS. Read-only: collecting it changes nothing on the desktop.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub version: Option<WindowsVersion>,
    /// `GetShellWindow()` (`Progman`), 0 when there is none.
    pub shell_hwnd: isize,
    pub shell_pid: Option<u32>,
    /// Every window of the two taskbar classes, kept or rejected.
    pub taskbars: Vec<TaskbarInfo>,
    /// Raw `ABM_GETSTATE` result.
    pub abm_state: usize,
    pub monitors: Vec<MonitorInfo>,
    pub foreground: Option<WindowInfo>,
    /// The single-instance mutex (`Local\desktop-but-better.dbb`) exists.
    pub instance_running: bool,
}

/// Collect a [`Snapshot`]. Read-only.
#[cfg(windows)]
pub fn snapshot() -> Result<Snapshot> {
    windows::snapshot()
}

#[cfg(not(windows))]
pub fn snapshot() -> Result<Snapshot> {
    Err(crate::Error::NotImplemented("snapshot (Windows only)"))
}

/// Monotonic milliseconds for `policy` (`GetTickCount64`).
#[cfg(windows)]
pub fn now_ms() -> u64 {
    windows::now_ms()
}

#[cfg(not(windows))]
pub fn now_ms() -> u64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Creation time (`FILETIME` as u64) of the live process `pid`; `None` if it is gone or cannot be queried (6.1).
#[cfg(windows)]
pub fn process_created(pid: u32) -> Option<u64> {
    windows::process_created(pid)
}

#[cfg(not(windows))]
pub fn process_created(_pid: u32) -> Option<u64> {
    None
}

/// The single-instance mutex exists (probe only, never creates it).
#[cfg(windows)]
pub fn instance_running() -> bool {
    windows::instance_running()
}

#[cfg(not(windows))]
pub fn instance_running() -> bool {
    false
}

/// Make `println!` reach the console that started a GUI-subsystem build (release `dbb.exe`). No-op elsewhere.
#[cfg(windows)]
pub fn attach_parent_console() {
    windows::attach_parent_console();
}

#[cfg(not(windows))]
pub fn attach_parent_console() {}
