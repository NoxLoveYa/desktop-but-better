//! Spotting vendor code: reading the folder may load modules from outside `%WINDIR%` into this process (start-launcher.md
//! §12). Each read is bracketed by two `EnumProcessModules` snapshots; every new module outside Windows is logged.

use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::ProcessStatus::EnumProcessModules;
use windows::Win32::System::SystemInformation::GetWindowsDirectoryW;
use windows::Win32::System::Threading::GetCurrentProcess;

/// The modules loaded in the process at one moment (`None` when they could not be listed).
pub(super) struct Snapshot(Option<Vec<HMODULE>>);

impl Snapshot {
    pub(super) fn take() -> Snapshot {
        Snapshot(loaded())
    }

    /// Logs a warning for each module loaded since `self` that does not live under `%WINDIR%`.
    pub(super) fn warn_new_outside_windows(&self) {
        let (Some(before), Some(after)) = (&self.0, loaded()) else {
            return;
        };
        let Some(windir) = windows_dir() else {
            return;
        };
        for module in after.iter().filter(|m| !before.contains(m)) {
            let path = module_path(*module);
            if is_outside(&path, &windir) {
                log::warn!("control panel: a module outside Windows was loaded: {path}");
            }
        }
    }
}

fn loaded() -> Option<Vec<HMODULE>> {
    let mut handles = vec![HMODULE::default(); 512];
    loop {
        let mut needed = 0u32;
        let bytes = u32::try_from(handles.len() * size_of::<HMODULE>()).ok()?;
        // SAFETY: the buffer's size in bytes is passed; `handles` and `needed` outlive the call.
        unsafe {
            EnumProcessModules(
                GetCurrentProcess(),
                handles.as_mut_ptr(),
                bytes,
                &mut needed,
            )
        }
        .ok()?;
        let count = needed as usize / size_of::<HMODULE>();
        if count <= handles.len() {
            handles.truncate(count);
            return Some(handles);
        }
        // Modules were loaded between the size and the call: ask again with room to spare.
        handles.resize(count + 64, HMODULE::default());
    }
}

fn module_path(module: HMODULE) -> String {
    let mut buf = [0u16; 1024];
    // SAFETY: `buf` is a valid slice for the call.
    let n = unsafe { GetModuleFileNameW(Some(module), &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn windows_dir() -> Option<String> {
    let mut buf = [0u16; 260];
    // SAFETY: `buf` is a valid slice for the call.
    let n = unsafe { GetWindowsDirectoryW(Some(&mut buf)) } as usize;
    (n > 0 && n <= buf.len()).then(|| String::from_utf16_lossy(&buf[..n]))
}

/// Whether `path` is outside the directory `windir` (compared without case; `\\?\` prefixes ignored).
pub(super) fn is_outside(path: &str, windir: &str) -> bool {
    let path = path.trim_start_matches(r"\\?\").to_lowercase();
    let dir = windir.trim_end_matches('\\').to_lowercase();
    !path
        .strip_prefix(&dir)
        .is_some_and(|rest| rest.starts_with('\\'))
}
