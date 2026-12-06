//! Processes: the single-instance mutex (7), spawning the watchdog (6.4) and the watchdog's wait on its parent.
//! Build step 7.

use super::{MUTEX_NAME, RESTORE_MUTEX_NAME};
use crate::{Error, Result};
use ::windows::core::{PCWSTR, PWSTR};
use ::windows::Win32::Foundation::{
    CloseHandle, DuplicateHandle, GetLastError, DUPLICATE_HANDLE_OPTIONS, ERROR_ACCESS_DENIED,
    ERROR_ALREADY_EXISTS, FILETIME, HANDLE, WAIT_OBJECT_0,
};
use ::windows::Win32::System::Threading::{
    CreateMutexW, CreateProcessW, DeleteProcThreadAttributeList, GetCurrentProcess, GetProcessId,
    GetProcessTimes, InitializeProcThreadAttributeList, SetPriorityClass,
    UpdateProcThreadAttribute, WaitForSingleObject, CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW,
    EXTENDED_STARTUPINFO_PRESENT, IDLE_PRIORITY_CLASS, INFINITE, LPPROC_THREAD_ATTRIBUTE_LIST,
    NORMAL_PRIORITY_CLASS, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, STARTUPINFOEXW, STARTUPINFOW,
};
use std::ffi::c_void;
use std::mem::size_of;

/// The single-instance mutex, held for the life of the process (7). Closing it (drop) is the only release.
#[derive(Debug)]
pub struct InstanceMutex(HANDLE);

impl Drop for InstanceMutex {
    fn drop(&mut self) {
        // SAFETY: created by `CreateMutexW` below and not used again.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub enum Acquire {
    Acquired(InstanceMutex),
    AlreadyRunning,
}

/// `CreateMutexW(Local\desktop-but-better.dbb)`. `ERROR_ALREADY_EXISTS`, or an access-denied (the owner is another
/// integrity level), means another instance runs.
pub fn acquire_instance() -> Result<Acquire> {
    acquire_named(MUTEX_NAME)
}

/// `--restore` holds this next to the instance mutex, so a refused second `--restore` or guard start can say a restore
/// is in progress instead of "already running". Taken after the instance mutex and dropped before it, so it never
/// exists without the instance being held by a restore. Best effort: a failure only costs the better message.
pub fn mark_restoring() -> Option<InstanceMutex> {
    // SAFETY: the name is a NUL-terminated literal; the handle goes straight into the owning wrapper.
    match unsafe { CreateMutexW(None, false, RESTORE_MUTEX_NAME) } {
        Ok(h) => Some(InstanceMutex(h)),
        Err(e) => {
            log::warn!(
                "restore: marker mutex failed ({e}); a refused start will say \"already running\""
            );
            None
        }
    }
}

fn acquire_named(name: PCWSTR) -> Result<Acquire> {
    // SAFETY: the name is a NUL-terminated literal; `GetLastError` is read right after the call that sets it.
    unsafe {
        match CreateMutexW(None, false, name) {
            Ok(h) => {
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let _ = CloseHandle(h);
                    Ok(Acquire::AlreadyRunning)
                } else {
                    Ok(Acquire::Acquired(InstanceMutex(h)))
                }
            }
            Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => Ok(Acquire::AlreadyRunning),
            Err(e) => Err(Error::Os {
                code: e.code().0,
                op: "CreateMutexW",
            }),
        }
    }
}

fn os_err(op: &'static str) -> Error {
    Error::Os {
        code: ::windows::core::Error::from_thread().code().0,
        op,
    }
}

/// Starts `dbb.exe --watchdog <handle>` (6.4). The child inherits exactly one handle: a duplicate of this process's
/// handle with `SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION`, so there is no PID-reuse race and nothing else leaks.
/// Returns the watchdog's process handle for the wait set (5.4 C); the caller closes it.
pub fn spawn_watchdog() -> Result<HANDLE> {
    let exe = std::env::current_exe()?;
    // SAFETY: every handle and buffer below is owned by this function and released before it returns, except the
    // returned process handle. The attribute list buffer is pointer-aligned and outlives `CreateProcessW`.
    unsafe {
        let me = GetCurrentProcess();
        let mut dup = HANDLE::default();
        DuplicateHandle(
            me,
            me,
            me,
            &mut dup,
            (PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION).0,
            true,
            DUPLICATE_HANDLE_OPTIONS(0),
        )
        .map_err(|e| Error::Os {
            code: e.code().0,
            op: "DuplicateHandle",
        })?;
        let result = create_with_handle(&exe, dup);
        let _ = CloseHandle(dup); // the child holds its own inherited copy
        result
    }
}

/// # Safety
/// `inherit` must be a valid, inheritable handle owned by the caller.
unsafe fn create_with_handle(exe: &std::path::Path, inherit: HANDLE) -> Result<HANDLE> {
    // SAFETY: see the function contract; buffers outlive the calls that use them.
    unsafe {
        let mut size = 0usize;
        // The first call only reports the size (it fails with ERROR_INSUFFICIENT_BUFFER).
        let _ = InitializeProcThreadAttributeList(None, 1, None, &mut size);
        let mut storage = vec![0usize; size.div_ceil(size_of::<usize>()).max(1)];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(storage.as_mut_ptr().cast());
        InitializeProcThreadAttributeList(Some(list), 1, None, &mut size).map_err(|e| {
            Error::Os {
                code: e.code().0,
                op: "InitializeProcThreadAttributeList",
            }
        })?;
        // PROC_THREAD_ATTRIBUTE_HANDLE_LIST (0x00020002): only the listed handle is inherited.
        let handles = [inherit];
        let updated = UpdateProcThreadAttribute(
            list,
            0,
            0x0002_0002,
            Some(handles.as_ptr().cast::<c_void>()),
            size_of::<HANDLE>(),
            None,
            None,
        );
        let out = match updated {
            Ok(()) => spawn(exe, inherit, list),
            Err(e) => Err(Error::Os {
                code: e.code().0,
                op: "UpdateProcThreadAttribute",
            }),
        };
        DeleteProcThreadAttributeList(list);
        out
    }
}

/// # Safety
/// `list` is an initialised attribute list holding the handle list with `inherit`.
unsafe fn spawn(
    exe: &std::path::Path,
    inherit: HANDLE,
    list: LPPROC_THREAD_ATTRIBUTE_LIST,
) -> Result<HANDLE> {
    let mut si = STARTUPINFOEXW {
        StartupInfo: STARTUPINFOW {
            cb: size_of::<STARTUPINFOEXW>() as u32,
            ..Default::default()
        },
        lpAttributeList: list,
    };
    let base = EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW | IDLE_PRIORITY_CLASS;
    // A job that forbids breakaway (some terminals and IDEs) refuses the flag with access denied: retry without it (6.4).
    for (flags, breakaway) in [(base | CREATE_BREAKAWAY_FROM_JOB, true), (base, false)] {
        let mut pi = PROCESS_INFORMATION::default();
        // `CreateProcessW` may write to the command line: give it its own buffer each time.
        let mut cmd: Vec<u16> = format!("\"{}\" --watchdog {}", exe.display(), inherit.0 as usize)
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `cmd` is a NUL-terminated mutable buffer; `si` starts with a `STARTUPINFOW` and has `cb` set for the
        // extended structure; `pi` receives the handles.
        let r = unsafe {
            CreateProcessW(
                PCWSTR::null(),
                Some(PWSTR(cmd.as_mut_ptr())),
                None,
                None,
                true,
                PROCESS_CREATION_FLAGS(flags.0),
                None,
                PCWSTR::null(),
                (&mut si as *mut STARTUPINFOEXW).cast::<STARTUPINFOW>(),
                &mut pi,
            )
        };
        match r {
            Ok(()) => {
                // SAFETY: just returned by `CreateProcessW`; the thread handle is not needed.
                let _ = unsafe { CloseHandle(pi.hThread) };
                if !breakaway {
                    log::warn!("watchdog started without breakaway: a parent job that is killed also kills it (K10)");
                }
                return Ok(pi.hProcess);
            }
            Err(e) if breakaway && e.code() == ERROR_ACCESS_DENIED.to_hresult() => continue,
            Err(e) => {
                return Err(Error::Os {
                    code: e.code().0,
                    op: "CreateProcessW (watchdog)",
                })
            }
        }
    }
    Err(Error::Os {
        code: 0,
        op: "CreateProcessW (watchdog)",
    })
}

/// Creation time of the process behind `h` (6.1); works after it exited.
fn created_of(h: HANDLE) -> Option<u64> {
    let (mut created, mut exit, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: the out-pointers outlive the call.
    unsafe { GetProcessTimes(h, &mut created, &mut exit, &mut kernel, &mut user) }
        .is_ok()
        .then(|| (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

/// The watchdog's wait (6.4 step 1): `handle` is the decimal value of the inherited handle. Blocks in the kernel until
/// that process ends; returns its pid and creation time (for the match against the state file). An invalid handle or a
/// failed wait is an error and restores nothing: a hand-typed `dbb --watchdog 123` must not touch the desktop. `None`
/// when the creation time cannot be read (the watchdog then restores nothing: nothing proves the file is the parent's).
pub fn wait_for_parent(handle: &str) -> Result<Option<(u32, u64)>> {
    let value: usize = handle
        .trim()
        .parse()
        .map_err(|_| Error::BadArgument("--watchdog needs a process handle value"))?;
    let parent = HANDLE(value as *mut c_void);
    // SAFETY: plain calls; an invalid handle makes them fail, and nothing is dereferenced.
    let pid = unsafe { GetProcessId(parent) };
    if pid == 0 {
        return Err(os_err("GetProcessId (watchdog handle)"));
    }
    let created = created_of(parent);
    log::info!("watchdog: watching pid {pid}");
    // SAFETY: a valid handle checked above.
    let r = unsafe { WaitForSingleObject(parent, INFINITE) };
    if r != WAIT_OBJECT_0 {
        return Err(Error::Os {
            code: r.0 as i32,
            op: "WaitForSingleObject (watchdog)",
        });
    }
    log::info!("watchdog: pid {pid} ended");
    // Idle priority only while it sleeps: the restore must not starve behind busy processes at logoff or after a crash.
    // SAFETY: plain call on this process's pseudo handle.
    if let Err(e) = unsafe { SetPriorityClass(GetCurrentProcess(), NORMAL_PRIORITY_CLASS) } {
        log::warn!("watchdog: SetPriorityClass failed: {e}");
    }
    if created.is_none() {
        log::error!(
            "watchdog: GetProcessTimes failed; cannot match the state file to the dead process"
        );
    }
    Ok(created.map(|c| (pid, c)))
}
