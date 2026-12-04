//! The thin OS boundary (docs/taskbar-hide-restore.md 9.2). Logic reaches the OS only through [`Shell`].

use crate::Result;

#[cfg(windows)]
pub mod windows;

/// One taskbar window. Placeholder until build step 4 (discovery, 5.1) adds class, pid, tid and monitor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Taskbar {
    pub hwnd: isize,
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
}
