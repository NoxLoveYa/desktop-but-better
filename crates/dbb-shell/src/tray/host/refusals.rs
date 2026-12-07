//! The windows that refused a `TaskbarCreated` (pure: the collector and the words of the log line).
//!
//! `TaskbarCreated` is a registered message; a process of a higher integrity level (an elevated app, a SYSTEM service's
//! window) drops it unless it opened the message with `ChangeWindowMessageFilterEx` (UIPI). `SendNotifyMessageW` reports that
//! with `ERROR_ACCESS_DENIED`, where `PostMessageW` through `EnumWindows` used to leave it unseen: the broadcast line now says
//! how many windows refused and which programs they belong to.

use windows::core::HRESULT;
use windows::Win32::Foundation::E_ACCESSDENIED;

/// Programs named in the log line at most (the count has all of them).
pub const MAX_NAMED: usize = 8;

/// The refusals of one broadcast: how many windows, and the processes of the first [`MAX_NAMED`] distinct programs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Refusals {
    windows: u32,
    pids: Vec<u32>,
    /// More distinct processes refused than are named.
    more: bool,
}

/// Whether the error of a failed `SendNotifyMessageW` is the refusal of UIPI (`ERROR_ACCESS_DENIED`). A window that went away
/// meanwhile fails otherwise and is not a refusal.
pub fn is_uipi_refusal(code: HRESULT) -> bool {
    code == E_ACCESSDENIED
}

impl Refusals {
    /// One window of process `pid` refused.
    pub fn note(&mut self, pid: u32) {
        self.windows += 1;
        if self.pids.contains(&pid) {
            return;
        }
        if self.pids.len() < MAX_NAMED {
            self.pids.push(pid);
        } else {
            self.more = true;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.windows == 0
    }

    #[cfg(test)]
    pub fn windows(&self) -> u32 {
        self.windows
    }

    /// The processes named (at most [`MAX_NAMED`]), in the order their first window refused.
    #[cfg(test)]
    pub fn pids(&self) -> &[u32] {
        &self.pids
    }

    /// `3 refused by UIPI (pid 5 (a.exe), pid 6 (b.exe))`; empty when no window refused. `who` names a process.
    pub fn describe(&self, who: impl Fn(u32) -> String) -> String {
        if self.is_empty() {
            return String::new();
        }
        let mut names: Vec<String> = self.pids.iter().map(|p| who(*p)).collect();
        if self.more {
            names.push("…".to_owned());
        }
        format!("{} refused by UIPI ({})", self.windows, names.join(", "))
    }
}
