//! One read of the apps folder: `SHGetKnownFolderItem(FOLDERID_AppsFolder)`, `BindToHandler(BHID_EnumItems)`, one
//! `AppEntry` per item. Needs a COM apartment on the calling thread ([`Sta`]).

use windows::{
    core::{Interface, PWSTR},
    Win32::{
        Storage::EnhancedStorage::PKEY_Link_TargetParsingPath,
        System::{
            Com::{
                CoInitializeEx, CoTaskMemFree, CoUninitialize, IBindCtx, COINIT_APARTMENTTHREADED,
            },
            Threading::{
                GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
                THREAD_MODE_BACKGROUND_END,
            },
        },
        UI::Shell::{
            BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, IShellItem2,
            SHGetKnownFolderItem, KF_FLAG_DEFAULT, SIGDN_NORMALDISPLAY,
            SIGDN_PARENTRELATIVEPARSING,
        },
    },
};

use super::{plan, AppEntry};

/// Items asked for per `Next` call.
const BATCH: usize = 32;

/// A single-threaded apartment for this thread, left again on drop. When the thread already has another kind of
/// apartment the guard does nothing (COM works in either).
pub(super) struct Sta(bool);

impl Sta {
    pub(super) fn enter() -> Self {
        // SAFETY: a plain call; balanced by `CoUninitialize` in `drop` when it succeeded.
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for Sta {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful `CoInitializeEx` of `enter`, on the same thread.
            unsafe { CoUninitialize() };
        }
    }
}

/// Background mode (low CPU, I/O and memory priority) for this thread until dropped.
pub(super) struct Background(bool);

impl Background {
    pub(super) fn enter() -> Self {
        // SAFETY: acts on the calling thread only; `THREAD_MODE_BACKGROUND_END` in `drop` undoes it.
        Self(unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) }.is_ok())
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: as in `enter`, on the same thread.
            let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END) };
        }
    }
}

/// Text from a `CoTaskMem` wide string the callee allocated; the string is freed.
pub(super) fn take_string(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: `p` is a NUL-terminated string allocated by COM; it is read once and freed once.
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// Reads the whole folder, deduplicated (§3). The error is the failing call and its message.
pub(super) fn enumerate() -> Result<Vec<AppEntry>, String> {
    // SAFETY: COM calls on this thread's apartment; every interface is released when it goes out of scope.
    let items: IEnumShellItems = unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)
            .map_err(|e| format!("SHGetKnownFolderItem(AppsFolder): {e}"))?;
        folder
            .BindToHandler(None::<&IBindCtx>, &BHID_EnumItems)
            .map_err(|e| format!("BindToHandler(EnumItems): {e}"))?
    };
    let mut list = Vec::new();
    loop {
        let mut batch: [Option<IShellItem>; BATCH] = std::array::from_fn(|_| None);
        let mut got = 0u32;
        // SAFETY: `batch` and `got` outlive the call; `got` items of `batch` are filled.
        unsafe { items.Next(&mut batch, Some(&mut got)) }
            .map_err(|e| format!("IEnumShellItems::Next: {e}"))?;
        if got == 0 {
            break;
        }
        list.extend(batch.iter().take(got as usize).flatten().filter_map(entry));
    }
    Ok(plan::dedupe(list))
}

/// One item as an entry; an item with no readable name or id is skipped.
fn entry(item: &IShellItem) -> Option<AppEntry> {
    // SAFETY: `GetDisplayName` returns a COM-allocated string (`take_string` frees it).
    let name = take_string(unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY) }.ok()?);
    // SAFETY: as above.
    let id = take_string(unsafe { item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING) }.ok()?);
    Some(AppEntry {
        id,
        name,
        target: target(item),
    })
}

/// The file the item points at (`System.Link.TargetParsingPath`), when it has one and it is a local or UNC file path
/// (an internet shortcut's URL is no target).
fn target(item: &IShellItem) -> Option<String> {
    let item2: IShellItem2 = item.cast().ok()?;
    // SAFETY: the key is a constant; the string is COM-allocated and freed by `take_string`.
    let path = take_string(unsafe { item2.GetString(&PKEY_Link_TargetParsingPath) }.ok()?);
    plan::is_file_path(&path).then_some(path)
}
