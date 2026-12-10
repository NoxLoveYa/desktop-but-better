//! The loop of one DDC worker (`docs/display-item.md` 4.2, 4.3 and 9): the probe, the mailbox and its coalescer, the
//! failure counting and the idle exit. It speaks to the monitor through [`Bus`], so the tests use a fake one.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::coalesce::{Coalescer, Take};
use super::health::{to_percent, to_raw, Health, WriteFailed, READ_RETRY_GAP, READ_TRIES};
use crate::display::{Brightness, Job};

/// The worker leaves after this long without a job while the popover is closed.
pub const IDLE: Duration = Duration::from_secs(5);
/// A call that has not returned after this long is a hang: the row shows "No answer".
pub const STALL: Duration = Duration::from_secs(2);

/// What a worker needs from the physical monitors of its `HMONITOR` (a fake in the tests).
pub(super) trait Bus {
    /// Takes the handles of the physical monitors (once, at the first read). Their number; 0 when there are none or
    /// the call failed.
    fn open(&mut self) -> usize;
    /// VCP 0x10 of the physical monitor `index`: `(current, max)`. `None` when the call failed.
    fn read(&mut self, index: usize) -> Option<(u32, u32)>;
    /// Sets VCP 0x10 of the physical monitor `index` to `raw`. `false` when the call failed.
    fn write(&mut self, index: usize, raw: u32) -> bool;
}

/// What the UI and the worker share.
pub(super) struct Shared {
    /// The number the worker started with; 0 once it was stopped or given up. It publishes only while it still holds
    /// its number, so a stopped worker (maybe hung in an I²C call) never writes again.
    pub(super) generation: AtomicU64,
    /// The percent the UI wants; a `Job::Write` is sent only when this was empty.
    pub(super) mailbox: Mutex<Option<u8>>,
    pub(super) slot: Mutex<Slot>,
}

pub(super) struct Slot {
    pub(super) brightness: Brightness,
    /// When the call the worker is in began; `None` between calls.
    pub(super) busy_since: Option<Instant>,
}

impl Shared {
    pub(super) fn new(generation: u64) -> Self {
        Self {
            generation: AtomicU64::new(generation),
            mailbox: Mutex::new(None),
            slot: Mutex::new(Slot {
                brightness: Brightness::Checking { cached: None },
                busy_since: None,
            }),
        }
    }

    pub(super) fn slot(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn mailbox(&self) -> MutexGuard<'_, Option<u8>> {
        self.mailbox.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn dead(&self) -> bool {
        self.generation.load(Ordering::Acquire) == 0
    }

    /// Whether the worker is in a call that began at least [`STALL`] before `now`.
    pub(super) fn stalled(&self, now: Instant) -> bool {
        self.slot()
            .busy_since
            .is_some_and(|since| now.saturating_duration_since(since) >= STALL)
    }
}

/// How the worker was told to run.
pub(super) struct Context<'a> {
    pub(super) generation: u64,
    pub(super) shared: &'a Shared,
    pub(super) notify: &'a dyn Fn(),
    /// The popover is open: the worker does not leave on its own.
    pub(super) open: bool,
    /// How long the worker waits for a job before it leaves ([`IDLE`]; short in the tests).
    pub(super) idle: Duration,
}

struct Worker<'a, B: Bus> {
    cx: Context<'a>,
    bus: B,
    /// The `max` of each physical monitor that answered (0: it did not, or has no range).
    max: Vec<u32>,
    opened: bool,
    coalescer: Coalescer,
    health: Health,
    /// Writes are off: `Unsupported` or `NotResponding`.
    writes_off: bool,
}

/// The loop. Ends on [`Job::Stop`], when the worker was stopped meanwhile, when the channel is gone and when `leave`
/// says so after the idle time. `leave` is called with the idle time over: it takes the registry's lock, returns a job
/// that arrived meanwhile (the worker goes on with it) or, when none did, removes the worker and returns `None`.
pub(super) fn run(
    cx: Context<'_>,
    bus: impl Bus,
    queue: &Receiver<Job>,
    leave: &mut dyn FnMut() -> Option<Job>,
) {
    let mut w = Worker {
        cx,
        bus,
        max: Vec::new(),
        opened: false,
        coalescer: Coalescer::default(),
        health: Health::default(),
        writes_off: false,
    };
    let mut job = None;
    loop {
        if w.cx.shared.generation.load(Ordering::Acquire) != w.cx.generation {
            return;
        }
        match job.take() {
            Some(Job::Stop) => return,
            Some(Job::Read) => w.read(),
            Some(Job::Watch(open)) => w.cx.open = open,
            Some(_) | None => {}
        }
        w.take_mailbox();
        let wait = match w.coalescer.take(Instant::now()) {
            Take::Send(percent) => {
                w.send(percent);
                continue;
            }
            Take::WaitUntil(t) => Some(t.saturating_duration_since(Instant::now())),
            Take::Idle if w.cx.open => None,
            Take::Idle => Some(w.cx.idle),
        };
        job = match wait {
            None => match queue.recv() {
                Ok(next) => Some(next),
                Err(_) => return,
            },
            Some(d) => match queue.recv_timeout(d) {
                Ok(next) => Some(next),
                Err(RecvTimeoutError::Disconnected) => return,
                // The gap is over: look at the mailbox again.
                Err(RecvTimeoutError::Timeout) if w.coalescer.has_pending() => None,
                Err(RecvTimeoutError::Timeout) => match leave() {
                    Some(next) => Some(next),
                    None => return,
                },
            },
        };
    }
}

impl<B: Bus> Worker<'_, B> {
    /// Sets the call state: `busy_since` is when the call in progress began.
    fn busy(&self, busy: bool) {
        self.cx.shared.slot().busy_since = busy.then(Instant::now);
    }

    /// Publishes `brightness` and tells the UI when it changed. Nothing when the worker was stopped meanwhile.
    fn publish(&self, brightness: Brightness) {
        let changed = {
            let mut slot = self.cx.shared.slot();
            if self.cx.shared.generation.load(Ordering::Acquire) != self.cx.generation {
                return;
            }
            std::mem::replace(&mut slot.brightness, brightness) != brightness
        };
        if changed {
            (self.cx.notify)();
        }
    }

    /// A newer wanted value waits, in the mailbox or in the coalescer.
    fn newer_waits(&self) -> bool {
        self.coalescer.has_pending() || self.cx.shared.mailbox().is_some()
    }

    /// The mailbox waits for the probe: a value that came first is taken after it.
    fn take_mailbox(&mut self) {
        if !self.opened {
            return;
        }
        let wanted = self.cx.shared.mailbox().take();
        match wanted {
            Some(_) if self.writes_off => {}
            Some(percent) => self.coalescer.offer(percent),
            None => {}
        }
    }

    /// One read of VCP 0x10 with its tries: `(current, max)`.
    fn read_one(&mut self, index: usize) -> Option<(u32, u32)> {
        for attempt in 0..READ_TRIES {
            if attempt > 0 {
                std::thread::sleep(READ_RETRY_GAP);
            }
            if let Some(found) = self.bus.read(index) {
                return Some(found);
            }
        }
        None
    }

    /// The probe at the first read, a fresh read at each next one; a new open starts the failure counting again.
    fn read(&mut self) {
        self.busy(true);
        if !self.opened {
            let count = self.bus.open();
            self.max = vec![0; count];
            self.opened = true;
        }
        self.health.reset();
        let mut shown = None;
        for index in 0..self.max.len() {
            let found = self.read_one(index);
            self.max[index] = found.map_or(0, |(_, max)| max);
            if shown.is_none() {
                shown = found.and_then(|(current, max)| to_percent(current, max));
            }
        }
        self.busy(false);
        self.writes_off = shown.is_none();
        if self.writes_off {
            self.coalescer.clear();
        }
        let brightness = shown.map_or(Brightness::Unsupported, |percent| Brightness::Level {
            percent,
        });
        self.publish(brightness);
    }

    /// One command to every physical monitor that answered. Done when at least one took it.
    fn send(&mut self, percent: u8) {
        self.busy(true);
        let mut taken = false;
        for index in 0..self.max.len() {
            let max = self.max[index];
            if max > 0 {
                taken |= self.bus.write(index, to_raw(percent, max));
            }
        }
        self.coalescer.done(Instant::now());
        self.busy(false);
        if taken {
            self.health.write_ok();
            // Only the newest value is the level: while a drag is ahead of the monitor, an older one that lands now
            // would send the thumb back when the drag ends. The newer write publishes its own.
            if !self.newer_waits() {
                self.publish(Brightness::Level { percent });
            }
            return;
        }
        match self.health.write_failed() {
            // A newer value from the mailbox replaces it at the next look.
            WriteFailed::Retry => self.coalescer.offer(percent),
            WriteFailed::Continue => {}
            WriteFailed::NotResponding => {
                self.writes_off = true;
                self.coalescer.clear();
                self.publish(Brightness::NotResponding);
            }
        }
    }
}

#[cfg(test)]
mod tests;
