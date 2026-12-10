//! Shell calls on one file of a folder stack's popover (`docs/dock-extras.md` 4.3, 4.6): "Copy" (the shell's data object on
//! the clipboard), "Open with…" (the shell's dialog) and the real shell context menu (Shift + right click).
//!
//! All of it runs on the UI thread (an OLE-initialised STA) except [`open_with`], which blocks in a dialog and belongs on
//! a worker thread with an apartment. [`context_menu`] loads the shell extensions of the file's type **into this
//! process** (decision D6: only on Shift); a faulty one can crash the UI, which the guard restarts.

use std::{cell::RefCell, os::windows::ffi::OsStrExt, path::Path};

use windows::{
    core::{Interface, PCSTR, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::{
            Com::IBindCtx,
            Ole::{OleFlushClipboard, OleSetClipboard},
        },
        UI::{
            Shell::{
                BHID_SFUIObject, IContextMenu, IContextMenu2, IShellItem,
                SHCreateItemFromParsingName, SHOpenWithDialog, CMF_EXTENDEDVERBS, CMF_NORMAL,
                CMINVOKECOMMANDINFO, OAIF_ALLOW_REGISTRATION, OAIF_EXEC, OPENASINFO,
            },
            WindowsAndMessaging::{
                CreatePopupMenu, DestroyMenu, SetForegroundWindow, TrackPopupMenuEx, SW_SHOWNORMAL,
                TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_DRAWITEM, WM_INITMENUPOPUP,
                WM_MEASUREITEM,
            },
        },
    },
};

/// The first command id the shell may use in the menu; ids from `FIRST_ID` to `LAST_ID` are the shell's.
const FIRST_ID: u32 = 1;
const LAST_ID: u32 = 0x7FFF;

thread_local! {
    /// The menu being shown, for the messages of its owner-drawn items and submenus ([`menu_message`]).
    static SHOWING: RefCell<Option<IContextMenu2>> = const { RefCell::new(None) };
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

fn item_of(path: &Path) -> Result<IShellItem, String> {
    let wide = wide(path);
    // SAFETY: `wide` is NUL-terminated and outlives the call.
    unsafe {
        SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide.as_ptr()), None::<&IBindCtx>)
    }
    .map_err(|e| format!("no shell item for the path: {e}"))
}

/// Puts the file on the clipboard as the shell does for "Copy" (a data object over its folder and item ID list). Call it on
/// the UI thread (OLE-initialised); the data object stays alive in the clipboard until it is replaced or flushed at exit.
pub fn copy_to_clipboard(path: &Path) -> Result<(), String> {
    let data = crate::ole::data_object_for(std::slice::from_ref(&path.to_path_buf()))?;
    // SAFETY: `data` is a live data object; the clipboard takes its own reference.
    unsafe { OleSetClipboard(&data) }.map_err(|e| format!("OleSetClipboard failed: {e}"))
}

/// Renders what this process put on the clipboard into it, so it stays after the process ends. Call it before
/// `OleUninitialize`; harmless when nothing of ours is there.
pub fn flush_clipboard() {
    // SAFETY: a plain call; an error (nothing to flush) is fine.
    let _ = unsafe { OleFlushClipboard() };
}

/// Windows' "Open with" dialog for `path`. Blocks until the user decides: call it on a worker thread with an apartment.
pub fn open_with(owner: Option<HWND>, path: &Path) -> Result<(), String> {
    let wide = wide(path);
    let info = OPENASINFO {
        pcszFile: PCWSTR(wide.as_ptr()),
        pcszClass: PCWSTR::null(),
        oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_EXEC,
    };
    // SAFETY: `info` and the string it points at outlive the call.
    unsafe { SHOpenWithDialog(owner, &info) }.map_err(|e| format!("SHOpenWithDialog failed: {e}"))
}

/// The shell's context menu for `path` at the screen point `at`, as a Win32 menu owned by `owner` (a window of this
/// thread; its procedure must pass [`menu_message`] the messages of the menu). Blocks in the menu's own loop until a
/// command is picked or the menu is dismissed; the picked command runs.
pub fn context_menu(owner: HWND, path: &Path, at: (i32, i32)) -> Result<(), String> {
    let item = item_of(path)?;
    // SAFETY: plain COM calls on live objects; the menu is destroyed below on every path out.
    unsafe {
        let menu: IContextMenu = item
            .BindToHandler(None::<&IBindCtx>, &BHID_SFUIObject)
            .map_err(|e| format!("no context menu for the item: {e}"))?;
        let hmenu = CreatePopupMenu().map_err(|e| format!("CreatePopupMenu failed: {e}"))?;
        let shown = menu
            .QueryContextMenu(hmenu, 0, FIRST_ID, LAST_ID, CMF_NORMAL | CMF_EXTENDEDVERBS)
            .ok()
            .map_err(|e| format!("QueryContextMenu failed: {e}"));
        let result = shown.map(|()| track(&menu, hmenu, owner, at));
        let _ = DestroyMenu(hmenu);
        result
    }
}

/// Tracks the menu and runs the command it returns.
///
/// # Safety
/// `hmenu` is a live menu the shell filled; `owner` a window of this thread.
unsafe fn track(
    menu: &IContextMenu,
    hmenu: windows::Win32::UI::WindowsAndMessaging::HMENU,
    owner: HWND,
    at: (i32, i32),
) {
    SHOWING.with(|s| *s.borrow_mut() = menu.cast::<IContextMenu2>().ok());
    // A menu of a window that is not the foreground one does not close on an outside click.
    let _ = SetForegroundWindow(owner);
    let picked = TrackPopupMenuEx(
        hmenu,
        (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY).0,
        at.0,
        at.1,
        owner,
        None,
    );
    SHOWING.with(|s| *s.borrow_mut() = None);
    if picked.0 < FIRST_ID as i32 {
        return;
    }
    let verb = (picked.0 as u32 - FIRST_ID) as usize;
    let info = CMINVOKECOMMANDINFO {
        cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
        hwnd: owner,
        // MAKEINTRESOURCE: the command's offset from the first id, in the pointer.
        lpVerb: PCSTR(verb as *const u8),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    if let Err(e) = menu.InvokeCommand(&info) {
        log::warn!("shell menu: the command failed: {e}");
    }
}

/// The messages of the shell menu's owner-drawn items and submenus ("Send to", "Open with"): the owner's procedure calls
/// this first. `None`: not such a message, or no shell menu is showing.
pub fn menu_message(msg: u32, wparam: usize, lparam: isize) -> Option<LRESULT> {
    if !matches!(msg, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM) {
        return None;
    }
    let menu = SHOWING.with(|s| s.borrow().clone())?;
    // SAFETY: a plain COM call on a live menu object with the message's own parameters.
    if let Err(e) = unsafe { menu.HandleMenuMsg(msg, WPARAM(wparam), LPARAM(lparam)) } {
        log::debug!("shell menu: message {msg:#x}: {e}");
    }
    // `WM_DRAWITEM` and `WM_MEASUREITEM` answer TRUE when handled; `WM_INITMENUPOPUP` 0.
    Some(LRESULT(isize::from(msg != WM_INITMENUPOPUP)))
}

#[cfg(test)]
mod tests;
