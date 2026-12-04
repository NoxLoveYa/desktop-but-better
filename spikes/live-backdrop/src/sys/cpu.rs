//! Process and thread CPU time for the idle check (A4).
//!
//! `GetProcessTimes` only advances in ticks of the 15.6 ms timer, which cannot show a
//! 5 ms budget. The cycle counters (`QueryProcessCycleTime`, `QueryThreadCycleTime`) count
//! TSC cycles; `Calibration` turns them into milliseconds from a short TSC vs QPC run.

use std::time::Duration;

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{CloseHandle, LocalFree, FILETIME, HANDLE, HLOCAL, HMODULE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD,
                THREADENTRY32,
            },
            LibraryLoader::{
                GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            },
            Threading::{
                GetCurrentProcess, GetCurrentProcessId, GetCurrentThread, GetCurrentThreadId,
                GetProcessTimes,
                GetThreadDescription, GetThreadTimes, OpenThread, THREAD_QUERY_INFORMATION,
                THREAD_QUERY_LIMITED_INFORMATION,
            },
            WindowsProgramming::{QueryProcessCycleTime, QueryThreadCycleTime},
        },
    },
};

use super::win::qpc_100ns;

/// CPU time used so far, two ways.
#[derive(Clone, Copy, Debug, Default)]
pub struct CpuSample {
    /// Kernel + user time of `GetProcessTimes` / `GetThreadTimes`, in ms (15.6 ms ticks).
    pub tick_ms: f64,
    /// Cycles of the TSC clock.
    pub cycles: u64,
}

impl CpuSample {
    pub fn since(self, earlier: CpuSample) -> CpuSample {
        CpuSample {
            tick_ms: self.tick_ms - earlier.tick_ms,
            cycles: self.cycles.saturating_sub(earlier.cycles),
        }
    }

    pub fn minus(self, other: CpuSample) -> CpuSample {
        CpuSample {
            tick_ms: self.tick_ms - other.tick_ms,
            cycles: self.cycles.saturating_sub(other.cycles),
        }
    }
}

fn filetime_ms(ft: FILETIME) -> f64 {
    let ticks = (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime);
    ticks as f64 / 10_000.0
}

pub fn process_sample() -> CpuSample {
    let process = unsafe { GetCurrentProcess() };
    let (mut c, mut e, mut k, mut u) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    let tick_ms = if unsafe { GetProcessTimes(process, &mut c, &mut e, &mut k, &mut u) }.is_ok() {
        filetime_ms(k) + filetime_ms(u)
    } else {
        0.0
    };
    let mut cycles = 0u64;
    let _ = unsafe { QueryProcessCycleTime(process, &mut cycles) };
    CpuSample { tick_ms, cycles }
}

/// TSC-clock cycles the calling thread has used so far (`Calibration::ms` turns a difference
/// into milliseconds). Cheap enough to read around every captured frame.
pub fn current_thread_cycles() -> u64 {
    let mut cycles = 0u64;
    // SAFETY: the pseudo handle of the current thread is always valid.
    let _ = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
    cycles
}

/// A handle to one thread of this process, to read its CPU time from another thread.
pub struct ThreadCpu(HANDLE);

// A thread handle is just a kernel object reference.
unsafe impl Send for ThreadCpu {}
unsafe impl Sync for ThreadCpu {}

impl ThreadCpu {
    /// The calling thread.
    pub fn of_current() -> Option<Self> {
        unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, GetCurrentThreadId()) }
            .ok()
            .map(Self)
    }

    pub fn sample(&self) -> CpuSample {
        let (mut c, mut e, mut k, mut u) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        let tick_ms = if unsafe { GetThreadTimes(self.0, &mut c, &mut e, &mut k, &mut u) }.is_ok() {
            filetime_ms(k) + filetime_ms(u)
        } else {
            0.0
        };
        let mut cycles = 0u64;
        let _ = unsafe { QueryThreadCycleTime(self.0, &mut cycles) };
        CpuSample { tick_ms, cycles }
    }
}

impl Drop for ThreadCpu {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Cycle count of every thread of this process, with its name when it has one. Used to find
/// which thread is responsible for CPU time in the idle check.
pub fn thread_cycles() -> Vec<(u32, String, u64)> {
    let mut out = Vec::new();
    let pid = unsafe { GetCurrentProcessId() };
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }) else {
        return out;
    };
    let mut entry = THREADENTRY32 {
        dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut more = unsafe { Thread32First(snapshot, &mut entry) }.is_ok();
    while more {
        if entry.th32OwnerProcessID == pid {
            // The start address needs THREAD_QUERY_INFORMATION; threads of this process allow it.
            if let Ok(handle) = unsafe {
                OpenThread(
                    THREAD_QUERY_INFORMATION | THREAD_QUERY_LIMITED_INFORMATION,
                    false,
                    entry.th32ThreadID,
                )
            } {
                let mut cycles = 0u64;
                let _ = unsafe { QueryThreadCycleTime(handle, &mut cycles) };
                let mut name = unsafe { GetThreadDescription(handle) }
                    .ok()
                    .map(|p| {
                        let s = unsafe { p.to_string() }.unwrap_or_default();
                        unsafe { LocalFree(Some(HLOCAL(p.0 as *mut _))) };
                        s
                    })
                    .unwrap_or_default();
                if name.is_empty() {
                    name = start_module(handle);
                }
                let _ = unsafe { CloseHandle(handle) };
                out.push((entry.th32ThreadID, name, cycles));
            }
        }
        more = unsafe { Thread32Next(snapshot, &mut entry) }.is_ok();
    }
    let _ = unsafe { CloseHandle(snapshot) };
    out
}

#[link(name = "ntdll")]
extern "system" {
    fn NtQueryInformationThread(
        thread: HANDLE,
        class: i32,
        info: *mut std::ffi::c_void,
        len: u32,
        returned: *mut u32,
    ) -> i32;
}

/// `ThreadQuerySetWin32StartAddress`.
const THREAD_WIN32_START_ADDRESS: i32 = 9;

/// The module the thread started in, as `(from dll.dll)`; empty when unknown.
fn start_module(handle: HANDLE) -> String {
    let mut address: usize = 0;
    let status = unsafe {
        NtQueryInformationThread(
            handle,
            THREAD_WIN32_START_ADDRESS,
            &mut address as *mut usize as *mut std::ffi::c_void,
            std::mem::size_of::<usize>() as u32,
            std::ptr::null_mut(),
        )
    };
    if status != 0 || address == 0 {
        return String::new();
    }
    let mut module = HMODULE::default();
    if unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(address as *const u16),
            &mut module,
        )
    }
    .is_err()
    {
        return String::new();
    }
    let mut buf = [0u16; 260];
    let n = unsafe { GetModuleFileNameW(Some(module), &mut buf) } as usize;
    let path = String::from_utf16_lossy(&buf[..n.min(buf.len())]);
    let file = path.rsplit('\\').next().unwrap_or("");
    if file.is_empty() {
        String::new()
    } else {
        format!("(started in {file})")
    }
}

/// True for a thread that belongs to the graphics stack (GPU user-mode driver, DXGI,
/// Direct3D, DirectComposition) rather than to the app: `thread_cycles` names such a thread
/// after the module it started in.
pub fn is_graphics_thread(name: &str) -> bool {
    let Some(module) = name.strip_prefix("(started in ") else {
        return false;
    };
    let module = module.to_ascii_lowercase();
    ["nv", "atid", "amdx", "amdd", "igd", "ig9", "dxgi", "d3d", "dcomp"]
        .iter()
        .any(|p| module.starts_with(p))
}

/// Per-thread cycle growth between two `thread_cycles` readings, biggest first, threads
/// that did nothing left out.
pub fn thread_growth(
    before: &[(u32, String, u64)],
    after: &[(u32, String, u64)],
) -> Vec<(u32, String, u64)> {
    let mut out: Vec<(u32, String, u64)> = after
        .iter()
        .filter_map(|(tid, name, now)| {
            let was = before
                .iter()
                .find(|(t, _, _)| t == tid)
                .map_or(0, |(_, _, c)| *c);
            (*now > was).then(|| (*tid, name.clone(), now - was))
        })
        .collect();
    out.sort_by_key(|e| std::cmp::Reverse(e.2));
    out
}

/// TSC cycles per millisecond, measured against the QPC clock.
#[derive(Clone, Copy, Debug)]
pub struct Calibration {
    pub cycles_per_ms: f64,
}

impl Calibration {
    /// Measured once (about 100 ms, the first time) and kept: the app asks for it at start so
    /// that a later report never sleeps on the thread that is switching option B.
    pub fn cached() -> Option<Self> {
        static CAL: std::sync::OnceLock<Option<Calibration>> = std::sync::OnceLock::new();
        *CAL.get_or_init(Self::measure)
    }

    /// Takes about 100 ms (a sleep, not a spin).
    pub fn measure() -> Option<Self> {
        let (t0, c0) = (qpc_100ns(), tsc()?);
        std::thread::sleep(Duration::from_millis(100));
        let (t1, c1) = (qpc_100ns(), tsc()?);
        let ms = (t1 - t0) as f64 / 10_000.0;
        (ms > 0.0 && c1 > c0).then(|| Self {
            cycles_per_ms: (c1 - c0) as f64 / ms,
        })
    }

    pub fn ms(&self, cycles: u64) -> f64 {
        cycles as f64 / self.cycles_per_ms
    }
}

#[cfg(target_arch = "x86_64")]
fn tsc() -> Option<u64> {
    // Safety: `rdtsc` has no preconditions.
    Some(unsafe { core::arch::x86_64::_rdtsc() })
}

#[cfg(not(target_arch = "x86_64"))]
fn tsc() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphics_threads_are_told_apart_by_start_module() {
        assert!(is_graphics_thread("(started in nvwgf2umx.dll)"));
        assert!(is_graphics_thread("(started in DXGI.dll)"));
        assert!(is_graphics_thread("(started in d3d12.dll)"));
        assert!(!is_graphics_thread("(started in ntdll.dll)"));
        assert!(!is_graphics_thread("(started in live-backdrop.exe)"));
        assert!(!is_graphics_thread("test driver"));
        assert!(!is_graphics_thread(""));
    }

    #[test]
    fn growth_is_sorted_and_skips_idle_threads() {
        let before = vec![(1, "a".to_string(), 100), (2, "b".to_string(), 50)];
        let after = vec![
            (1, "a".to_string(), 150),
            (2, "b".to_string(), 50),
            (3, "c".to_string(), 400),
        ];
        let grown = thread_growth(&before, &after);
        assert_eq!(grown, vec![(3, "c".to_string(), 400), (1, "a".to_string(), 50)]);
    }

    #[test]
    fn sample_arithmetic() {
        let a = CpuSample {
            tick_ms: 10.0,
            cycles: 100,
        };
        let b = CpuSample {
            tick_ms: 4.0,
            cycles: 30,
        };
        assert_eq!(a.since(b).cycles, 70);
        assert_eq!(b.since(a).cycles, 0); // saturates
        assert_eq!(a.minus(b).tick_ms, 6.0);
    }
}
