//! The relayout ladder and probe after explorer stopped answering, the stall of one layout pass, and the one work-area check.

use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::WindowsAndMessaging::{SendMessageCallbackW, WM_NULL},
};

/// The waits between the retries of a layout that explorer did not answer, in ms.
pub(super) const RELAYOUT_STEPS_MS: [u32; 6] = [1000, 2000, 4000, 8000, 16_000, 30_000];

/// What `App::finish_layout` does after a layout that explorer did not answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayoutStep {
    /// Lay out again after this many ms.
    Retry(u32),
    /// The ladder is used up: send [`probe_explorer`] to this window of explorer's, once.
    Probe { explorer: isize, generation: u64 },
    /// Nothing more to do now: a probe is out, or explorer has no taskbar window (`TaskbarCreated` comes).
    Wait,
}

/// The retry ladder of `App::finish_layout`: 1, 2, 4, 8, 16, 30 s, then one probe: a message sent to explorer's tray window
/// whose callback ([`probe_explorer`]) runs when explorer handles it, that is, when it answers again. Only one probe is out
/// at a time. The probe's answer ([`RelayoutBackoff::answered`]) starts the ladder over and asks for a layout. A layout that
/// went through resets the ladder ([`RelayoutBackoff::reset`]); `TaskbarCreated` also forgets the probe
/// ([`RelayoutBackoff::restart`]): its window may be gone with the old explorer, and its callback may never run.
#[derive(Debug, Default)]
pub struct RelayoutBackoff {
    used: usize,
    /// A probe is out and has not been answered.
    probing: bool,
    /// A probe was sent since the last `restart` or successful layout: explorer answered the probe but the app bar calls
    /// kept failing, so no second round (the ladder and probe would loop forever). Only an event ends the wait.
    probed: bool,
    /// Changes with every `restart`: an answer of an older probe is ignored.
    generation: u64,
}

impl RelayoutBackoff {
    /// The next step. `explorer`: explorer's tray window, asked only once the ladder is used up.
    pub fn next_step(&mut self, explorer: impl FnOnce() -> Option<isize>) -> RelayoutStep {
        if let Some(ms) = RELAYOUT_STEPS_MS.get(self.used).copied() {
            self.used += 1;
            return RelayoutStep::Retry(ms);
        }
        if self.probing || self.probed {
            return RelayoutStep::Wait;
        }
        match explorer() {
            Some(explorer) => {
                self.probing = true;
                self.probed = true;
                RelayoutStep::Probe {
                    explorer,
                    generation: self.generation,
                }
            }
            None => RelayoutStep::Wait,
        }
    }

    /// The probe could not be sent: no callback will come.
    pub fn probe_failed(&mut self) {
        self.probing = false;
        self.probed = false;
    }

    /// The probe of `generation` was answered (explorer handled the message). `true` when it is the one that is out: the
    /// ladder starts over and the caller lays out again.
    pub fn answered(&mut self, generation: u64) -> bool {
        if !self.probing || generation != self.generation {
            return false;
        }
        self.probing = false;
        self.used = 0;
        true
    }

    /// A layout went through: the ladder and the probe round start over, and a probe still out is forgotten (its
    /// generation is retired, so a late answer cannot count for the next probe).
    pub fn reset(&mut self) {
        if self.probing {
            self.generation = self.generation.wrapping_add(1);
        }
        self.used = 0;
        self.probing = false;
        self.probed = false;
    }

    /// A new explorer (`TaskbarCreated`): the ladder starts over and the probe of the old one is forgotten.
    pub fn restart(&mut self) {
        self.used = 0;
        self.probing = false;
        self.probed = false;
        self.generation = self.generation.wrapping_add(1);
    }
}

/// Sends `WM_NULL` to `explorer`'s tray window, asynchronously: the call returns at once, and `generation` comes back as
/// [`crate::msgs::post_explorer_answered`] when explorer handles the message (the callback runs on this thread, from the
/// message loop's own calls; it only posts). `false` when the send failed.
pub fn probe_explorer(explorer: isize, generation: u64) -> bool {
    // SAFETY: a plain call on a window handle; `probe_answered` is an `extern "system"` function that never unwinds.
    unsafe {
        SendMessageCallbackW(
            HWND(explorer as *mut _),
            WM_NULL,
            WPARAM(0),
            LPARAM(0),
            Some(probe_answered),
            generation as usize,
        )
    }
    .is_ok()
}

unsafe extern "system" fn probe_answered(
    _hwnd: HWND,
    _msg: u32,
    generation: usize,
    _result: LRESULT,
) {
    crate::msgs::post_explorer_answered(generation as u64);
}

/// One layout pass over the bars: after a bar that explorer did not answer, the others skip their explorer calls.
#[derive(Debug, Default)]
pub struct Stall(bool);

impl Stall {
    pub fn new(stalled: bool) -> Self {
        Self(stalled)
    }

    /// Runs `layout` (it returns `true` when explorer did not answer) unless the pass is stalled already.
    pub fn run(&mut self, layout: impl FnOnce() -> bool) {
        if !self.0 {
            self.0 = layout();
        }
    }

    /// [`Stall::run`] for a bar that `reserves`. A bar that does not (an overlay or auto-hide dock) never needs explorer's
    /// answer: it is always laid out and drawn, stalled or not, and only adds to the stall when it asks for a retry.
    pub fn run_for(&mut self, reserves: bool, layout: impl FnOnce() -> bool) {
        if reserves {
            self.run(layout);
        } else if layout() {
            self.0 = true;
        }
    }

    pub fn stalled(&self) -> bool {
        self.0
    }
}
