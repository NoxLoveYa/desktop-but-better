//! The audio sessions of one active endpoint (`IAudioSessionManager2`), read-only: no volume or mute is touched.

use windows::{
    core::{Interface, PWSTR},
    Win32::{
        Foundation::{CloseHandle, S_OK},
        Media::Audio::{
            AudioSessionStateActive, AudioSessionStateExpired, AudioSessionStateInactive,
            IAudioSessionControl2, IAudioSessionManager2, IMMDevice,
        },
        System::{
            Com::{CoTaskMemFree, CLSCTX_ALL},
            Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
    },
};

/// Prints one line per session of `device`; returns how many there were, or the error text.
pub fn dump(device: &IMMDevice) -> Result<usize, String> {
    // SAFETY: plain COM calls on interfaces owned by this thread.
    unsafe {
        let manager: IAudioSessionManager2 = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("Activate(IAudioSessionManager2): {e}"))?;
        let list = manager
            .GetSessionEnumerator()
            .map_err(|e| format!("GetSessionEnumerator: {e}"))?;
        let count = list.GetCount().map_err(|e| format!("GetCount: {e}"))?;
        for i in 0..count {
            match list
                .GetSession(i)
                .and_then(|c| c.cast::<IAudioSessionControl2>())
            {
                Ok(control) => println!("      {}", describe(&control)),
                Err(e) => println!("      session {i}: error {e}"),
            }
        }
        Ok(count.max(0) as usize)
    }
}

fn describe(control: &IAudioSessionControl2) -> String {
    // SAFETY: plain COM calls; every string from Core Audio is freed by `take`.
    unsafe {
        let pid = control.GetProcessId().unwrap_or(0);
        let state = match control.GetState() {
            Ok(s) if s == AudioSessionStateActive => "Active",
            Ok(s) if s == AudioSessionStateInactive => "Inactive",
            Ok(s) if s == AudioSessionStateExpired => "Expired",
            _ => "?",
        };
        let system = control.IsSystemSoundsSession() == S_OK;
        let name = control.GetDisplayName().ok().map(take).unwrap_or_default();
        let ident = control
            .GetSessionIdentifier()
            .ok()
            .map(take)
            .unwrap_or_default();
        format!(
            "pid={pid} image={} state={state} system={system} display={name:?} ident={ident:?}",
            image_of(pid).unwrap_or_else(|| "(none)".to_string())
        )
    }
}

/// Reads and frees a string Core Audio allocated.
fn take(text: PWSTR) -> String {
    // SAFETY: `text` came from a Core Audio call that allocates with `CoTaskMemAlloc`.
    unsafe {
        let s = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(text.0 as *const _));
        s
    }
}

/// The image path of process `pid` (`None` for pid 0 or a process that does not open).
fn image_of(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    // SAFETY: the handle is closed before returning; the buffer outlives the call and `len` is its capacity.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        ok.then(|| String::from_utf16_lossy(&path[..len as usize]))
    }
}
