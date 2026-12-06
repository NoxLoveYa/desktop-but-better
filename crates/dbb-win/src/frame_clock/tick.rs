//! The clock thread: the dcomp wait, the pacing of one tick and the post of its frame.

use std::sync::atomic::Ordering;

use windows::{
    core::{s, w},
    Win32::{
        Foundation::{HANDLE, HWND, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::{
            LibraryLoader::{GetProcAddress, LoadLibraryW},
            Threading::{
                GetCurrentThread, SetThreadPriority, SetWaitableTimer, WaitForMultipleObjects,
                WaitForSingleObject, INFINITE, THREAD_PRIORITY_HIGHEST,
            },
        },
        UI::WindowsAndMessaging::PostMessageW,
    },
};

use super::{ack_state, post_delay_100ns, AckState, Pacer, Shared, ACK_TIMEOUT};
use crate::clock::qpc_100ns;
use std::sync::Arc;

/// `DCompositionWaitForCompositorClock(count, handles, timeout_ms)`: `WAIT_OBJECT_0 + index` when one of
/// `handles` is signalled, `WAIT_OBJECT_0 + count` when the compositor clock ticks, `WAIT_TIMEOUT`.
pub(super) type WaitForCompositorClock = unsafe extern "system" fn(u32, *const HANDLE, u32) -> u32;

/// Looked up once at run time: an import would keep the program from starting on a Windows without it.
pub(super) fn compositor_clock_wait() -> Option<WaitForCompositorClock> {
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

pub(super) struct ThreadContext {
    pub(super) shared: Arc<Shared>,
    pub(super) event: isize,
    pub(super) timer: isize,
    pub(super) hwnd: isize,
    pub(super) message: u32,
    pub(super) delay_frames: f64,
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

/// The clock thread: parked while no animation runs, else one tick and one posted frame per compositor frame.
pub(super) fn clock_thread(ctx: ThreadContext) {
    let shared = &*ctx.shared;
    let event = HANDLE(ctx.event as *mut _);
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
        let Some((woke_at, from_clock)) = wait_tick(&ctx, wait_for_clock, period) else {
            continue;
        };
        post_frame(&ctx, &mut pacer, woke_at, from_clock);
    }
}

/// Waits for one tick: the compositor clock, or the timed fallback. Returns when it was woken and whether the compositor
/// clock ticked; `None` for a control event (a state change: the caller looks at its flags again).
fn wait_tick(
    ctx: &ThreadContext,
    wait_for_clock: Option<WaitForCompositorClock>,
    period: i64,
) -> Option<(i64, bool)> {
    let shared = &*ctx.shared;
    let event = HANDLE(ctx.event as *mut _);
    let timer = HANDLE(ctx.timer as *mut _);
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
        r if r == WAIT_OBJECT_0.0 => return None,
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
                    return None;
                }
            } else {
                // SAFETY: as above.
                let ms = (period as f64 / 10_000.0).ceil().max(1.0) as u32;
                if unsafe { WaitForSingleObject(event, ms) } == WAIT_OBJECT_0 {
                    return None;
                }
            }
            false
        }
    };
    Some((woke_at, from_clock))
}

/// Posts the frame of the tick that woke the thread at `woke_at`, unless the last frame is still in flight or a control
/// event arrives during the post delay.
fn post_frame(ctx: &ThreadContext, pacer: &mut Pacer, woke_at: i64, from_clock: bool) {
    let shared = &*ctx.shared;
    let event = HANDLE(ctx.event as *mut _);
    let timer = HANDLE(ctx.timer as *mut _);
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
            return;
        }
        // The last frame was never acknowledged: post this one on top of it.
        AckState::Overdue => true,
    };
    // The delay, counted from the compositor's tick. A control event during it drops this tick.
    if from_clock && ctx.timer != 0 {
        let delay = post_delay_100ns(ctx.delay_frames, frame.period) - (qpc_100ns() - woke_at);
        if delay > 0 && !wait_delay(event, timer, delay) {
            return;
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
