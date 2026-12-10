//! What the user asked for: the launch target, the power actions and the intents the panel hands to the shell
//! (`docs/start-launcher.md` §10).

use crate::catalog::Tile;

/// What Enter opens.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    /// An AUMID or an apps-folder id.
    AppsFolder(String),
    /// A file or a parsing name.
    Path(String),
    /// An `ms-settings:` URI.
    Uri(String),
}

/// A power or session action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    Lock,
    Sleep,
    SignOut,
    Restart,
    ShutDown,
    UpdateRestart,
    UpdateShutDown,
}

impl Power {
    /// Whether the first Enter only arms the action (it ends the session or loses work); lock and sleep run at once.
    pub const fn arms_first(self) -> bool {
        !matches!(self, Power::Lock | Power::Sleep)
    }
}

/// Which pin list a pin belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinList {
    Launcher,
    Dock,
}

/// One process: its id and its creation time, so a reused pid is never ended by mistake (`launcher-extras.md` §3.3.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcRef {
    pub pid: u32,
    /// FILETIME.
    pub created: u64,
}

/// A read the model asks the shell for when a command mode is entered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// The process list of the kill mode.
    Processes,
    /// The program names of the run mode's completions.
    RunWords,
}

/// What the panel asks the shell to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Intent {
    Open {
        key: String,
        launch: Target,
    },
    /// Select in Explorer.
    Locate {
        path: String,
    },
    RunAsAdmin {
        path: String,
    },
    Copy {
        text: String,
    },
    Power(Power),
    WindowsStart,
    AccountSettings,
    SetPin {
        list: PinList,
        tile: Tile,
        on: bool,
    },
    MovePin {
        from: usize,
        to: usize,
    },
    /// A usage record (§4.1); never for files.
    Picked {
        query: String,
        key: String,
    },
    /// For the files worker (§4.2).
    FileQuery {
        generation: u64,
        sql: String,
    },
    /// Bring a window to the front. The panel runs it in its handler, never the link (§2.4).
    Switch {
        hwnd: i64,
    },
    /// Post a close to a window; the panel stays open.
    CloseWindow {
        hwnd: i64,
    },
    /// Run a typed line (§3.2).
    Run {
        line: String,
        admin: bool,
    },
    /// Drop a line from the run history.
    ForgetRun {
        line: String,
    },
    /// End processes; `force` ends them at once (§3.3.3).
    EndProcesses {
        procs: Vec<ProcRef>,
        force: bool,
    },
    /// End elevated processes through a `runas` taskkill (§3.3.3).
    EndElevated {
        procs: Vec<ProcRef>,
    },
    /// Open a web search; only from `web::url`.
    OpenUrl {
        url: String,
    },
    /// A read for the shell, at most once per mode entry.
    Need(Need),
}

#[cfg(test)]
mod tests;
