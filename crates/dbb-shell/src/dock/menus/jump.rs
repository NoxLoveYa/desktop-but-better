//! The jump list side of the dock icon menu (`docs/dock-extras.md` 3.8): the request that goes to `dbb-jump` at the right
//! click, the wait of at most 150 ms for its answer, and the removal of an item.
//!
//! [`Flow`] is the pure part (tickets, the waiting menu, the budget, on the clock the caller passes in). The thread-local
//! [`State`] around it holds the worker and talks to the system; the app's handlers call [`on_answer`] (`WM_APP_JUMP`) and
//! [`on_timer`] (`TIMER_JUMP_BUDGET`) through `dock::menus`.

use std::cell::RefCell;

use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::PostMessageW,
};

use crate::apps::{launch::Target, AppInfo};
use crate::dock::jump::{
    wait::{now_ms, Begin, Timer, Waiter},
    worker::{Answer, SharedMemory, Worker},
};
use crate::menus::{self, Pending};
use crate::msgs::{self, dock_extras::WM_APP_JUMP};

/// `dock.jump_lists` and `dock.jump_list_items` as the app last applied them (`set_options`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub enabled: bool,
    pub items: u32,
}

impl Default for Options {
    /// The release defaults: on, 8 rows per section.
    fn default() -> Self {
        Self {
            enabled: true,
            items: 8,
        }
    }
}

/// What a menu does when it is released (the Start gate let it go).
#[derive(Debug, PartialEq)]
pub(super) enum Release<P> {
    /// Open the menu now, with this answer (none: without jump sections).
    Open(P, Option<Answer>),
    /// The answer is not there: wait, and arm the budget timer for this many milliseconds.
    Wait(u32),
}

/// What the budget timer decided.
#[derive(Debug, PartialEq)]
pub(super) enum Budget<P> {
    /// Nothing waits (the answer came first): ignore the timer.
    Idle,
    /// It fired early: arm it again for this many milliseconds.
    Rearm(u32),
    /// The budget is spent: open this menu without jump sections.
    Open(P),
}

/// Tickets and the one menu that waits for its answer. Pure.
#[derive(Debug)]
pub(super) struct Flow<P> {
    waiter: Waiter,
    /// The latest ask: its ticket and the time of the right click.
    asked: Option<(u64, u64)>,
    waiting: Option<(u64, P)>,
}

impl<P> Default for Flow<P> {
    fn default() -> Self {
        Self {
            waiter: Waiter::default(),
            asked: None,
            waiting: None,
        }
    }
}

impl<P> Flow<P> {
    /// A right click at `now_ms` asks for a list: its ticket. A menu that waited for an older one stops waiting.
    pub(super) fn ask(&mut self, now_ms: u64) -> u64 {
        self.cancel();
        let ticket = self.waiter.issue();
        self.asked = Some((ticket, now_ms));
        ticket
    }

    /// The menu `pending` of `ticket` is released at `now_ms`. `ready` takes the answer of a ticket from the worker.
    pub(super) fn release(
        &mut self,
        pending: P,
        ticket: Option<u64>,
        ready: impl FnOnce(u64) -> Option<Answer>,
        now_ms: u64,
    ) -> Release<P> {
        let Some(ticket) = ticket else {
            return Release::Open(pending, None);
        };
        if let Some(answer) = ready(ticket) {
            return Release::Open(pending, Some(answer));
        }
        let Some((_, requested_ms)) = self.asked.filter(|(last, _)| *last == ticket) else {
            return Release::Open(pending, None); // a newer click replaced this one
        };
        match self.waiter.begin(ticket, requested_ms, now_ms) {
            Begin::Armed(ms) => {
                self.waiting = Some((ticket, pending));
                Release::Wait(ms)
            }
            Begin::Expired => Release::Open(pending, None),
        }
    }

    /// `WM_APP_JUMP` for `ticket`: the waiting menu and its answer when it waits for exactly this ticket. An answer of
    /// any other ticket only fills the worker's cache.
    pub(super) fn answered(
        &mut self,
        ticket: u64,
        take: impl FnOnce(u64) -> Option<Answer>,
    ) -> Option<(P, Option<Answer>)> {
        if !self.waiter.answer(ticket) {
            return None;
        }
        let (_, pending) = self.waiting.take()?;
        Some((pending, take(ticket)))
    }

    /// `TIMER_JUMP_BUDGET` at `now_ms`.
    pub(super) fn timer(&mut self, now_ms: u64) -> Budget<P> {
        match self.waiter.timer(now_ms) {
            Timer::Idle => Budget::Idle,
            Timer::Rearm(ms) => Budget::Rearm(ms),
            Timer::Open => self
                .waiting
                .take()
                .map_or(Budget::Idle, |(_, p)| Budget::Open(p)),
        }
    }

    /// The menu is gone (another request replaced it): stop waiting.
    pub(super) fn cancel(&mut self) {
        self.waiter.cancel();
        self.waiting = None;
    }
}

/// `pending` with the jump list `answer` (a request of another kind comes back as it was).
pub(super) fn with_answer(pending: Pending, answer: Option<Answer>) -> Pending {
    match pending {
        Pending::DockIcon {
            anchor,
            app,
            name,
            target,
            ..
        } => Pending::DockIcon {
            anchor,
            app,
            name,
            target,
            jump: answer,
        },
        other => other,
    }
}

#[derive(Default)]
struct State {
    options: Options,
    flow: Flow<Pending>,
    worker: Option<Worker>,
    /// The worker could not start: not tried again.
    failed: bool,
    /// What the worker remembers; it stays here when its thread ends.
    memory: SharedMemory,
}

thread_local! {
    /// UI thread only.
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// Posts `WM_APP_JUMP` with `ticket` to the app window (from the worker thread).
fn notify(ticket: u64) {
    let app = msgs::app_hwnd();
    if app != 0 {
        // SAFETY: a plain call; a window that is gone makes it fail, which is fine.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(app as *mut _)),
                WM_APP_JUMP,
                WPARAM(ticket as usize),
                LPARAM(0),
            )
        };
    }
}

/// Starts a worker thread on the shared memory (the cache and the log set, which outlive each thread).
type Start<'a> = &'a mut dyn FnMut(&SharedMemory) -> Option<Worker>;

impl State {
    /// The worker, started with the first ask and again after its idle exit (the answers the old one left in its mailbox
    /// stay readable until it is replaced). Every thread gets the same [`SharedMemory`], so the cache survives the exit.
    fn worker(&mut self, start: Start) -> Option<&Worker> {
        let ended = self.worker.as_ref().is_some_and(|w| !w.is_running());
        if (self.worker.is_none() || ended) && !self.failed {
            self.worker = start(&self.memory);
            self.failed = self.worker.is_none();
        }
        self.worker.as_ref()
    }

    /// Sends `job` to the worker; one that ended between the check and the send is started again once. `false`: no
    /// worker took it.
    fn with_worker(&mut self, job: impl Fn(&Worker) -> bool) -> bool {
        self.send_with(&mut start_worker, job)
    }

    /// [`State::with_worker`] with the way a thread is started (the tests start one with a short idle time).
    fn send_with(&mut self, start: Start, job: impl Fn(&Worker) -> bool) -> bool {
        (0..2).any(|_| self.worker(&mut *start).is_some_and(&job))
    }
}

/// The real thread: `dbb-jump` on the system's jump lists.
fn start_worker(memory: &SharedMemory) -> Option<Worker> {
    let pick = Box::new(crate::actions::new_window_index);
    Worker::start(notify, pick, memory.clone())
}

/// Applies `dock.jump_lists` and `dock.jump_list_items` (the app calls it at start and when they change).
pub fn set_options(options: Options) {
    STATE.with(|s| s.borrow_mut().options = options);
}

/// The right click on an icon: asks `dbb-jump` for its list at once, in parallel with the Start gate. The ticket goes
/// with the held menu; `None` when jump lists are off (no worker, nothing read).
pub(super) fn ask(info: Option<&AppInfo>, name: &str, target: Option<&Target>) -> Option<u64> {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Options { enabled, items } = s.options;
        if !enabled || items == 0 {
            s.flow.cancel();
            return None;
        }
        let ticket = s.flow.ask(now_ms());
        let request = menus::jump_request(info, name, target, ticket, items as usize);
        s.with_worker(|w| w.request(request.clone()))
            .then_some(ticket)
    })
}

/// A held menu is released: `Ok` it opens now (with its jump list when the answer is there), `Err(ms)` it waits for the
/// answer and the caller arms `TIMER_JUMP_BUDGET` for that long.
pub(super) fn release(pending: Pending, ticket: Option<u64>) -> Result<Pending, u32> {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let State { flow, worker, .. } = &mut *s;
        let take = |t: u64| worker.as_ref().and_then(|w| w.take(t));
        match flow.release(pending, ticket, take, now_ms()) {
            Release::Open(p, answer) => Ok(with_answer(p, answer)),
            Release::Wait(ms) => Err(ms),
        }
    })
}

/// `WM_APP_JUMP`: the waiting menu of `ticket`, with its answer, ready to submit.
pub(super) fn on_answer(ticket: u64) -> Option<Pending> {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let State { flow, worker, .. } = &mut *s;
        let take = |t: u64| worker.as_ref().and_then(|w| w.take(t));
        flow.answered(ticket, take)
            .map(|(p, answer)| with_answer(p, answer))
    })
}

/// `TIMER_JUMP_BUDGET` at the clock now.
pub(super) fn on_timer() -> Budget<Pending> {
    STATE.with(|s| s.borrow_mut().flow.timer(now_ms()))
}

/// Another menu was requested: the one that waits for its list is dropped.
pub(super) fn cancel() {
    STATE.with(|s| s.borrow_mut().flow.cancel());
}

/// "Remove from this list": `dbb-jump` removes the item and drops its cached list.
pub fn remove_item(app_id: String, parsing_name: String) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        // A removal is made by the worker; with none yet (it ended while the menu was open) one starts for it.
        if s.worker.is_some() {
            let _ = s.with_worker(|w| w.remove(&app_id, &parsing_name));
        }
    });
}

#[cfg(test)]
mod tests;
