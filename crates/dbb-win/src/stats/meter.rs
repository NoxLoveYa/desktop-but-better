//! What a read cost in thread CPU time. Wall time would count the moments the thread was preempted (the worker may run
//! at a low priority, and the kernel thunks wait on the GPU scheduler). `QueryThreadCycleTime` counts the cycles this
//! thread ran; the rate that turns cycles into microseconds is measured once per process against the performance
//! counter (`Instant`).

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows::Win32::System::{
    Threading::GetCurrentThread, WindowsProgramming::QueryThreadCycleTime,
};

/// Spins for the calibration; the best of a few is taken, so a preempted spin does not lower the rate.
const CALIBRATION_SPIN: Duration = Duration::from_millis(1);
const CALIBRATION_ROUNDS: usize = 3;

fn thread_cycles() -> u64 {
    let mut cycles = 0u64;
    // SAFETY: the pseudo handle of the current thread and a valid out pointer.
    let _ = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
    cycles
}

/// Cycles per microsecond of this thread's clock.
fn cycles_per_us() -> f64 {
    static RATE: OnceLock<f64> = OnceLock::new();
    *RATE.get_or_init(|| {
        (0..CALIBRATION_ROUNDS)
            .map(|_| {
                let (cycles, start) = (thread_cycles(), Instant::now());
                while start.elapsed() < CALIBRATION_SPIN {
                    std::hint::spin_loop();
                }
                let us = start.elapsed().as_secs_f64() * 1e6;
                thread_cycles().saturating_sub(cycles) as f64 / us
            })
            .fold(0.0, f64::max)
    })
}

/// `cycles` at `per_us` cycles per microsecond, rounded up to a whole microsecond (a read that ran is never 0).
pub(super) fn cycles_to_us(cycles: u64, per_us: f64) -> u32 {
    if cycles == 0 || per_us <= 0.0 {
        return 0;
    }
    (cycles as f64 / per_us).ceil().min(f64::from(u32::MAX)) as u32
}

/// Runs `read` and returns its value with the thread CPU microseconds it took.
pub(super) fn timed<T>(read: impl FnOnce() -> T) -> (T, u32) {
    let rate = cycles_per_us();
    let before = thread_cycles();
    let value = read();
    let cycles = thread_cycles().saturating_sub(before);
    (value, cycles_to_us(cycles, rate))
}
