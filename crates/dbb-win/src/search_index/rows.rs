//! Reading a rowset of the five columns `SELECT TOP n System.ItemPathDisplay, System.ItemNameDisplay,
//! System.ItemTypeText, System.DateModified, System.Kind` through one `IAccessor` binding.

use std::ffi::c_void;
use std::mem::{offset_of, size_of};

use windows::core::{Interface, BSTR, PCWSTR};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound};
use windows::Win32::System::Search::{
    IAccessor, IRowset, DBACCESSOR_ROWDATA, DBBINDING, DBMEMOWNER_CLIENTOWNED,
    DBMEMOWNER_PROVIDEROWNED, DBPARAMIO_NOTPARAM, DBPART_STATUS, DBPART_VALUE, DBSTATUS_S_OK,
    DBTYPE_BYREF, DBTYPE_FILETIME, DBTYPE_VARIANT, DBTYPE_WSTR, HACCESSOR,
};
use windows::Win32::System::Variant::{
    VARIANT, VT_ARRAY, VT_BSTR, VT_BYREF, VT_TYPEMASK, VT_VARIANT,
};

use super::FileHit;

#[cfg(test)]
mod tests;

/// Rows fetched per `GetNextRows` call.
const BATCH: usize = 8;
const COLUMNS: usize = 5;

/// One row as the provider writes it: a status word per column, then the values. Text is a pointer into provider
/// memory, valid until the row is released; the VARIANT is ours to clear.
#[repr(C)]
struct RowBuf {
    status: [u32; COLUMNS],
    path: *const u16,
    name: *const u16,
    type_text: *const u16,
    modified: u64,
    kind: VARIANT,
}

fn binding(
    ordinal: usize,
    value: usize,
    status: usize,
    wtype: i32,
    owner: i32,
    size: usize,
) -> DBBINDING {
    DBBINDING {
        iOrdinal: ordinal,
        obValue: value,
        obStatus: status,
        dwPart: (DBPART_VALUE.0 | DBPART_STATUS.0) as u32,
        dwMemOwner: owner as u32,
        eParamIO: DBPARAMIO_NOTPARAM.0 as u32,
        cbMaxLen: size,
        wType: wtype as u16,
        ..Default::default()
    }
}

fn bindings() -> [DBBINDING; COLUMNS] {
    let text = DBTYPE_WSTR.0 | DBTYPE_BYREF.0;
    let provider = DBMEMOWNER_PROVIDEROWNED.0;
    let ptr = size_of::<*const u16>();
    let st = |i: usize| offset_of!(RowBuf, status) + i * size_of::<u32>();
    [
        binding(1, offset_of!(RowBuf, path), st(0), text, provider, ptr),
        binding(2, offset_of!(RowBuf, name), st(1), text, provider, ptr),
        binding(3, offset_of!(RowBuf, type_text), st(2), text, provider, ptr),
        binding(
            4,
            offset_of!(RowBuf, modified),
            st(3),
            DBTYPE_FILETIME.0,
            DBMEMOWNER_CLIENTOWNED.0,
            size_of::<u64>(),
        ),
        binding(
            5,
            offset_of!(RowBuf, kind),
            st(4),
            DBTYPE_VARIANT.0,
            DBMEMOWNER_CLIENTOWNED.0,
            size_of::<VARIANT>(),
        ),
    ]
}

/// Releases the accessor handle on every exit.
struct AccessorGuard<'a> {
    accessor: &'a IAccessor,
    handle: HACCESSOR,
}

impl Drop for AccessorGuard<'_> {
    fn drop(&mut self) {
        // SAFETY: the handle came from `CreateAccessor` on this accessor and is released once.
        unsafe { _ = self.accessor.ReleaseAccessor(self.handle, None) };
    }
}

/// Reads at most `limit` rows.
///
/// # Safety
/// Must run in the COM apartment that made `rowset`.
pub(super) unsafe fn read(rowset: &IRowset, limit: usize) -> windows::core::Result<Vec<FileHit>> {
    let accessor: IAccessor = rowset.cast()?;
    let defs = bindings();
    let mut handle = HACCESSOR::default();
    accessor.CreateAccessor(
        DBACCESSOR_ROWDATA.0 as u32,
        defs.len(),
        defs.as_ptr(),
        size_of::<RowBuf>(),
        &mut handle,
        None,
    )?;
    let guard = AccessorGuard {
        accessor: &accessor,
        handle,
    };
    let mut hits = Vec::new();
    while hits.len() < limit {
        let mut hrows = [0usize; BATCH];
        // The wrapper passes `HROW**` as the address of the slice's first element: that element points at our buffer.
        let mut out = [std::ptr::null_mut::<usize>(); BATCH];
        out[0] = hrows.as_mut_ptr();
        let mut got = 0usize;
        rowset.GetNextRows(0, 0, &mut got, &mut out)?;
        if got == 0 {
            break;
        }
        let rows = &hrows[..got.min(BATCH)];
        // Released on every exit of this pass, including a failed `fetch`.
        let _release = RowsGuard { rowset, rows };
        for &hrow in rows {
            if hits.len() < limit {
                hits.push(fetch(rowset, hrow, guard.handle)?);
            }
        }
    }
    Ok(hits)
}

/// Releases a batch of row handles on every exit.
struct RowsGuard<'a> {
    rowset: &'a IRowset,
    rows: &'a [usize],
}

impl Drop for RowsGuard<'_> {
    fn drop(&mut self) {
        // SAFETY: the handles came from `GetNextRows` on this rowset and are released once.
        unsafe {
            _ = self.rowset.ReleaseRows(
                self.rows.len(),
                self.rows.as_ptr(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
        }
    }
}

/// Reads one row into a [`FileHit`].
///
/// # Safety
/// Must run in the COM apartment that made `rowset`; `hrow` is a live row handle of `rowset` (not yet released) and
/// `handle` an accessor of `rowset` made from [`bindings`].
unsafe fn fetch(
    rowset: &IRowset,
    hrow: usize,
    handle: HACCESSOR,
) -> windows::core::Result<FileHit> {
    // SAFETY (zeroed): plain pointers and integers, and the VARIANT's all-zero state is VT_EMPTY.
    let mut row: RowBuf = std::mem::zeroed();
    rowset.GetData(hrow, handle, &mut row as *mut RowBuf as *mut c_void)?;
    let ok = |i: usize| row.status[i] == DBSTATUS_S_OK.0 as u32;
    Ok(FileHit {
        path: text(row.path, ok(0)),
        name: text(row.name, ok(1)),
        type_text: text(row.type_text, ok(2)),
        modified: if ok(3) { row.modified as i64 } else { 0 },
        folder: ok(4) && kind_is_folder(&row.kind),
    })
}

/// A provider-owned NUL-terminated string (empty when null).
///
/// # Safety
/// `p` is null, or points at a NUL-terminated UTF-16 string that stays valid for the call (the row is not released).
unsafe fn text(p: *const u16, ok: bool) -> String {
    if !ok || p.is_null() {
        return String::new();
    }
    String::from_utf16_lossy(PCWSTR(p).as_wide())
}

/// `System.Kind` is a list of words; one of them is "folder" for a folder.
fn is_folder_word(word: &str) -> bool {
    word.eq_ignore_ascii_case("folder")
}

/// `System.Kind` as the provider hands it: a string, or an array of strings or of variants. A by-reference array
/// (`VT_ARRAY | VT_BYREF`) keeps a pointer to the array pointer, not the array pointer, so it counts as no folder.
///
/// # Safety
/// `v` is an initialised VARIANT; when it holds an array, `parray` is null or a live SAFEARRAY of `v`'s element type.
unsafe fn kind_is_folder(v: &VARIANT) -> bool {
    let vt = v.vt().0;
    if vt == VT_BSTR.0 {
        return BSTR::try_from(v).is_ok_and(|b| is_folder_word(&b.to_string()));
    }
    if vt & VT_ARRAY.0 == 0 || vt & VT_BYREF.0 != 0 {
        return false;
    }
    let psa = v.Anonymous.Anonymous.Anonymous.parray;
    if psa.is_null() {
        return false;
    }
    let element = vt & VT_TYPEMASK.0;
    let (Ok(lo), Ok(hi)) = (SafeArrayGetLBound(psa, 1), SafeArrayGetUBound(psa, 1)) else {
        return false;
    };
    (lo..=hi).any(|i| array_item_is_folder(psa, i, element))
}

/// Whether element `index` of a one-dimensional array of `element`-typed items is the word "folder".
///
/// # Safety
/// `psa` is a live SAFEARRAY whose elements are of the type `element` (`VT_BSTR` or `VT_VARIANT` are read; others
/// count as no folder), and `index` lies inside its bounds.
unsafe fn array_item_is_folder(psa: *const SAFEARRAY, index: i32, element: u16) -> bool {
    if element == VT_BSTR.0 {
        let mut raw: *const u16 = std::ptr::null();
        if SafeArrayGetElement(psa, &index, &mut raw as *mut *const u16 as *mut c_void).is_err() {
            return false;
        }
        // SafeArrayGetElement made us a copy of the BSTR; `BSTR` frees it.
        let owned = BSTR::from_raw(raw);
        return is_folder_word(&owned.to_string());
    }
    if element == VT_VARIANT.0 {
        let mut item = VARIANT::default();
        if SafeArrayGetElement(psa, &index, &mut item as *mut VARIANT as *mut c_void).is_err() {
            return false;
        }
        return item.vt() == VT_BSTR
            && BSTR::try_from(&item).is_ok_and(|b| is_folder_word(&b.to_string()));
    }
    false
}
