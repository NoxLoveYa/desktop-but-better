//! The ladder itself (see the crate docs). Pure: every call to Windows is a method of [`Os`], so the order of the steps, the
//! checks between them, the attach and detach pairing and the report are tested with a fake.
//!
//! The ladder has two halves so a caller that must not wait can split it: [`first`] (the restore and the plain call: no
//! pause, one check) and [`finish`] (the attach, the injection and the z-order raise, with the bounded waits). [`run`] is
//! both. dbb-shell makes the first half on its UI thread and the second on a thread of its own; the admin helper runs it
//! whole.

use std::fmt;

use crate::inject::Held;

/// A window handle as a number.
pub type Hwnd = isize;

/// How many 1 ms pauses one step may wait for the foreground to change.
pub const WAIT_TICKS: u32 = 10;

/// How an activation ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// The plain `SetForegroundWindow` was enough (or the restore brought the window forward).
    Plain,
    /// Our thread shared the input state of the foreground window's thread for the call.
    Attached,
    /// Our thread shared the input state of the target's own thread (no other program in front).
    AttachedTarget,
    /// The key sequence of the last step, then the plain call.
    Injected,
    /// No step took the foreground: the window was only put on top of the z-order, without activation.
    Raised,
    /// Nothing worked, or nothing more was allowed.
    Failed,
}

impl Way {
    /// The target is the foreground window.
    pub fn took_foreground(self) -> bool {
        matches!(
            self,
            Way::Plain | Way::Attached | Way::AttachedTarget | Way::Injected
        )
    }
}

/// The calls of the ladder. `WinOs` makes them; the tests have a fake. None of them waits for another process.
pub trait Os {
    /// `GetForegroundWindow`, 0 for none.
    fn foreground(&mut self) -> Hwnd;
    /// A window for the log: its handle, and whose it is.
    fn describe(&mut self, w: Hwnd) -> String {
        format!("{w:#x}")
    }
    /// The calling thread's id.
    fn current_thread(&mut self) -> u32;
    /// The thread of a window, 0 for none.
    fn thread_of(&mut self, w: Hwnd) -> u32;
    /// `IsHungAppWindow`.
    fn hung(&mut self, w: Hwnd) -> bool;
    /// `IsIconic`.
    fn minimized(&mut self, w: Hwnd) -> bool;
    /// `w` belongs to this process.
    fn own(&mut self, w: Hwnd) -> bool;
    /// The window answers a message within a short time (`SendMessageTimeoutW(WM_NULL, SMTO_ABORTIFHUNG)`): it is not
    /// stuck in a call. Asked only on a thread that must not wait, before joining the front thread. Windows that are
    /// never asked (the helper's fakes) answer.
    fn responds(&mut self, _w: Hwnd) -> bool {
        true
    }
    /// `ShowWindowAsync` on a minimised window: `SW_RESTORE` when `activate` (the activation is entitled: the window
    /// comes back to maximised if it was, and takes the foreground), else `SW_SHOWNOACTIVATE`, so a refused foreground
    /// does not flash the taskbar button. Whether it was queued.
    fn restore(&mut self, w: Hwnd, activate: bool) -> bool;
    /// `SetForegroundWindow`, then whether `w` is the foreground window: `Err` with the last error when it is not.
    fn set_foreground(&mut self, w: Hwnd) -> Result<(), u32>;
    /// `AttachThreadInput(current, other, true)`.
    fn attach(&mut self, other: u32) -> bool;
    /// `AttachThreadInput(current, other, false)`.
    fn detach(&mut self, other: u32) -> bool;
    /// `BringWindowToTop`.
    fn to_top(&mut self, w: Hwnd);
    /// The modifier keys the user holds down now (`GetAsyncKeyState`). Nothing by default (the fakes).
    fn modifiers(&mut self) -> Held {
        Held::default()
    }
    /// The key sequence of the last step ([`crate::inject::sequence`]: without Alt's own events when `alt_held`); whether
    /// Windows took all of it (keys that went down on a partial send are released). A refusal by User Interface
    /// Privilege Isolation is not reported by `SendInput`, so `true` is not proof.
    fn inject(&mut self, alt_held: bool) -> bool;
    /// Puts a window on top of the z-order without activating it; whether the request was queued.
    fn raise_top(&mut self, w: Hwnd) -> bool;
    /// The input that entitles the activation is still the last one (the user typed nothing since). Asked again before
    /// every step beyond the plain call.
    fn entitled(&mut self) -> bool;
    /// Sleeps 1 ms.
    fn pause(&mut self);
}

/// What one activation asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Req {
    /// The window the user chose: restored when minimised.
    pub hwnd: Hwnd,
    /// The window that gets the foreground: `hwnd`'s modal dialog when it has one, else `hwnd`.
    pub foreground_to: Hwnd,
    /// Make the plain call first. Not in the admin helper (it holds no right to the foreground, and a refused call flashes
    /// the target's taskbar button, which can bring up the hidden Windows taskbar).
    pub plain: bool,
    /// The steps beyond the plain call are allowed: the input that entitles us is still the last one (docs 2.5). Without
    /// it a minimised target is only shown without activation (`SW_SHOWNOACTIVATE`), not restored with `SW_RESTORE`.
    pub entitled: bool,
    /// When every step failed, put the window on top of the z-order without activation.
    pub z_order: bool,
    /// Pauses of 1 ms each step may wait ([`WAIT_TICKS`]); 0 on a thread that must not wait.
    pub waits: u32,
}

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
    /// The foreground window does not answer a message in time (asked on a thread that must not wait).
    FrontSilent,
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
    fn new(before: String) -> Self {
        Report {
            way: Way::Failed,
            after: before.clone(),
            before,
            steps: Vec::with_capacity(5),
        }
    }

    fn close<O: Os>(mut self, os: &mut O, way: Way) -> Self {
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

/// Whether `w` is the foreground window within `waits` pauses.
fn settle<O: Os>(os: &mut O, w: Hwnd, waits: u32) -> bool {
    for tick in 0..=waits {
        if os.foreground() == w {
            return true;
        }
        if tick < waits {
            os.pause();
        }
    }
    false
}

/// An attach that is undone on every path out of the step, a panic included.
struct Attached<'a, O: Os> {
    os: &'a mut O,
    other: u32,
    left: bool,
}

impl<'a, O: Os> Attached<'a, O> {
    fn new(os: &'a mut O, other: u32) -> Result<Self, &'a mut O> {
        if os.attach(other) {
            Ok(Attached {
                os,
                other,
                left: false,
            })
        } else {
            Err(os)
        }
    }

    /// Detaches, once more when Windows refused the first time; whether it took one.
    fn leave(mut self) -> bool {
        self.left = true;
        self.os.detach(self.other) || self.os.detach(self.other)
    }
}

impl<O: Os> Drop for Attached<'_, O> {
    fn drop(&mut self) {
        if !self.left {
            let _ = self.os.detach(self.other);
        }
    }
}

/// One window of the join choice: `(thread, hung, belongs to this process)`.
pub type Party = (u32, bool, bool);

/// The thread step 2 joins, or why none. Pure. A hung thread is never joined (the call would wait on it). With another
/// program in front its thread is joined, a game's included; with none (or a window of this process, whatever thread it
/// is on: the UI thread is not the one that runs a queued ladder) in front, the target's.
pub fn join_choice(ours: u32, front: Party, target: Party) -> Result<(Join, u32), Skip> {
    if target.1 {
        return Err(Skip::TargetHung);
    }
    if front.0 != 0 && front.0 != ours && !front.2 {
        return if front.1 {
            Err(Skip::FrontHung)
        } else {
            Ok((Join::Front, front.0))
        };
    }
    if target.0 != 0 && target.0 != ours {
        Ok((Join::Target, target.0))
    } else {
        Err(Skip::NoThread)
    }
}

/// Step 2: one attached `SetForegroundWindow`. Whether it took the foreground.
fn attach_step<O: Os>(os: &mut O, req: &Req, r: &mut Report) -> bool {
    let front = os.foreground();
    let ours = os.current_thread();
    let front_info = (
        os.thread_of(front),
        front != 0 && os.hung(front),
        front != 0 && os.own(front),
    );
    let target_info = (
        os.thread_of(req.foreground_to),
        os.hung(req.foreground_to),
        false,
    );
    let (join, thread) = match join_choice(ours, front_info, target_info) {
        Ok(choice) => choice,
        Err(why) => {
            r.steps.push(Step::NoJoin(why));
            return false;
        }
    };
    // On the UI thread (no waits) a front window stuck in a call that is not flagged hung yet would stall the attach: the
    // keys go instead.
    if join == Join::Front && req.waits == 0 && !os.responds(front) {
        r.steps.push(Step::NoJoin(Skip::FrontSilent));
        return false;
    }
    let to = req.foreground_to;
    let (mut outcome, detach_failed) = match Attached::new(os, thread) {
        Err(_) => (Joined::NotAttached, false),
        Ok(attached) => {
            attached.os.to_top(to);
            let set = attached.os.set_foreground(to);
            let failed = !attached.leave();
            (set.map_or_else(Joined::Refused, |()| Joined::Taken), failed)
        }
    };
    if outcome != Joined::NotAttached && outcome != Joined::Taken && settle(os, to, req.waits) {
        outcome = Joined::Taken;
    }
    r.steps.push(Step::Join {
        join,
        thread,
        outcome,
        detach_failed,
    });
    outcome == Joined::Taken
}

/// Step 3: the key sequence, then the plain call. Whether it took the foreground. With a Shift, Ctrl or Win held down
/// no key is sent (it would make a shortcut with the user's), and the step ends there; with Alt held the Alt events are
/// left out.
fn inject_step<O: Os>(os: &mut O, req: &Req, r: &mut Report) -> bool {
    let held = os.modifiers();
    if held.blocks_keys() {
        r.steps.push(Step::KeysHeld(held));
        return false;
    }
    let sent = os.inject(held.alt);
    let mut taken = os.set_foreground(req.foreground_to).is_ok();
    taken = taken || settle(os, req.foreground_to, req.waits);
    r.steps.push(Step::Inject {
        alt_held: held.alt,
        sent,
        taken,
    });
    taken
}

/// The last resort: the window (and its dialog) on top of the z-order, without activation. A target that is still
/// minimised with no restore queued before (the user minimised it meanwhile) is shown without activation too; never a
/// second `SW_RESTORE` after a queued one, which would un-maximise the window it has just restored.
fn raise_step<O: Os>(os: &mut O, req: &Req, r: &mut Report) {
    let restored = r
        .steps
        .iter()
        .any(|s| matches!(s, Step::Restore { queued: true, .. }));
    let mut queued = os.raise_top(req.hwnd);
    if req.foreground_to != req.hwnd {
        queued &= os.raise_top(req.foreground_to);
    }
    if !restored && os.minimized(req.hwnd) {
        queued &= os.restore(req.hwnd, false);
    }
    r.steps.push(Step::Raise { queued });
}

/// The restore and the plain call. The report's way is [`Way::Plain`] when that was enough, else [`Way::Failed`] for
/// [`finish`] to go on from. No pause and one check: callable from a thread that must not wait. The restore activates
/// (`SW_RESTORE`) only for an entitled activation: a refused activation flashes the taskbar button, which can bring up
/// the hidden Windows taskbar, so otherwise the window is shown without activation.
pub fn first<O: Os>(os: &mut O, req: &Req) -> Report {
    let front = os.foreground();
    let mut r = Report::new(os.describe(front));
    if os.minimized(req.hwnd) {
        let queued = os.restore(req.hwnd, req.entitled);
        r.steps.push(Step::Restore {
            queued,
            activate: req.entitled,
        });
    }
    if req.plain {
        let set = os.set_foreground(req.foreground_to);
        r.steps.push(Step::Plain { error: set.err() });
        if set.is_ok() {
            return r.close(os, Way::Plain);
        }
    } else if os.foreground() == req.foreground_to {
        // The restore (or the window itself) already brought it forward, and there is no plain call to confirm it.
        return r.close(os, Way::Plain);
    }
    r
}

/// Steps 2 and 3 and the z-order raise, after [`first`] left the target out of the foreground. A report that took the
/// foreground is returned as it is. Each step is checked, with the bounded wait of [`Req::waits`], before the next.
pub fn finish<O: Os>(os: &mut O, req: &Req, mut r: Report) -> Report {
    if r.way.took_foreground() {
        return r;
    }
    if !(req.entitled && os.entitled()) {
        r.steps.push(Step::NotEntitled);
        return r.close(os, Way::Failed);
    }
    if attach_step(os, req, &mut r) {
        let way = match r.steps.last() {
            Some(Step::Join {
                join: Join::Target, ..
            }) => Way::AttachedTarget,
            _ => Way::Attached,
        };
        return r.close(os, way);
    }
    // Typed since the attach step began: no keys into what the user is typing in.
    if !os.entitled() {
        r.steps.push(Step::NotEntitled);
        return r.close(os, Way::Failed);
    }
    if inject_step(os, req, &mut r) {
        return r.close(os, Way::Injected);
    }
    if req.z_order {
        raise_step(os, req, &mut r);
        return r.close(os, Way::Raised);
    }
    r.close(os, Way::Failed)
}

/// The whole ladder.
pub fn run<O: Os>(os: &mut O, req: &Req) -> Report {
    let r = first(os, req);
    finish(os, req, r)
}

#[cfg(test)]
mod tests;
