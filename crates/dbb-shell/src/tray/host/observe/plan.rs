//! The hook's lifecycle decisions (pure).

use std::fmt;

/// Why the hook is not installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    /// dbb's own token is elevated: explorer (medium) could not send to our window without `ChangeWindowMessageFilterEx`,
    /// which we do not want to open.
    Elevated,
    /// A test host without a thread to hook.
    Isolated,
    /// Explorer has no tray window to hook (starting, restarting): `TaskbarCreated` follows later.
    NoExplorerTray,
}

impl fmt::Display for Skip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Elevated => "dbb runs elevated: explorer could not report to its window",
            Self::Isolated => "an isolated host",
            Self::NoExplorerTray => "explorer has no tray window yet",
        })
    }
}

/// What the `hook` step does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    Install { tid: u32 },
    Skip(Skip),
}

/// Decides the start. `elevated`: our token is. `isolated`: a test host, which hooks only the thread a test names
/// (`test_thread`). `tray_tid`: the thread of explorer's `Shell_TrayWnd` (0: none).
pub fn plan(elevated: bool, isolated: bool, test_thread: Option<u32>, tray_tid: u32) -> Plan {
    if elevated {
        return Plan::Skip(Skip::Elevated);
    }
    if isolated {
        return match test_thread.filter(|t| *t != 0) {
            Some(tid) => Plan::Install { tid },
            None => Plan::Skip(Skip::Isolated),
        };
    }
    if tray_tid == 0 {
        Plan::Skip(Skip::NoExplorerTray)
    } else {
        Plan::Install { tid: tray_tid }
    }
}

/// What the observer does when it is told explorer may have changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Follow {
    /// The hook is on the thread that is explorer's tray thread now (or there is none to hook): nothing to do.
    Keep,
    /// Another thread owns the tray window now: the old hook died with the old thread; install on `tid`.
    Install { tid: u32 },
}

/// A tray window and its thread, `(window, thread)`; `(0, 0)` is none.
pub type Tray = (isize, u32);

/// `hooked`: the tray window and thread the hook is on. `now`: explorer's tray window and its thread now. An explorer restart
/// gives the tray window a new thread, and a new window even when a thread id is reused, so a change of either is a new
/// explorer; a lookup that finds nothing keeps what there is.
pub fn follow(hooked: Tray, now: Tray) -> Follow {
    if now.1 != 0 && now != hooked {
        Follow::Install { tid: now.1 }
    } else {
        Follow::Keep
    }
}
