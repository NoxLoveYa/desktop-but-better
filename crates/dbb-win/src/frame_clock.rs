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
        atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
};

use windows::{
    core::{s, w, PCWSTR},
    Win32::{
        Foundation::{
            CloseHandle, E_FAIL, HANDLE, HWND, LPARAM, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
            WPARAM,
        },
        System::{
            LibraryLoader::{GetProcAddress, LoadLibraryW},
            Threading::{
                CreateEventW, CreateWaitableTimerExW, GetCurrentThread, SetEvent,
                SetThreadPriority, SetWaitableTimer, WaitForMultipleObjects, WaitForSingleObject,
                INFINITE, THREAD_PRIORITY_HIGHEST,
            },
        },
        UI::WindowsAndMessaging::PostMessageW,
    },
};

use crate::clock::qpc_100ns;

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

/// The frame period from compositor tick times: the median of the last intervals.
#[derive(Clone, Debug)]
pub struct PeriodEstimator {
    ring: [i64; RING],
    len: usize,
    head: usize,
    last: Option<i64>,
}

impl Default for PeriodEstimator {
    fn default() -> Self {
        Self::new()
    }
}

impl PeriodEstimator {
    pub fn new() -> Self {
        Self {
            ring: [0; RING],
            len: 0,
            head: 0,
            last: None,
        }
    }

    /// The compositor ticked at `at` (100 ns). An interval of 0 or less, or longer than 100 ms, is not
    /// kept.
    pub fn tick(&mut self, at: i64) {
        if let Some(last) = self.last {
            let interval = at - last;
            if interval > 0 && interval <= MAX_INTERVAL {
                self.ring[self.head] = interval;
                self.head = (self.head + 1) % RING;
                self.len = (self.len + 1).min(RING);
            }
        }
        self.last = Some(at);
    }

    /// The clock was parked: the next tick starts a new interval. The measured period stays (the
    /// display has not changed).
    pub fn interrupted(&mut self) {
        self.last = None;
    }

    /// The period, 100 ns: the median of the measured intervals, [`NOMINAL_PERIOD`] before there are
    /// enough.
    pub fn period(&self) -> i64 {
        if self.len < MIN_SAMPLES {
            return NOMINAL_PERIOD;
        }
        let mut sorted = [0i64; RING];
        sorted[..self.len].copy_from_slice(&self.ring[..self.len]);
        let sorted = &mut sorted[..self.len];
        sorted.sort_unstable();
        let mid = sorted.len() / 2;
        if sorted.len() % 2 == 1 {
            sorted[mid]
        } else {
            (sorted[mid - 1] + sorted[mid]) / 2
        }
    }
}

/// What the clock thread decides per wake-up, apart from the waiting: the period, and the frame to post.
#[derive(Clone, Debug, Default)]
pub struct Pacer {
    estimator: PeriodEstimator,
}

impl Pacer {
    pub fn new() -> Self {
        Self::default()
    }

    /// The wait returned at `now`; `from_clock`: because the compositor clock ticked (not a timeout).
    pub fn on_wake(&mut self, now: i64, from_clock: bool) -> Frame {
        if from_clock {
            self.estimator.tick(now);
        }
        Frame {
            target: now,
            period: self.estimator.period(),
            from_timeout: !from_clock,
        }
    }

    /// The clock parks.
    pub fn parked(&mut self) {
        self.estimator.interrupted();
    }

    pub fn period(&self) -> i64 {
        self.estimator.period()
    }
}

/// How many animations run. The clock is on while the count is above 0.
#[derive(Debug, Default)]
pub struct RunCount(AtomicU32);

impl RunCount {
    /// One more animation. `true` when it is the first (the clock must start).
    pub fn acquire(&self) -> bool {
        self.0.fetch_add(1, Ordering::SeqCst) == 0
    }

    /// One animation fewer. `true` when it was the last (the clock must park). A release without an
    /// acquire changes nothing and returns `false`.
    pub fn release(&self) -> bool {
        let mut n = self.0.load(Ordering::SeqCst);
        while n > 0 {
            match self
                .0
                .compare_exchange(n, n - 1, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return n == 1,
                Err(now) => n = now,
            }
        }
        false
    }

    pub fn is_running(&self) -> bool {
        self.0.load(Ordering::SeqCst) > 0
    }

    pub fn get(&self) -> u32 {
        self.0.load(Ordering::SeqCst)
    }
}

/// The post delay in 100 ns for `frames` of a `period` frame.
pub fn post_delay_100ns(frames: f64, period: i64) -> i64 {
    let frames = if frames.is_finite() {
        frames.clamp(0.0, MAX_POST_DELAY_FRAMES)
    } else {
        0.0
    };
    (frames * period as f64).round() as i64
}

/// Where the last posted frame stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AckState {
    /// Acknowledged (or none posted): the next frame may go.
    Free,
    /// In flight for less than [`ACK_TIMEOUT`]: the tick is skipped.
    Waiting,
    /// In flight for [`ACK_TIMEOUT`] or more: the next frame goes anyway.
    Overdue,
}

/// The state of the last frame message at `now`; `posted_at` is when it was posted (both QPC, 100 ns).
pub fn ack_state(pending: bool, now: i64, posted_at: i64) -> AckState {
    match pending {
        false => AckState::Free,
        true if now - posted_at >= ACK_TIMEOUT => AckState::Overdue,
        true => AckState::Waiting,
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

/// `DCompositionWaitForCompositorClock(count, handles, timeout_ms)`: `WAIT_OBJECT_0 + index` when one of
/// `handles` is signalled, `WAIT_OBJECT_0 + count` when the compositor clock ticks, `WAIT_TIMEOUT`.
type WaitForCompositorClock = unsafe extern "system" fn(u32, *const HANDLE, u32) -> u32;

/// Looked up once at run time: an import would keep the program from starting on a Windows without it.
fn compositor_clock_wait() -> Option<WaitForCompositorClock> {
    static FUNCTION: std::sync::OnceLock<Option<WaitForCompositorClock>> =
        std::sync::OnceLock::new();
    *FUNCTION.get_or_init(|| {
        // SAFETY: plain calls with constant strings; the library stays loaded for the process.
        let lib = unsafe { LoadLibraryW(w!("dcomp.dll")) }.ok()?;
        let address = unsafe { GetProcAddress(lib, s!("DCompositionWaitForCompositorClock")) }?;
        // SAFETY: the exported function has this signature (dcomp.h).
        Some(unsafe {
            std::mem::transmute::<unsafe extern "system" fn() -> isize, WaitForCompositorClock>(
                address,
            )
        })
    })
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

struct ThreadContext {
    shared: Arc<Shared>,
    event: isize,
    timer: isize,
    hwnd: isize,
    message: u32,
    delay_frames: f64,
}

/// Waits `delay` (100 ns) on `timer`, or until `event` is signalled; `true` when the delay elapsed,
/// `false` when the event fired (a state change: the caller looks at its flags again).
fn wait_delay(event: HANDLE, timer: HANDLE, delay: i64) -> bool {
    // A negative due time is relative.
    // SAFETY: both handles are live for the clock thread's life.
    if unsafe { SetWaitableTimer(timer, &-delay.max(1), 0, None, None, false) }.is_err() {
        return true;
    }
    // SAFETY: as above.
    let result = unsafe { WaitForMultipleObjects(&[timer, event], false, INFINITE) };
    result.0 == WAIT_OBJECT_0.0
}

fn clock_thread(ctx: ThreadContext) {
    let shared = &*ctx.shared;
    let event = HANDLE(ctx.event as *mut _);
    let timer = HANDLE(ctx.timer as *mut _);
    // One small thing per compositor frame, on time: a late tick is a frame in the wrong place. The
    // priority costs nothing while the thread is parked.
    // SAFETY: the pseudo handle of the current thread is always valid.
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
    let wait_for_clock = compositor_clock_wait();
    let mut pacer = Pacer::new();
    loop {
        if shared.quit.load(Ordering::SeqCst) {
            break;
        }
        if !shared.count.is_running() {
            // Parked: no wake-up until an animation starts (or the clock is stopped).
            pacer.parked();
            shared.clear_pending();
            // SAFETY: event is live for the thread's life.
            unsafe { WaitForSingleObject(event, INFINITE) };
            continue;
        }
        let period = pacer.period();
        // A wait that times out ticks: twice a frame, at least 8 ms and at most 50.
        let timeout_ms = ((period * 2) as f64 / 10_000.0).ceil().clamp(8.0, 50.0) as u32;
        let result = match wait_for_clock {
            // SAFETY: `wait` has the signature of DCompositionWaitForCompositorClock; event is one
            // live handle.
            Some(wait) => unsafe { wait(1, &event, timeout_ms) },
            None => WAIT_FAILED.0,
        };
        let woke_at = qpc_100ns();
        shared.wakeups.fetch_add(1, Ordering::Relaxed);
        let from_clock = match result {
            // The control event: a state change, look at the flags again.
            r if r == WAIT_OBJECT_0.0 => continue,
            // `WAIT_OBJECT_0 + count`: the compositor clock ticked.
            1 => {
                shared.clock_ticks.fetch_add(1, Ordering::Relaxed);
                true
            }
            r if r == WAIT_TIMEOUT.0 => {
                shared.timeout_ticks.fetch_add(1, Ordering::Relaxed);
                false
            }
            // Failed at once (not available, an error status): wait one frame, so the thread cannot spin.
            _ => {
                shared.timeout_ticks.fetch_add(1, Ordering::Relaxed);
                if ctx.timer != 0 {
                    if !wait_delay(event, timer, period) {
                        continue;
                    }
                } else {
                    // SAFETY: as above.
                    let ms = (period as f64 / 10_000.0).ceil().max(1.0) as u32;
                    if unsafe { WaitForSingleObject(event, ms) } == WAIT_OBJECT_0 {
                        continue;
                    }
                }
                false
            }
        };
        let mut frame = pacer.on_wake(woke_at, from_clock);
        if !from_clock {
            // The wait itself was the delay: the tick is at the end of it.
            frame.target = qpc_100ns();
        }
        let overdue = match ack_state(
            shared.pending(),
            woke_at,
            shared.posted_at.load(Ordering::SeqCst),
        ) {
            AckState::Free => false,
            AckState::Waiting => {
                shared.skipped.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            // The last frame was never acknowledged: post this one on top of it.
            AckState::Overdue => true,
        };
        // The delay, counted from the compositor's tick. A control event during it drops this tick.
        if from_clock && ctx.timer != 0 {
            let delay = post_delay_100ns(ctx.delay_frames, frame.period) - (qpc_100ns() - woke_at);
            if delay > 0 && !wait_delay(event, timer, delay) {
                continue;
            }
        }
        // Only this thread sets the flag, so a tick that was free (or overdue) is still one here. An acknowledgement
        // that landed during the delay above is not a resend: count one only when the old frame was still in flight.
        shared.posted_at.store(qpc_100ns(), Ordering::SeqCst);
        let (generation, was_pending) = shared.begin_post();
        if overdue && was_pending {
            let n = shared.resent.fetch_add(1, Ordering::Relaxed) + 1;
            log::warn!("frame clock: the last frame was not acknowledged for {} ms; posting again ({n} so far)", ACK_TIMEOUT / 10_000);
        }
        let (wparam, lparam) = frame.to_message_generation(generation);
        // SAFETY: a plain call; a window that is gone makes it fail, which is handled below.
        let posted =
            unsafe { PostMessageW(Some(HWND(ctx.hwnd as *mut _)), ctx.message, wparam, lparam) };
        if posted.is_ok() {
            shared.posted.fetch_add(1, Ordering::Relaxed);
        } else {
            // Nobody will acknowledge it.
            shared.ack(generation);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: i64 = 10_000;

    /// Compositor tick times of a fake clock: `n` ticks `period` apart from `start`, each moved by
    /// `jitter(i)`.
    fn ticks(n: usize, start: i64, period: i64, jitter: impl Fn(usize) -> i64) -> Vec<i64> {
        (0..n)
            .map(|i| start + i as i64 * period + jitter(i))
            .collect()
    }

    #[test]
    fn the_period_is_nominal_until_it_is_measured() {
        let mut e = PeriodEstimator::new();
        assert_eq!(e.period(), NOMINAL_PERIOD);
        for t in ticks(MIN_SAMPLES, 1_000, 40_000, |_| 0) {
            e.tick(t);
        }
        // MIN_SAMPLES ticks make MIN_SAMPLES - 1 intervals.
        assert_eq!(e.period(), NOMINAL_PERIOD);
        e.tick(1_000 + MIN_SAMPLES as i64 * 40_000);
        assert_eq!(e.period(), 40_000);
    }

    #[test]
    fn the_period_follows_the_ticks_not_the_refresh_rate() {
        // DWM composed 270 frames a second: 37 037 in 100 ns.
        let mut e = PeriodEstimator::new();
        let mut at = 0i64;
        for i in 0..100 {
            at += 37_037 + (i % 3 - 1) * 50;
            e.tick(at);
        }
        let p = e.period();
        assert!((37_000..=37_100).contains(&p), "{p}");
    }

    #[test]
    fn a_missed_tick_or_a_stall_does_not_move_the_median() {
        let mut e = PeriodEstimator::new();
        let mut at = 0i64;
        for i in 0..40 {
            // Every 8th tick is missed (twice the interval); once the clock stalls for 300 ms.
            at += if i % 8 == 7 { 2 * 60_000 } else { 60_000 };
            if i == 20 {
                at += 3_000_000;
            }
            e.tick(at);
        }
        assert_eq!(e.period(), 60_000);
    }

    #[test]
    fn a_park_does_not_count_as_an_interval_and_keeps_the_period() {
        let mut e = PeriodEstimator::new();
        for t in ticks(20, 0, 60_000, |_| 0) {
            e.tick(t);
        }
        e.interrupted();
        // Resumes after a short park (under the 100 ms gap limit, which would otherwise count).
        e.tick(1_200_000 + 500_000);
        assert_eq!(e.period(), 60_000);
        e.tick(1_200_000 + 500_000 + 60_000);
        assert_eq!(e.period(), 60_000);
    }

    #[test]
    fn the_estimator_adapts_to_a_new_display_rate() {
        let mut e = PeriodEstimator::new();
        let mut at = 0i64;
        for _ in 0..40 {
            at += 60_000;
            e.tick(at);
        }
        for _ in 0..40 {
            at += 166_000;
            e.tick(at);
        }
        assert_eq!(e.period(), 166_000);
    }

    #[test]
    fn the_pacer_marks_timeouts_and_does_not_learn_from_them() {
        let mut p = Pacer::new();
        let mut at = 0i64;
        for _ in 0..10 {
            at += 60_000;
            let f = p.on_wake(at, true);
            assert!(!f.from_timeout);
            assert_eq!(f.target, at);
        }
        assert_eq!(p.period(), 60_000);
        // Ten timeouts, 8 ms apart: the period stays.
        for _ in 0..10 {
            at += 8 * MS;
            let f = p.on_wake(at, false);
            assert!(f.from_timeout);
            assert_eq!(f.period, 60_000);
        }
        p.parked();
        assert_eq!(p.period(), 60_000);
    }

    #[test]
    fn a_frame_survives_the_message() {
        for frame in [
            Frame {
                target: 123_456_789_012,
                period: 37_037,
                from_timeout: false,
            },
            Frame {
                target: 1,
                period: 166_667,
                from_timeout: true,
            },
            Frame {
                target: i64::from(u32::MAX) * 3,
                period: 0,
                from_timeout: false,
            },
        ] {
            let (w, l) = frame.to_message();
            assert_eq!(Frame::from_message(w, l), frame);
        }
    }

    #[test]
    fn the_generation_travels_next_to_the_frame() {
        let frame = Frame {
            target: 99,
            period: i64::from(i32::MAX),
            from_timeout: true,
        };
        for generation in [0, 1, 0x7FFF_FFFF, u32::MAX] {
            let (w, l) = frame.to_message_generation(generation);
            assert_eq!(Frame::from_message(w, l), frame);
            assert_eq!(Frame::generation(l), generation);
        }
        assert_eq!(Frame::generation(frame.to_message().1), 0);
    }

    #[test]
    fn only_the_latest_frame_releases_the_clock() {
        let s = Shared::default();
        assert!(!s.pending());
        let (g1, was) = s.begin_post();
        assert!((g1, was, s.pending()) == (1, false, true));
        // The UI thread is blocked; the clock posts again after the timeout.
        let (g2, was) = s.begin_post();
        assert!(
            (g2, was) == (2, true),
            "the first frame was still in flight"
        );
        // The old frame is handled late: it neither releases the clock nor draws.
        assert!(!s.ack(g1));
        assert!(
            s.pending(),
            "the newer frame is still queued: the next tick must not post a third"
        );
        assert_eq!(ack_state(s.pending(), 10, 10), AckState::Waiting);
        // The newer one does.
        assert!(s.ack(g2));
        assert!(!s.pending());
        // A second acknowledgement of the same frame changes nothing.
        let (g3, was) = s.begin_post();
        assert!((g3, was) == (3, false));
        assert!(!s.ack(g2) && s.pending());
    }

    #[test]
    fn an_acknowledgement_between_the_check_and_the_post_is_not_a_resend() {
        let s = Shared::default();
        let (g1, _) = s.begin_post();
        // The tick saw the frame overdue; the handler acknowledged it before the clock posted.
        assert!(s.ack(g1));
        let (_, was_pending) = s.begin_post();
        assert!(
            !was_pending,
            "nothing was in flight any more: not counted as a resend"
        );
    }

    #[test]
    fn a_post_that_failed_is_given_back() {
        let s = Shared::default();
        let (g, _) = s.begin_post();
        // The clock thread acknowledges the frame nobody will receive.
        assert!(s.ack(g));
        assert!(!s.pending());
        s.begin_post();
        s.clear_pending();
        assert!(!s.pending(), "a parked clock has nothing in flight");
    }

    #[test]
    fn the_post_delay_is_clamped_below_half_a_frame() {
        assert_eq!(post_delay_100ns(0.0, 40_000), 0);
        assert_eq!(post_delay_100ns(0.25, 40_000), 10_000);
        assert_eq!(post_delay_100ns(0.5, 40_000), 10_000);
        assert_eq!(post_delay_100ns(-1.0, 40_000), 0);
        assert_eq!(post_delay_100ns(f64::NAN, 40_000), 0);
        assert_eq!(FrameClockOptions::default().post_delay_frames, 0.0);
    }

    #[test]
    fn a_frame_that_is_never_acknowledged_is_given_up_after_the_timeout() {
        let posted = 1_000_000;
        // Nothing in flight: free, whatever the times.
        assert_eq!(
            ack_state(false, posted + 10 * ACK_TIMEOUT, posted),
            AckState::Free
        );
        // In flight: skipped until the timeout, then the next tick posts again.
        assert_eq!(ack_state(true, posted, posted), AckState::Waiting);
        assert_eq!(
            ack_state(true, posted + ACK_TIMEOUT - 1, posted),
            AckState::Waiting
        );
        assert_eq!(
            ack_state(true, posted + ACK_TIMEOUT, posted),
            AckState::Overdue
        );
    }

    // A slow but working UI thread (a few frames late) is not disturbed.
    const _: () = assert!(ACK_TIMEOUT > 10 * NOMINAL_PERIOD);

    #[test]
    fn the_clock_runs_exactly_while_animations_hold_it() {
        let c = RunCount::default();
        assert!(!c.is_running());
        // The first acquire starts it, the others do not.
        assert!(c.acquire());
        assert!(!c.acquire());
        assert!(c.is_running());
        assert_eq!(c.get(), 2);
        // Only the last release parks it.
        assert!(!c.release());
        assert!(c.is_running());
        assert!(c.release());
        assert!(!c.is_running());
        // An unmatched release changes nothing, and the next acquire starts it again.
        assert!(!c.release());
        assert_eq!(c.get(), 0);
        assert!(c.acquire());
    }
}
