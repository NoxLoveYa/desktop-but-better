//! The waits the two animation clocks ([`crate::frame_clock`] and `backdrop::anim::clock`) share: the compositor
//! clock lookup, the high-resolution timer and the delay on it.

use windows::{
    core::{s, w, PCWSTR},
    Win32::{
        Foundation::{HANDLE, WAIT_OBJECT_0},
        System::{
            LibraryLoader::{GetProcAddress, LoadLibraryW},
            Threading::{
                CreateWaitableTimerExW, SetWaitableTimer, WaitForMultipleObjects, INFINITE,
            },
        },
    },
};

/// `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION` and `TIMER_ALL_ACCESS`.
const TIMER_HIGH_RESOLUTION: u32 = 0x2;
const TIMER_ALL_ACCESS: u32 = 0x001F_0003;

/// `DCompositionWaitForCompositorClock(count, handles, timeout_ms)`: `WAIT_OBJECT_0 + index` when one of
/// `handles` is signalled, `WAIT_OBJECT_0 + count` when the compositor clock ticks, `WAIT_TIMEOUT` when
/// `timeout_ms` has passed.
pub(crate) type WaitForCompositorClock = unsafe extern "system" fn(u32, *const HANDLE, u32) -> u32;

/// The function, looked up once at run time: an import (raw-dylib) of a function that an older `dcomp.dll` does not
/// export would keep the whole program from starting. `None`: not there, the clock falls back to timed waits.
pub(crate) fn compositor_clock_wait() -> Option<WaitForCompositorClock> {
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

/// A new unnamed high-resolution waitable timer as a handle value, 0 when it cannot be made (the caller then posts
/// undelayed and falls back to waits on its event). The caller closes it.
pub(crate) fn high_resolution_timer() -> isize {
    // SAFETY: a plain call creating an unnamed timer.
    unsafe {
        CreateWaitableTimerExW(
            None,
            PCWSTR::null(),
            TIMER_HIGH_RESOLUTION,
            TIMER_ALL_ACCESS,
        )
    }
    .map_or(0, |t| t.0 as isize)
}

/// Waits `delay` (100 ns) on `timer`, or until `event` is signalled; `true` when the delay elapsed (or the timer could
/// not be set), `false` when the event fired (a state change: the caller looks at its flags again).
pub(crate) fn wait_delay(event: HANDLE, timer: HANDLE, delay: i64) -> bool {
    // A negative due time is relative.
    // SAFETY: both handles are live for the clock thread's life.
    if unsafe { SetWaitableTimer(timer, &-delay.max(1), 0, None, None, false) }.is_err() {
        return true;
    }
    // SAFETY: as above.
    let result = unsafe { WaitForMultipleObjects(&[timer, event], false, INFINITE) };
    result.0 == WAIT_OBJECT_0.0
}

#[cfg(test)]
mod tests;
