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
}

#[cfg(test)]
mod tests;
