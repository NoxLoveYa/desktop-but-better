//! The life of one stack popover as the dock sees it (`docs/dock-extras.md` 4.2, 4.7), pure.
//!
//! A click makes a session: the popover is **asked for** (`Asked`), the app opens it on its next turn (`Open`), and it ends
//! when the popover is gone. The dock is held up (an auto-hiding one stays) from the click to the end, the folder's change
//! watch exists only while the popover is open, and a listing is delivered to the popover however far it got.

use std::path::PathBuf;

/// How far the popover got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Submitted, not on the screen yet (the app opens it on its next turn).
    Asked,
    /// On the screen: the folder is watched.
    Open,
}

/// What looking at the popover changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observed {
    Same,
    /// The popover came up: watch the folder.
    Opened,
    /// The popover is gone, or it never came: let the dock go, drop the watch.
    Closed,
}

/// Where a listing goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// The open popover swaps it in (`popover::stack::update`).
    Update,
    /// The popover is not open yet: it opens with this listing (`popover::stack::submit` again).
    Resubmit,
    /// Nobody waits for it (an older request, another stack, a closed popover).
    Drop,
}

/// One stack popover, from the click.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    /// The stack (`dock.stacks[i]`).
    pub index: usize,
    pub folder: PathBuf,
    /// The header: the stack's label.
    pub name: String,
    /// The listing the worker was last asked for; an answer of another ticket is stale.
    ticket: u64,
    phase: Phase,
}

impl Session {
    /// A click on stack `index`: the popover is asked for, listing `ticket` is on its way.
    pub fn new(index: usize, folder: PathBuf, name: String, ticket: u64) -> Self {
        Self {
            index,
            folder,
            name,
            ticket,
            phase: Phase::Asked,
        }
    }

    /// The folder is watched: only while the popover is on the screen.
    pub fn watches(&self) -> bool {
        self.phase == Phase::Open
    }

    #[cfg(test)]
    pub fn ticket(&self) -> u64 {
        self.ticket
    }

    /// Another listing is asked for (a change of the folder): its ticket is the one that counts from now on.
    pub fn relist(&mut self, ticket: u64) {
        self.ticket = ticket;
    }

    /// Looks at the popover: `open` is `popover::stack::is_open()`; `attempted` says the app has just tried to open it
    /// (so a popover that is still not there never came). Before the attempt an unopened popover is only late.
    pub fn observe(&mut self, open: bool, attempted: bool) -> Observed {
        match (self.phase, open) {
            (Phase::Asked, true) => {
                self.phase = Phase::Open;
                Observed::Opened
            }
            (Phase::Asked, false) if attempted => Observed::Closed,
            (Phase::Open, false) => Observed::Closed,
            _ => Observed::Same,
        }
    }

    /// Where an answer of listing `ticket` goes.
    pub fn deliver(&self, ticket: u64, open: bool) -> Delivery {
        match (ticket == self.ticket, self.phase, open) {
            (false, ..) => Delivery::Drop,
            (true, Phase::Open, true) => Delivery::Update,
            (true, Phase::Asked, false) => Delivery::Resubmit,
            // An open popover that this session has not seen come up yet is open all the same.
            (true, Phase::Asked, true) => Delivery::Update,
            (true, Phase::Open, false) => Delivery::Drop,
        }
    }
}

#[cfg(test)]
mod tests;
