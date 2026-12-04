//! Clocks: the query-performance counter (the clock of capture frame timestamps) and the DWM
//! frame boundary.

use windows::Win32::{
    Graphics::Dwm::DwmFlush,
    System::{
        Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
        Threading::GetCurrentThread,
        WindowsProgramming::QueryThreadCycleTime,
    },
};

/// Query-performance-counter time in 100 ns units, the clock of `SystemRelativeTime` on
/// capture frames.
pub fn qpc_100ns() -> i64 {
    let (mut counter, mut freq) = (0i64, 0i64);
    // SAFETY: both pointers are to live locals; the calls only write through them.
    unsafe {
        let _ = QueryPerformanceCounter(&mut counter);
        let _ = QueryPerformanceFrequency(&mut freq);
    }
    if freq == 0 {
        return 0;
    }
    (counter as i128 * 10_000_000 / freq as i128) as i64
}

/// TSC cycles the calling thread has used so far: cheap enough to read around every handled
/// event, for the CPU-cost figures of tests (the spike calibrates them into milliseconds).
pub fn thread_cycles() -> u64 {
    let mut cycles = 0u64;
    // SAFETY: the pseudo handle of the current thread is always valid; `cycles` is a live local.
    let _ = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
    cycles
}

/// Blocks until DWM has presented its next frame: whatever was hidden or shown before the
/// call is part of the desktop image by the time it returns.
pub fn dwm_flush() {
    // SAFETY: a plain call with no arguments.
    let _ = unsafe { DwmFlush() };
}
