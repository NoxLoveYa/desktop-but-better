//! CPU load from `GetSystemTimes` (`docs/status-items-extra.md` 6.1, D7): the share of time the processors were not
//! idle between two reads. It counts time, not work, so under turbo it reads lower than Task Manager's "Utility".

use windows::Win32::{
    Foundation::FILETIME,
    System::{
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
        Threading::GetSystemTimes,
    },
};

/// The three counters of `GetSystemTimes`, in 100 ns units. `kernel` includes `idle`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CpuTimes {
    pub idle: u64,
    pub kernel: u64,
    pub user: u64,
}

/// `1 - Δidle / (Δkernel + Δuser)` as a percentage, clamped to 0..=100. `None` when the denominator is zero or negative
/// (two reads at the same tick, a counter that went backwards).
pub(super) fn busy_percent(prev: CpuTimes, now: CpuTimes) -> Option<f32> {
    let delta = |a: u64, b: u64| i128::from(a) - i128::from(b);
    let total = delta(now.kernel, prev.kernel) + delta(now.user, prev.user);
    if total <= 0 {
        return None;
    }
    let idle = delta(now.idle, prev.idle).clamp(0, total);
    Some((100.0 * (1.0 - idle as f64 / total as f64)) as f32)
}

/// The CPU reading over time: the previous counters and the last value.
#[derive(Debug, Default)]
pub(super) struct Cpu {
    prev: Option<CpuTimes>,
    last: Option<f32>,
}

impl Cpu {
    /// The load since the previous call. `None` for the first call (it only sets the baseline). A call with no usable
    /// delta returns the last value.
    pub fn step(&mut self, now: CpuTimes) -> Option<f32> {
        let prev = self.prev.replace(now)?;
        if let Some(percent) = busy_percent(prev, now) {
            self.last = Some(percent);
        }
        self.last
    }

    /// Forgets the baseline and the last value (sampling paused: a delta over the pause would mix it in).
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

fn ticks(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

/// Physical memory in use and in total, in bytes (`GlobalMemoryStatusEx`); `None` when the call fails or reports no
/// memory.
pub(super) fn read_memory() -> Option<(u64, u64)> {
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `status` is a valid out structure with its length set.
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    let total = status.ullTotalPhys;
    (total > 0).then(|| (total.saturating_sub(status.ullAvailPhys), total))
}

/// The counters now; `None` when the call fails.
pub(super) fn read_times() -> Option<CpuTimes> {
    let (mut idle, mut kernel, mut user) = Default::default();
    // SAFETY: three valid out pointers to locals.
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    Some(CpuTimes {
        idle: ticks(idle),
        kernel: ticks(kernel),
        user: ticks(user),
    })
}
