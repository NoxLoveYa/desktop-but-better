//! Process and window helpers, URL masking. Read only: no input, no focus, no window changes.

use windows::{
    core::BOOL,
    Win32::{
        Foundation::{CloseHandle, FILETIME, HWND, LPARAM, RECT},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                TH32CS_SNAPPROCESS,
            },
            Threading::{
                GetCurrentProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
            },
            WindowsProgramming::QueryProcessCycleTime,
        },
        UI::WindowsAndMessaging::{
            EnumWindows, GetClassNameW, GetWindow, GetWindowRect, GetWindowTextW,
            GetWindowThreadProcessId, IsWindowVisible, GW_OWNER,
        },
    },
};

pub struct Top {
    pub hwnd: HWND,
    pub pid: u32,
    pub class: String,
    pub area: i64,
}

/// Pids of every process whose exe stem equals `name` (case-insensitive, no `.exe`).
pub fn pids_named(name: &str) -> Vec<u32> {
    let mut out = Vec::new();
    // SAFETY: plain snapshot calls; the handle is closed below.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut e = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let len = e
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(e.szExeFile.len());
            let exe = String::from_utf16_lossy(&e.szExeFile[..len]).to_lowercase();
            if exe.strip_suffix(".exe").unwrap_or(&exe) == name.to_lowercase() {
                out.push(e.th32ProcessID);
            }
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

struct Collect {
    pids: Vec<u32>,
    out: Vec<Top>,
}

unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
    // SAFETY: `lp` is the `&mut Collect` passed by `top_windows`, alive for the whole `EnumWindows` call.
    let c = unsafe { &mut *(lp.0 as *mut Collect) };
    let mut pid = 0u32;
    // SAFETY: plain queries on a window handle from the enumeration.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if !c.pids.contains(&pid) || !IsWindowVisible(hwnd).as_bool() {
            return true.into();
        }
        if GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
            return true.into();
        }
        let mut r = RECT::default();
        let _ = GetWindowRect(hwnd, &mut r);
        let mut buf = [0u16; 128];
        let n = GetClassNameW(hwnd, &mut buf) as usize;
        c.out.push(Top {
            hwnd,
            pid,
            class: String::from_utf16_lossy(&buf[..n]),
            area: (r.right - r.left) as i64 * (r.bottom - r.top) as i64,
        });
    }
    true.into()
}

/// Visible, unowned top-level windows of the process named `name`, biggest first.
pub fn top_windows(name: &str) -> Vec<Top> {
    let mut c = Collect {
        pids: pids_named(name),
        out: Vec::new(),
    };
    // SAFETY: `c` outlives the call; the callback only runs inside it.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut c as *mut Collect as isize));
    }
    c.out.sort_by_key(|t| -t.area);
    c.out
}

pub fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    // SAFETY: plain read of a window's text.
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// Class name and owning process of a window; `None` when the window no longer exists.
pub fn window_class_pid(hwnd: HWND) -> Option<(String, u32)> {
    let mut buf = [0u16; 128];
    // SAFETY: plain queries on a window handle (a stale handle makes them fail).
    let (n, pid) = unsafe {
        let n = GetClassNameW(hwnd, &mut buf) as usize;
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        (n, pid)
    };
    (n > 0).then(|| (String::from_utf16_lossy(&buf[..n]), pid))
}

fn ft_100ns(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
}

/// Kernel plus user CPU time of the given processes, in milliseconds.
pub fn cpu_ms(pids: &[u32]) -> u64 {
    let mut total = 0;
    for &pid in pids {
        // SAFETY: handle opened, queried and closed here.
        unsafe {
            let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                continue;
            };
            let (mut c, mut e, mut k, mut u) = Default::default();
            if GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u).is_ok() {
                total += (ft_100ns(k) + ft_100ns(u)) / 10_000;
            }
            let _ = CloseHandle(h);
        }
    }
    total
}

/// (CPU ms, CPU cycles) of this probe.
pub fn own_cost() -> (u64, u64) {
    let (mut c, mut e, mut k, mut u) = Default::default();
    let mut cycles = 0u64;
    // SAFETY: pseudo handle of the current process.
    unsafe {
        let h = GetCurrentProcess();
        let _ = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u);
        let _ = QueryProcessCycleTime(h, &mut cycles);
    }
    ((ft_100ns(k) + ft_100ns(u)) / 10_000, cycles)
}

/// Mask anything that looks like a URL or a host so a printed string never carries one; cut to 80 chars.
pub fn mask(s: &str) -> String {
    let m: Vec<&str> = s
        .split_whitespace()
        .map(|t| {
            if t.contains("://") || t.starts_with("www.") || t.contains(".com/") {
                "<url>"
            } else {
                t
            }
        })
        .collect();
    m.join(" ").chars().take(80).collect()
}
