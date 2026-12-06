//! The animation clock: a thread that runs only while an animation does.
//!
//! While no animation runs it is parked in `WaitForSingleObject(INFINITE)`: no wake-up, no timer. The
//! tracker switches it on with [`AnimClock::set_running`] when the first
//! animation starts and off when the last one ends. While it runs it waits on the compositor clock
//! (`DCompositionWaitForCompositorClock`, build 22000+: it returns when DWM starts composing a
//! frame), and posts one `CMD_TICK` thread message to the tracker thread per tick, thinned to the
//! tick rate asked for (the glass's frame cap: the bar never shows more, and every tick makes DWM
//! produce a mirror frame). The tracker answers by laying the animated thumbnails out for the next
//! frame.
//!
//! The tick is **posted half a frame after the clock ticked**. DWM latches what it draws for a frame at
//! the tick; an update that arrives within microseconds of it (a thread hop after the wake-up) is a coin
//! flip between that frame and the next, and the mirror's animation then jittered by a frame, at random
//! (measured: the screen's window moved smoothly, the mirror's thumbnail alternated one frame
//! behind and one ahead). Half a frame later the update is always for the next frame but one. The delay is a
//! high-resolution waitable timer, so there is no busy wait.
//!
//! The compositor clock can stop (the display is off or occluded, DWM has nothing to compose and the
//! wait times out): a timeout also ticks, so an animation still runs to its end by wall time. A wait
//! that fails at once (the function is not there, an error status) falls back to a timed wait of one
//! frame on the control event, so the thread cannot spin.
//!
//! `DCompositionWaitForCompositorClock` is looked up in `dcomp.dll` at run time (`LoadLibraryW`,
//! `GetProcAddress`): an import would stop the program on a build of Windows without it.

use std::{
    sync::{
        atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
};

use windows::{
    core::{s, w, PCWSTR},
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::LibraryLoader::{GetProcAddress, LoadLibraryW},
        System::Threading::{
            CreateEventW, CreateWaitableTimerExW, GetCurrentThread, SetEvent, SetThreadPriority,
            SetWaitableTimer, WaitForMultipleObjects, WaitForSingleObject, INFINITE,
            THREAD_PRIORITY_HIGHEST,
        },
    },
};

use super::super::{
    error::{win32, BackdropError, Result},
    win_events::post_command,
};
use crate::clock::{qpc_100ns, thread_cycles};

/// `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION` and `TIMER_ALL_ACCESS`.
const TIMER_HIGH_RESOLUTION: u32 = 0x2;
const TIMER_ALL_ACCESS: u32 = 0x001F_0003;

/// How long after the compositor's tick the update is posted, in compositor frames.
pub const DEFAULT_POST_DELAY_FRAMES: f64 = 0.5;

/// `DCompositionWaitForCompositorClock(count, handles, timeout_ms)`: waits until the compositor clock
/// ticks (`WAIT_OBJECT_0 + count`), one of `handles` is signalled (`WAIT_OBJECT_0 + index`) or
/// `timeout_ms` has passed (`WAIT_TIMEOUT`).
type WaitForCompositorClock = unsafe extern "system" fn(u32, *const HANDLE, u32) -> u32;

/// The function, looked up once at run time: an import (raw-dylib) of a function that an older
/// `dcomp.dll` does not export would keep the whole program from starting. `None`: not there, the
/// clock falls back to timed waits.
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

/// What the clock thread and the tracker share.
#[derive(Debug, Default)]
pub struct ClockShared {
    running: AtomicBool,
    quit: AtomicBool,
    /// A tick was posted and the tracker has not handled it yet: no second one is posted.
    pub pending: AtomicBool,
    /// Returns from a wait (compositor ticks, timeouts and control changes).
    pub wakeups: AtomicU64,
    /// Ticks posted to the tracker.
    pub ticks: AtomicU64,
    /// When the wait that produced the last posted tick returned ([`qpc_100ns`] units): the time of the
    /// compositor frame, as steady as the wake-up is. The tracker evaluates the poses from this and not
    /// from the time its own handler runs (a thread hop later, by a varying amount).
    pub tick_at: AtomicI64,
    /// Waits that returned because the compositor clock ticked.
    pub clock_ticks: AtomicU64,
    /// Waits that timed out or failed (the compositor clock stopped, or the function is not there).
    pub fallback_ticks: AtomicU64,
    /// TSC cycles the clock thread has used so far, for the cost figures of tests.
    pub cycles: AtomicU64,
}

/// The tick interval to keep, 100 ns (0: every compositor frame).
fn min_interval(fps_cap: u32) -> i64 {
    if fps_cap == 0 {
        0
    } else {
        10_000_000 / i64::from(fps_cap)
    }
}

/// Whether a tick at `now` may be posted: at least one cap interval (less half a millisecond, so the
/// frame that falls just short of it is not skipped for a whole extra frame) after the last one.
pub fn tick_due(now: i64, last: Option<i64>, interval: i64) -> bool {
    match last {
        Some(last) => now - last >= interval - 5_000,
        None => true,
    }
}

/// The clock thread and its control event. Dropping it stops and joins the thread.
pub struct AnimClock {
    shared: Arc<ClockShared>,
    event: isize,
    /// The high-resolution timer of the post delay, 0 when there is none.
    timer: isize,
    thread: Option<JoinHandle<()>>,
}

/// The post delay in 100 ns units for a display with a frame of `frame_ms`.
fn post_delay_100ns(frame_ms: f64) -> i64 {
    (DEFAULT_POST_DELAY_FRAMES * frame_ms * 10_000.0).round() as i64
}

impl AnimClock {
    /// Starts the (parked) thread. Its ticks go to thread `target` as command `command`, at most
    /// `fps_cap` per second (0: every compositor frame); `frame_ms` is the display's frame time.
    pub fn start(target: u32, command: usize, fps_cap: u32, frame_ms: f64) -> Result<Self> {
        // Auto-reset: one `SetEvent` releases one wait.
        // SAFETY: a plain call creating an unnamed event.
        let event =
            unsafe { CreateEventW(None, false, false, None) }.map_err(win32("CreateEventW"))?;
        let shared = Arc::new(ClockShared::default());
        let thread_shared = shared.clone();
        let event_value = event.0 as isize;
        // A timer that cannot be made leaves the post undelayed: the ticks still work, less steadily.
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
        let delay = if timer == 0 {
            0
        } else {
            post_delay_100ns(frame_ms)
        };
        let thread = thread::Builder::new()
            .name("anim-clock".into())
            .spawn(move || {
                clock_thread(
                    &thread_shared,
                    (HANDLE(event_value as *mut _), HANDLE(timer as *mut _)),
                    delay,
                    (target, command),
                    fps_cap,
                    frame_ms,
                )
            })
            .map_err(|e| {
                // SAFETY: both handles were created above and are closed once.
                let _ = unsafe { CloseHandle(event) };
                if timer != 0 {
                    let _ = unsafe { CloseHandle(HANDLE(timer as *mut _)) };
                }
                BackdropError::Thread(e)
            })?;
        Ok(Self {
            shared,
            event: event_value,
            timer,
            thread: Some(thread),
        })
    }

    /// The counters the clock thread shares with the tracker.
    pub fn shared(&self) -> Arc<ClockShared> {
        self.shared.clone()
    }

    fn signal(&self) {
        // SAFETY: the event handle lives until stop.
        let _ = unsafe { SetEvent(HANDLE(self.event as *mut _)) };
    }

    /// Runs (`true`) or parks (`false`) the clock. Idempotent.
    pub fn set_running(&self, on: bool) {
        if self.shared.running.swap(on, Ordering::SeqCst) != on {
            self.signal();
        }
    }

    #[cfg(test)]
    pub fn is_running(&self) -> bool {
        self.shared.running.load(Ordering::SeqCst)
    }

    /// Stops and joins the thread. Safe to call twice.
    pub fn stop(&mut self) {
        let Some(t) = self.thread.take() else {
            return;
        };
        self.shared.quit.store(true, Ordering::SeqCst);
        self.signal();
        let _ = t.join();
        // SAFETY: the thread is gone; the handles were created by start and are closed once.
        let _ = unsafe { CloseHandle(HANDLE(self.event as *mut _)) };
        if self.timer != 0 {
            let _ = unsafe { CloseHandle(HANDLE(self.timer as *mut _)) };
        }
    }
}

impl Drop for AnimClock {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Waits `delay` (100 ns) on `timer`, or until `event` is signalled; false when the event was (a state
/// change: the caller looks at its flags again).
fn wait_delay(event: HANDLE, timer: HANDLE, delay: i64) -> bool {
    // A negative due time is relative.
    // SAFETY: both handles are live for the clock thread's life.
    if unsafe { SetWaitableTimer(timer, &-delay, 0, None, None, false) }.is_err() {
        return true;
    }
    // SAFETY: as above.
    let result = unsafe { WaitForMultipleObjects(&[timer, event], false, INFINITE) };
    result.0 == WAIT_OBJECT_0.0
}

fn clock_thread(
    shared: &ClockShared,
    (event, timer): (HANDLE, HANDLE),
    delay: i64,
    (target, command): (u32, usize),
    fps_cap: u32,
    frame_ms: f64,
) {
    // The thread does one small thing per compositor frame and must wake on time (a late tick is a
    // frame of animation in the wrong place): a priority above the normal one costs nothing while it is
    // parked.
    // SAFETY: the pseudo handle of the current thread is always valid.
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
    let interval = min_interval(fps_cap);
    // A wait that times out ticks: twice a frame, at least 8 ms.
    let timeout_ms = (frame_ms * 2.0).ceil().clamp(8.0, 50.0) as u32;
    let mut last_tick: Option<i64> = None;
    let wait_for_clock = compositor_clock_wait();
    loop {
        if shared.quit.load(Ordering::SeqCst) {
            break;
        }
        if !shared.running.load(Ordering::SeqCst) {
            // Parked: no wake-up until the tracker starts an animation (or the clock is stopped).
            last_tick = None;
            shared.cycles.store(thread_cycles(), Ordering::Relaxed);
            // SAFETY: event is live for the thread's life.
            unsafe { WaitForSingleObject(event, INFINITE) };
            continue;
        }
        let result = match wait_for_clock {
            // SAFETY: wait has the signature of DCompositionWaitForCompositorClock; event is one live handle.
            Some(wait) => unsafe { wait(1, &event, timeout_ms) },
            None => WAIT_FAILED.0,
        };
        let woke_at = qpc_100ns();
        shared.wakeups.fetch_add(1, Ordering::Relaxed);
        let ticked = match result {
            // The control event: a state change, look at the flags again.
            r if r == WAIT_OBJECT_0.0 => continue,
            // `WAIT_OBJECT_0 + count`: the compositor clock ticked.
            1 => {
                shared.clock_ticks.fetch_add(1, Ordering::Relaxed);
                true
            }
            r if r == WAIT_TIMEOUT.0 => {
                shared.fallback_ticks.fetch_add(1, Ordering::Relaxed);
                true
            }
            // Failed or occluded at once: wait one frame on the control event instead.
            _ => {
                shared.fallback_ticks.fetch_add(1, Ordering::Relaxed);
                // SAFETY: as above.
                let r = unsafe { WaitForSingleObject(event, frame_ms.ceil().max(1.0) as u32) };
                r != WAIT_OBJECT_0
            }
        };
        if ticked {
            let now = woke_at;
            if tick_due(now, last_tick, interval) && !shared.pending.load(Ordering::SeqCst) {
                last_tick = Some(now);
                // Half a frame after the tick (see the module comment). A control event during the wait
                // (stop, park) drops this tick.
                if delay > 0 && !wait_delay(event, timer, delay) {
                    continue;
                }
                if shared.pending.swap(true, Ordering::SeqCst) {
                    continue;
                }
                shared.tick_at.store(now, Ordering::SeqCst);
                shared.ticks.fetch_add(1, Ordering::Relaxed);
                if !post_command(target, command) {
                    // The tracker thread is gone: nobody will clear the flag.
                    shared.pending.store(false, Ordering::SeqCst);
                }
            }
        }
        shared.cycles.store(thread_cycles(), Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn ticks_are_thinned_to_the_cap() {
        let interval = min_interval(60);
        assert_eq!(interval, 166_666);
        assert_eq!(min_interval(0), 0);
        let ms = |n: i64| n * 10_000;
        // The first tick is always due; then one per interval, give or take the half millisecond.
        assert!(tick_due(ms(5), None, interval));
        assert!(!tick_due(ms(5) + ms(4), Some(ms(5)), interval));
        assert!(!tick_due(ms(5) + ms(15), Some(ms(5)), interval));
        assert!(tick_due(ms(5) + 166_000, Some(ms(5)), interval));
        assert!(tick_due(ms(5) + ms(17), Some(ms(5)), interval));
        // Uncapped: every tick.
        assert!(tick_due(ms(5) + 1, Some(ms(5)), 0));
        // A 280 Hz clock with a 60 fps cap gives about 60 ticks over a second.
        let mut last = None;
        let mut due = 0;
        let mut now = 0i64;
        while now < ms(1000) {
            if tick_due(now, last, interval) {
                due += 1;
                last = Some(now);
            }
            now += 35_714; // 3.5714 ms
        }
        assert!((55..=62).contains(&due), "{due}");
    }

    #[test]
    fn a_parked_clock_makes_no_wakeups_and_a_running_one_ticks_the_target_thread() {
        // The target is this test thread: it only needs a thread id that can receive messages, so
        // the "tracker" is a thread that blocks in GetMessage.
        let (tx, rx) = std::sync::mpsc::channel();
        let target = thread::spawn(move || {
            use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG};
            tx.send(unsafe { windows::Win32::System::Threading::GetCurrentThreadId() })
                .unwrap();
            let mut msg = MSG::default();
            let mut ticks = 0u32;
            while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
                if msg.wParam.0 == 9 {
                    ticks += 1;
                }
                if msg.wParam.0 == 99 {
                    break;
                }
            }
            ticks
        });
        let tid = rx.recv().unwrap();
        let mut clock = AnimClock::start(tid, 9, 0, 3.6).expect("clock");
        let shared = clock.shared();
        // Parked: nothing for 150 ms.
        thread::sleep(Duration::from_millis(150));
        assert_eq!(shared.wakeups.load(Ordering::Relaxed), 0);
        assert!(!clock.is_running());
        // Running: ticks arrive (compositor ticks or the timeout fallback), and the pending flag
        // holds the next one back until the tracker has taken this one.
        clock.set_running(true);
        let started = Instant::now();
        while shared.ticks.load(Ordering::Relaxed) == 0
            && started.elapsed() < Duration::from_secs(2)
        {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(shared.ticks.load(Ordering::Relaxed) >= 1);
        let first = shared.ticks.load(Ordering::Relaxed);
        thread::sleep(Duration::from_millis(100));
        assert_eq!(
            shared.ticks.load(Ordering::Relaxed),
            first,
            "no second tick while one is pending"
        );
        shared.pending.store(false, Ordering::SeqCst);
        thread::sleep(Duration::from_millis(100));
        assert!(shared.ticks.load(Ordering::Relaxed) > first);
        // Parked again: the wake-ups stop.
        clock.set_running(false);
        thread::sleep(Duration::from_millis(60));
        let parked_at = shared.wakeups.load(Ordering::Relaxed);
        thread::sleep(Duration::from_millis(150));
        assert_eq!(shared.wakeups.load(Ordering::Relaxed), parked_at);
        clock.stop();
        clock.stop();
        post_command(tid, 99);
        let ticks = target.join().unwrap();
        assert!(ticks >= 2, "{ticks}");
    }
}
