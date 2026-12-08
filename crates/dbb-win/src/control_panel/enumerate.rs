//! Reading the Control Panel folder: the shell items, their names, parsing names and canonical names.

use std::collections::HashSet;

#[cfg(test)]
use windows::core::PCWSTR;
use windows::core::{w, HSTRING};
use windows::Win32::System::Com::{CoTaskMemFree, IBindCtx};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CLASSES_ROOT, RRF_RT_REG_SZ};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_ControlPanelFolder, IEnumShellItems, IShellItem, SHGetKnownFolderItem,
    KF_FLAG_DEFAULT, SIGDN, SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_NORMALDISPLAY,
};

use super::{clsid_of, CplItem};

/// Reads the list. The caller has initialised COM (a single-threaded apartment) on this thread.
pub(super) fn list() -> Result<Vec<CplItem>, String> {
    let root = open_root().map_err(|e| format!("Control Panel folder: {e}"))?;
    let mut items = read_children(&root).map_err(|e| format!("Control Panel enumeration: {e}"))?;
    if let Some(all) = all_items_child(&items) {
        // The folder gave categories: its "All Control Panel Items" child holds the items.
        items =
            read_children(&all).map_err(|e| format!("All Control Panel Items enumeration: {e}"))?;
    }
    Ok(dedupe(items.iter().filter_map(read_item).collect()))
}

/// The Control Panel folder as a shell item.
pub(super) fn open_root() -> windows::core::Result<IShellItem> {
    // SAFETY: a plain call with a constant folder id.
    unsafe { SHGetKnownFolderItem(&FOLDERID_ControlPanelFolder, KF_FLAG_DEFAULT, None) }
}

/// Every child of a folder item, in the shell's order.
pub(super) fn read_children(folder: &IShellItem) -> windows::core::Result<Vec<IShellItem>> {
    // SAFETY: `folder` is a live shell item; `BindToHandler` returns an owned enumerator.
    let en: IEnumShellItems = unsafe { folder.BindToHandler(None::<&IBindCtx>, &BHID_EnumItems)? };
    let mut out = Vec::new();
    loop {
        let mut batch: [Option<IShellItem>; 16] = Default::default();
        let mut fetched = 0u32;
        // SAFETY: `batch` and `fetched` outlive the call. `Next` returns S_FALSE (also `Ok`) on the last, short batch.
        unsafe { en.Next(&mut batch, Some(&mut fetched))? };
        if fetched == 0 {
            return Ok(out);
        }
        out.extend(batch.into_iter().take(fetched as usize).flatten());
    }
}

/// The "All Control Panel Items" child, when the items are categories: the one whose parsing name ends in `\0`.
fn all_items_child(items: &[IShellItem]) -> Option<IShellItem> {
    items
        .iter()
        .find(|item| {
            display(item, SIGDN_DESKTOPABSOLUTEPARSING).is_some_and(|id| is_all_items_id(&id))
        })
        .cloned()
}

/// Whether a parsing name is the all-items child of the category view (it ends in the segment `\0`).
pub(super) fn is_all_items_id(id: &str) -> bool {
    id.ends_with("\\0")
}

pub(super) fn read_item(item: &IShellItem) -> Option<CplItem> {
    let name = display(item, SIGDN_NORMALDISPLAY)?;
    let id = display(item, SIGDN_DESKTOPABSOLUTEPARSING)?;
    if is_placeholder_name(&name) || id.is_empty() {
        return None;
    }
    let canonical = clsid_of(&id).and_then(canonical_name);
    Some(CplItem {
        id,
        name,
        canonical,
    })
}

/// An item without a name of its own: empty, or the shell fell back to the parsing name (`::{CLSID}`), which no user
/// would type or read.
pub(super) fn is_placeholder_name(name: &str) -> bool {
    name.trim().is_empty() || name.starts_with("::")
}

/// The shell's text for an item in one form, freed through the COM allocator.
fn display(item: &IShellItem, form: SIGDN) -> Option<String> {
    // SAFETY: `GetDisplayName` returns a COM-allocated string that this function frees; `to_string` copies it first.
    unsafe {
        let p = item.GetDisplayName(form).ok()?;
        let text = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        text
    }
}

/// Drops later items with an id already seen (the first keeps its place).
pub(super) fn dedupe(items: Vec<CplItem>) -> Vec<CplItem> {
    let mut seen = HashSet::new();
    items
        .into_iter()
        .filter(|item| seen.insert(item.id.clone()))
        .collect()
}

/// The `System.ApplicationName` value of `HKCR\CLSID\{clsid}`: the item's canonical name.
fn canonical_name(clsid: &str) -> Option<String> {
    let subkey = HSTRING::from(format!("CLSID\\{clsid}"));
    let mut bytes = 0u32;
    // SAFETY: the first call only asks for the size; `bytes` outlives it.
    let size_status = unsafe {
        RegGetValueW(
            HKEY_CLASSES_ROOT,
            &subkey,
            w!("System.ApplicationName"),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut bytes),
        )
    };
    if size_status.is_err() || bytes < 2 {
        return None;
    }
    let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
    // SAFETY: `buf` holds `bytes` bytes, which is what the call may write.
    let status = unsafe {
        RegGetValueW(
            HKEY_CLASSES_ROOT,
            &subkey,
            w!("System.ApplicationName"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status.is_err() {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let name = String::from_utf16_lossy(&buf[..len]);
    (!name.trim().is_empty()).then_some(name)
}

/// Whether the shell can turn a parsing name into an item id, without opening anything (live test).
#[cfg(test)]
pub(super) fn parses(id: &str) -> bool {
    use std::ffi::c_void;
    use windows::core::HRESULT;

    // Declared here: the workspace's `windows` features do not include `Win32_UI_Shell_Common`, which gates the crate's
    // own bindings of these two (the root `Cargo.toml` is not this package's file).
    #[link(name = "shell32")]
    extern "system" {
        fn SHParseDisplayName(
            name: PCWSTR,
            bind_ctx: *mut c_void,
            pidl: *mut *mut c_void,
            attrs_in: u32,
            attrs_out: *mut u32,
        ) -> HRESULT;
        fn ILFree(pidl: *const c_void);
    }

    let name = HSTRING::from(id);
    let mut pidl: *mut c_void = std::ptr::null_mut();
    // SAFETY: `pidl` is written only on success and freed with `ILFree`; the other pointers are null as documented.
    unsafe {
        let ok = SHParseDisplayName(
            PCWSTR(name.as_ptr()),
            std::ptr::null_mut(),
            &mut pidl,
            0,
            std::ptr::null_mut(),
        )
        .is_ok();
        if ok {
            ILFree(pidl);
        }
        ok
    }
}
