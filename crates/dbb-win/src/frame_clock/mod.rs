//! The frame clock: one message per compositor frame to a window, only while something animates.
//!
//! A general version of the recipe of [`crate::backdrop::anim`]'s clock (that one stays as it is).
//! The owner of the UI thread holds a [`FrameClock`] and counts its running animations with
//! [`FrameClock::acquire`] and [`FrameClock::release`]: the first `acquire` switches the clock on, the
//! last `release` parks it.
//!
//! * **Parked** (no animation): the clock thread sits in `WaitForSingleObject(INFINITE)`: no timer and no
//!   wake-up, and nothing is posted.
//! * **Running**: the thread waits on the compositor clock (`DCompositionWaitForCompositorClock`, looked
//!   up in `dcomp.dll` at run time, build 22000+; it returns when DWM starts composing a frame) and posts
//!   one `message` to the window per tick.
//! * **Post delay**: 0 by default, at most [`MAX_POST_DELAY_FRAMES`] (0.25) of a frame, never half a
//!   frame. DWM picks the updates for a frame up about 0.8 of a frame after the compositor's tick; a
//!   post half a frame after it, plus the thread hop and the work, lands on that edge, and glass and
//!   overlay then disagree by a frame now and then (spike S1a-2: delay 0 gave 0 bad frames of 10 974,
//!   0.25 gave 1 of 10 975, 0.5 gave 38 of 10 967). Whatever the handler does must end within about 70 %
//!   of a frame of the tick, so layout and text are prepared before the tick.
//! * **Frame period**: measured from the compositor ticks ([`PeriodEstimator`]: the median of the last
//!   intervals), not taken from the monitor's refresh rate: DWM composed about 270 frames/s on a
//!   240 Hz-class display.
//! * **Timeout**: the compositor clock can stop (display off, nothing to compose) or be absent. A wait
//!   that times out, or fails, ticks too (marked [`Frame::from_timeout`]), so an animation still runs to
//!   its end by wall time, and the thread cannot spin.
//!
//! At most one message is in flight: the clock posts the next one only after the handler has called
//! [`FrameClock::ack`], so a slow UI thread skips frames and never builds up a queue. A frame that stays
//! unacknowledged for [`ACK_TIMEOUT`] (250 ms) is given up: the next tick posts again, so a lost message
//! cannot freeze the animations for good. Each posted frame has a generation number (the high half of `LPARAM`); the
//! acknowledgement of an older frame that arrives late, after the clock posted again, releases nothing and tells the
//! handler to skip it ([`FrameClock::ack`]). The message
//! carries the frame: `WPARAM` the [`Frame::target`] (QPC, 100 ns), the low half of `LPARAM` the period and the
//! timeout flag; read them with [`Frame::from_message`].

use std::{
    sync::{
        atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
};

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{CloseHandle, E_FAIL, HANDLE, HWND, LPARAM, WPARAM},
        System::Threading::{CreateEventW, CreateWaitableTimerExW, SetEvent},
    },
};

mod pacing;
mod tick;

pub use pacing::{ack_state, post_delay_100ns, AckState, Pacer, PeriodEstimator, RunCount};
use tick::{clock_thread, ThreadContext};

// The frame travels in `WPARAM` as a 64-bit QPC time.
const _: () = assert!(
    std::mem::size_of::<usize>() == 8,
    "the frame clock needs a 64-bit target"
);

/// `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION` and `TIMER_ALL_ACCESS`.
const TIMER_HIGH_RESOLUTION: u32 = 0x2;
const TIMER_ALL_ACCESS: u32 = 0x001F_0003;

/// The longest post delay, in frames (S1a-2: 0.5 is not allowed).
pub const MAX_POST_DELAY_FRAMES: f64 = 0.25;

/// The period used until enough ticks have been measured: 60 Hz, 100 ns units.
pub const NOMINAL_PERIOD: i64 = 166_667;

/// Longest gap between two compositor ticks that counts as a frame interval (100 ns): a longer one is a
/// park, an occlusion or a stall, not the period.
const MAX_INTERVAL: i64 = 1_000_000;

/// How long a posted frame may stay unacknowledged (100 ns) before the clock posts the next one anyway: 250 ms. A
/// handler that does not call [`FrameClock::ack`] for that long never ran (the message was lost) or is stuck behind a
/// blocked UI thread; the animations must not stay frozen for good because one acknowledgement is missing.
pub const ACK_TIMEOUT: i64 = 2_500_000;

/// Intervals the estimator keeps, and the fewest it needs to trust its median.
const RING: usize = 32;
const MIN_SAMPLES: usize = 4;

/// Options of a [`FrameClock`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameClockOptions {
    /// Delay of the post after the compositor's tick, in frames; clamped to
    /// `0.0..=`[`MAX_POST_DELAY_FRAMES`].
    pub post_delay_frames: f64,
}

impl Default for FrameClockOptions {
    fn default() -> Self {
        Self {
            post_delay_frames: 0.0,
        }
    }
}

/// One frame, as posted to the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    /// When the compositor ticked (QPC, 100 ns, [`crate::clock::qpc_100ns`]): the time to evaluate
    /// animations at. Every surface updated for this frame uses the same value, so they agree whatever
    /// the thread hop took. For a timeout frame, when the wait gave up.
    pub target: i64,
    /// The measured frame period, 100 ns.
    pub period: i64,
    /// The compositor clock did not tick: the wait timed out or is not available.
    pub from_timeout: bool,
}

// The generation is the high half of a 64-bit `LPARAM`.
const _: () = assert!(size_of::<isize>() == 8);

impl Frame {
    /// The `(WPARAM, LPARAM)` of the message, generation 0.
    pub fn to_message(self) -> (WPARAM, LPARAM) {
        self.to_message_generation(0)
    }

    /// The `(WPARAM, LPARAM)` of the message of frame number `generation` (the high half of `LPARAM`; the low half
    /// holds the period and the timeout flag).
    pub fn to_message_generation(self, generation: u32) -> (WPARAM, LPARAM) {
        let low = (self.period.clamp(0, i64::from(i32::MAX)) << 1) | i64::from(self.from_timeout);
        let lparam = (u64::from(generation) << 32) | low as u64;
        (WPARAM(self.target as usize), LPARAM(lparam as isize))
    }

    /// The frame a message carries.
    pub fn from_message(wparam: WPARAM, lparam: LPARAM) -> Self {
        let low = lparam.0 as u64 & 0xFFFF_FFFF;
        Self {
            target: wparam.0 as i64,
            period: (low >> 1) as i64,
            from_timeout: low & 1 != 0,
        }
    }

    /// The generation a message carries: which posted frame it is ([`FrameClock::ack`]).
    pub fn generation(lparam: LPARAM) -> u32 {
        ((lparam.0 as u64) >> 32) as u32
    }
}

/// Counters of the clock thread (a snapshot).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Returns from a wait: compositor ticks, timeouts and control changes. 0 growth while parked.
    pub wakeups: u64,
    /// Messages posted.
    pub posted: u64,
    /// Wake-ups from a compositor tick.
    pub clock_ticks: u64,
    /// Wake-ups from a timeout or a failed wait.
    pub timeout_ticks: u64,
    /// Ticks not posted because the last message was not acknowledged yet.
    pub skipped: u64,
    /// Frames posted again because the last one was not acknowledged for [`ACK_TIMEOUT`].
    pub resent: u64,
}

#[derive(Debug, Default)]
struct Shared {
    count: RunCount,
    quit: AtomicBool,
    /// Bit 0: the latest posted frame has not been acknowledged. The rest: the generation of the latest posted frame
    /// (one word, so an acknowledgement and a post cannot interleave).
    flight: AtomicU64,
    /// When the message in flight was posted (QPC, 100 ns). Written by the clock thread only.
    posted_at: AtomicI64,
    resent: AtomicU64,
    wakeups: AtomicU64,
    posted: AtomicU64,
    clock_ticks: AtomicU64,
    timeout_ticks: AtomicU64,
    skipped: AtomicU64,
}

impl Shared {
    /// The latest posted frame has not been acknowledged.
    fn pending(&self) -> bool {
        self.flight.load(Ordering::SeqCst) & 1 != 0
    }

    /// Nothing is in flight (the clock parked).
    fn clear_pending(&self) {
        self.flight.fetch_and(!1, Ordering::SeqCst);
    }

    /// The clock thread posts a new frame: its generation (the low 32 bits go in the message) and whether the
    /// previous frame was still unacknowledged.
    fn begin_post(&self) -> (u32, bool) {
        let old = self
            .flight
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |f| {
                Some(((f >> 1).wrapping_add(1) << 1) | 1)
            })
            .unwrap_or_default();
        ((old >> 1).wrapping_add(1) as u32, old & 1 != 0)
    }

    /// The handler of frame `generation` is done. Only the latest posted frame clears the flag: an older one that
    /// arrives late (the UI thread was blocked, the clock posted again) must not release the clock while the newer
    /// frame is still queued. `false`: it is an older frame; the handler returns without drawing.
    fn ack(&self, generation: u32) -> bool {
        let mut f = self.flight.load(Ordering::SeqCst);
        loop {
            if (f >> 1) as u32 != generation {
                return false;
            }
            match self
                .flight
                .compare_exchange(f, f & !1, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return true,
                Err(now) => f = now,
            }
        }
    }
}

/// The frame clock of one window. Dropping it stops and joins the thread.
pub struct FrameClock {
    shared: Arc<Shared>,
    event: isize,
    /// The high-resolution timer of the post delay and of the timed fallback, 0 when there is none.
    timer: isize,
    thread: Option<JoinHandle<()>>,
}

impl FrameClock {
    /// Starts the (parked) thread. While running it posts `message` to `hwnd` once per compositor frame
    /// (see [`Frame::from_message`]); the handler calls [`FrameClock::ack`].
    pub fn new(
        hwnd: HWND,
        message: u32,
        options: FrameClockOptions,
    ) -> windows::core::Result<Self> {
        // Auto-reset: one `SetEvent` releases one wait.
        // SAFETY: a plain call creating an unnamed event.
        let event = unsafe { CreateEventW(None, false, false, None) }?;
        // A timer that cannot be made leaves the post undelayed and the fallback on the event wait.
        // SAFETY: a plain call creating an unnamed timer.
        let timer = unsafe {
            CreateWaitableTimerExW(
                None,
                PCWSTR::null(),
                TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            )
        }
        .map_or(0, |t| t.0 as isize);
        let shared = Arc::new(Shared::default());
        let ctx = ThreadContext {
            shared: shared.clone(),
            event: event.0 as isize,
            timer,
            hwnd: hwnd.0 as isize,
            message,
            delay_frames: options.post_delay_frames,
        };
        let event_value = event.0 as isize;
        let thread = thread::Builder::new()
            .name("frame-clock".into())
            .spawn(move || clock_thread(ctx))
            .map_err(|e| {
                // SAFETY: both handles were created above and are closed once.
                let _ = unsafe { CloseHandle(event) };
                if timer != 0 {
                    let _ = unsafe { CloseHandle(HANDLE(timer as *mut _)) };
                }
                windows::core::Error::new(E_FAIL, format!("frame clock thread: {e}"))
            })?;
        Ok(Self {
            shared,
            event: event_value,
            timer,
            thread: Some(thread),
        })
    }

    fn signal(&self) {
        // SAFETY: the event handle lives until stop.
        let _ = unsafe { SetEvent(HANDLE(self.event as *mut _)) };
    }

    /// One more running animation; the first one switches the clock on.
    pub fn acquire(&self) {
        if self.shared.count.acquire() {
            self.signal();
        }
    }

    /// One animation fewer; the last one parks the clock. An unmatched call is ignored.
    pub fn release(&self) {
        if self.shared.count.release() {
            self.signal();
        }
    }

    /// Animations that hold the clock.
    pub fn running_count(&self) -> u32 {
        self.shared.count.get()
    }

    /// The handler of the frame message is done with it: the next frame may be posted. Call it first
    /// thing in the handler, with the message's `lparam` (a frame that arrives while the handler works is then
    /// posted and handled right after it, one that cannot be handled in time is skipped, not queued).
    ///
    /// Returns `false` for a frame that is not the latest one posted: the clock posted again while the UI thread was
    /// blocked, and this older message arrived late. It does not release the clock (the newer frame is still queued)
    /// and the handler returns without drawing.
    #[must_use]
    pub fn ack(&self, lparam: LPARAM) -> bool {
        self.shared.ack(Frame::generation(lparam))
    }

    /// The counters of the thread.
    pub fn stats(&self) -> Stats {
        let s = &self.shared;
        Stats {
            wakeups: s.wakeups.load(Ordering::Relaxed),
            posted: s.posted.load(Ordering::Relaxed),
            clock_ticks: s.clock_ticks.load(Ordering::Relaxed),
            timeout_ticks: s.timeout_ticks.load(Ordering::Relaxed),
            skipped: s.skipped.load(Ordering::Relaxed),
            resent: s.resent.load(Ordering::Relaxed),
        }
    }

    /// Stops and joins the thread. Safe to call twice; `Drop` calls it.
    pub fn stop(&mut self) {
        let Some(t) = self.thread.take() else {
            return;
        };
        self.shared.quit.store(true, Ordering::SeqCst);
        self.signal();
        let _ = t.join();
        // SAFETY: the thread is gone; the handles were created by `new` and are closed once.
        let _ = unsafe { CloseHandle(HANDLE(self.event as *mut _)) };
        if self.timer != 0 {
            let _ = unsafe { CloseHandle(HANDLE(self.timer as *mut _)) };
        }
    }
}

impl Drop for FrameClock {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests;
