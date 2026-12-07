//! What an activation reports: the steps it took, in order, and how each ended (the log text of the ladder).

use std::fmt;

use super::{Os, Way};
use crate::inject::Held;

/// Whose thread an attach joined.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Join {
    /// The thread of the foreground window (another program's, a game's too).
    Front,
    /// The thread of the target, when no other program is in front.
    Target,
}

/// How one attach ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Joined {
    Taken,
    /// `AttachThreadInput` itself failed (an elevated thread: User Interface Privilege Isolation).
    NotAttached,
    /// Attached, and the foreground was refused (the last error).
    Refused(u32),
}

/// Why no attach was tried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    /// The foreground window's thread does not answer: joining it would stall ours.
    FrontHung,
    /// The foreground window does not answer a message in time (asked on a thread that may wait).
    FrontSilent,
    /// The foreground window's thread is not joined from a thread that must not wait (the UI thread): the attach could
    /// stall it, and without an attach the keys go straight on.
    UiThread,
    /// The target's thread does not answer.
    TargetHung,
    /// No thread to join (none in front, and the target is on ours).
    NoThread,
}

/// One step, for the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Restore {
        queued: bool,
        /// `SW_RESTORE` (entitled) rather than `SW_SHOWNOACTIVATE`.
        activate: bool,
    },
    /// `None`: it took the foreground; else the last error.
    Plain {
        error: Option<u32>,
    },
    /// Other input since the click: nothing beyond the plain call is made.
    NotEntitled,
    NoJoin(Skip),
    Join {
        join: Join,
        thread: u32,
        outcome: Joined,
        detach_failed: bool,
    },
    /// A held Shift, Ctrl or Win: no keys, so no shortcut is made with the user's.
    KeysHeld(Held),
    Inject {
        /// Alt was already held: only the unassigned key was tapped.
        alt_held: bool,
        sent: bool,
        taken: bool,
    },
    Raise {
        queued: bool,
    },
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Step::Restore { queued, activate } => write!(
                f,
                "restore{} {}",
                if *activate { "" } else { " without activation" },
                if *queued { "queued" } else { "refused" }
            ),
            Step::Plain { error: None } => f.write_str("plain ok"),
            Step::Plain { error: Some(e) } => write!(f, "plain refused (error {e})"),
            Step::NotEntitled => f.write_str("other input since: nothing beyond the plain call"),
            Step::NoJoin(why) => write!(
                f,
                "no attach: {}",
                match why {
                    Skip::FrontHung => "front thread hung",
                    Skip::FrontSilent => "front window does not answer",
                    Skip::UiThread => "the UI thread does not join the front thread",
                    Skip::TargetHung => "target hung",
                    Skip::NoThread => "no thread to join",
                }
            ),
            Step::Join {
                join,
                thread,
                outcome,
                detach_failed,
            } => {
                let what = match join {
                    Join::Front => "front",
                    Join::Target => "target",
                };
                let result = match outcome {
                    Joined::Taken => "taken".to_string(),
                    Joined::NotAttached => "not attached".to_string(),
                    Joined::Refused(e) => format!("refused (error {e})"),
                };
                let left = if *detach_failed {
                    " (detach failed)"
                } else {
                    ""
                };
                write!(f, "attach {what} thread {thread}: {result}{left}")
            }
            Step::KeysHeld(held) => write!(f, "no keys: {held} held"),
            Step::Inject {
                alt_held,
                sent,
                taken,
            } => write!(
                f,
                "inject {}: {}, plain {}",
                if *alt_held { "key tap" } else { "Alt tap" },
                if *sent { "sent" } else { "not sent" },
                if *taken { "taken" } else { "refused" }
            ),
            Step::Raise { queued } => write!(
                f,
                "z-order raise without activation: {}",
                if *queued { "queued" } else { "refused" }
            ),
        }
    }
}

/// What an activation did: the steps in order, and how it ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub way: Way,
    /// The foreground window before the first call, and after the last.
    pub before: String,
    pub after: String,
    pub steps: Vec<Step>,
}

impl Report {
    pub(super) fn new(before: String) -> Self {
        Report {
            way: Way::Failed,
            after: before.clone(),
            before,
            steps: Vec::with_capacity(5),
        }
    }

    pub(super) fn close<O: Os>(mut self, os: &mut O, way: Way) -> Self {
        self.way = way;
        let front = os.foreground();
        self.after = os.describe(front);
        self
    }

    /// The steps for the log line: `front before .., step; step; front after ..`.
    pub fn describe(&self) -> String {
        let mut s = format!("front before {}", self.before);
        for step in &self.steps {
            s.push_str("; ");
            s.push_str(&step.to_string());
        }
        s.push_str(&format!("; front after {}", self.after));
        s
    }
}
