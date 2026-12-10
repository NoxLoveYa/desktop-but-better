//! Delete to the bin and empty the bin (`docs/dock-extras.md` 5.4). Windows shows its own confirmation, progress, nuke
//! warning and elevation dialogs, owned by the window the caller names.
//!
//! **Safety rule: a drop on the bin never deletes for good without a Windows prompt.** [`op_flags`] always carries
//! `FOFX_RECYCLEONDELETE`, and `FOF_NOCONFIRMATION` only together with `FOF_WANTNUKEWARNING`.

use std::{
    os::windows::ffi::OsStrExt,
    path::{Component, Path, PathBuf},
};

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::HWND,
        System::Com::{CoCreateInstance, IBindCtx, CLSCTX_ALL},
        UI::Shell::{
            FileOperation, IFileOperation, IFileOperationProgressSink, IShellItem,
            SHCreateItemFromParsingName, SHEmptyRecycleBinW, SHGetSetSettings, FILEOPERATION_FLAGS,
            FOFX_ADDUNDORECORD, FOFX_RECYCLEONDELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION,
            FOF_WANTNUKEWARNING, SHELLSTATEA, SSF_NOCONFIRMRECYCLE,
        },
    },
};

/// How a [`recycle`] call ended when it did not fail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecycleOutcome {
    /// Every queued item went through.
    Done,
    /// The user cancelled, or Windows skipped an item.
    Aborted,
}

/// The `IFileOperation` flags of a delete to the bin. Always recycle, with undo; always ask before anything would be
/// deleted for good. `no_confirm` (the user turned off the recycle confirmation) only drops the "Are you sure?" prompt.
pub fn op_flags(no_confirm: bool) -> FILEOPERATION_FLAGS {
    let flags = FOFX_RECYCLEONDELETE | FOF_ALLOWUNDO | FOFX_ADDUNDORECORD | FOF_WANTNUKEWARNING;
    if no_confirm {
        flags | FOF_NOCONFIRMATION
    } else {
        flags
    }
}

/// True when `SHELLSTATE`'s first bit field has `fNoConfirmRecycle` (bit 2) set.
pub(super) fn no_confirm_recycle(bitfield: i32) -> bool {
    bitfield & 0b100 != 0
}

/// Whether the user turned off the "Display delete confirmation dialog" setting
/// (`SHGetSetSettings(SSF_NOCONFIRMRECYCLE)`).
pub fn recycle_confirmation_off() -> bool {
    let mut state = SHELLSTATEA::default();
    // SAFETY: `state` is a `SHELLSTATEA`; the call fills the fields the mask names.
    unsafe { SHGetSetSettings(Some(&mut state), SSF_NOCONFIRMRECYCLE, false) };
    let bits = state._bitfield1;
    no_confirm_recycle(bits)
}

/// True when `path` lies inside a bin folder (`C:\$Recycle.Bin\...`): such an item is already in the bin, and deleting it
/// again would delete it for good.
pub fn is_in_bin(path: &Path) -> bool {
    path.components().any(|c| {
        matches!(c, Component::Normal(name) if name.to_string_lossy().eq_ignore_ascii_case("$Recycle.Bin"))
    })
}

/// Moves `paths` to the bin with one `IFileOperation` (the user's recycle-confirmation setting decides the prompt). A
/// path that is already in a bin ([`is_in_bin`]) or does not resolve is skipped (logged without its path); `Err` when
/// nothing could be queued or the operation fails. `owner` owns Windows' dialogs. Needs an initialised apartment on the
/// calling thread.
pub fn recycle(owner: Option<HWND>, paths: &[PathBuf]) -> Result<RecycleOutcome, String> {
    if paths.is_empty() {
        return Ok(RecycleOutcome::Done);
    }
    // An item already in a bin is dropped before anything is created: nothing is queued for it.
    let todo: Vec<&PathBuf> = paths.iter().filter(|p| !is_in_bin(p)).collect();
    for _ in 0..paths.len() - todo.len() {
        log::info!("recycle bin: an item already in the bin is skipped");
    }
    if todo.is_empty() {
        return Err(format!("none of {} item(s) could be queued", paths.len()));
    }
    // SAFETY: plain COM activation of the shell's file operation object.
    let op: IFileOperation = unsafe { CoCreateInstance(&FileOperation, None, CLSCTX_ALL) }
        .map_err(|e| format!("CoCreateInstance(FileOperation): {e}"))?;
    // SAFETY: `op` is a live interface; the flags are plain data.
    unsafe { op.SetOperationFlags(op_flags(recycle_confirmation_off())) }
        .map_err(|e| format!("SetOperationFlags: {e}"))?;
    if let Some(owner) = owner {
        // SAFETY: `owner` is a window handle; the shell only uses it as the dialogs' owner.
        unsafe { op.SetOwnerWindow(owner) }.map_err(|e| format!("SetOwnerWindow: {e}"))?;
    }
    let mut queued = 0usize;
    for path in todo {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: `wide` is NUL-terminated and outlives the call.
        let item: windows::core::Result<IShellItem> =
            unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None::<&IBindCtx>) };
        match item {
            // SAFETY: `op` and `item` are live interfaces.
            Ok(item) => {
                match unsafe { op.DeleteItem(&item, None::<&IFileOperationProgressSink>) } {
                    Ok(()) => queued += 1,
                    Err(e) => log::warn!("recycle bin: DeleteItem: {e}"),
                }
            }
            Err(e) => log::warn!("recycle bin: item does not resolve: {e}"),
        }
    }
    if queued == 0 {
        return Err(format!("none of {} item(s) could be queued", paths.len()));
    }
    // SAFETY: `op` is a live interface with `queued` deletes.
    unsafe { op.PerformOperations() }
        .map_err(|e| format!("PerformOperations ({queued} item(s)): {e}"))?;
    // SAFETY: `op` is a live interface.
    let aborted = unsafe { op.GetAnyOperationsAborted() }.is_ok_and(|b| b.as_bool());
    Ok(if aborted {
        RecycleOutcome::Aborted
    } else {
        RecycleOutcome::Done
    })
}

/// Empties the bins of all drives with Windows' own confirmation, progress and sound (flags 0), owned by `owner`.
pub fn empty(owner: HWND) -> Result<(), String> {
    // SAFETY: `owner` is a window handle; a null root path means all drives.
    unsafe { SHEmptyRecycleBinW(Some(owner), PCWSTR::null(), 0) }
        .map_err(|e| format!("SHEmptyRecycleBinW: {e}"))
}
