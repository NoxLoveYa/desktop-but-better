//! The `FileDescription` of an executable ("Discord", "Google Chrome"), read once per path for the life of the process.

use std::{collections::HashMap, sync::Mutex};

use windows::{
    core::PCWSTR,
    Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
};

/// Answers per lower-cased path; `None` is a file with no description (also kept, so it is read once).
static CACHE: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);

/// The file's `FileDescription` string resource, `None` when it has none or the file cannot be read.
pub(super) fn description(path: &str) -> Option<String> {
    let key = path.to_lowercase();
    if let Some(hit) = CACHE
        .lock()
        .ok()
        .and_then(|c| c.as_ref().and_then(|m| m.get(&key).cloned()))
    {
        return hit;
    }
    let read = read(path);
    if let Ok(mut c) = CACHE.lock() {
        c.get_or_insert_with(HashMap::new).insert(key, read.clone());
    }
    read
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn read(path: &str) -> Option<String> {
    let file = wide(path);
    // SAFETY: `file` is a NUL-terminated wide string that outlives the call.
    let size = unsafe { GetFileVersionInfoSizeW(PCWSTR(file.as_ptr()), None) };
    if size == 0 {
        return None;
    }
    // u64 elements: the version block is read through pointers into it.
    let mut block = vec![0u64; (size as usize).div_ceil(8)];
    // SAFETY: `block` holds at least `size` bytes, as the size query said.
    unsafe {
        GetFileVersionInfoW(PCWSTR(file.as_ptr()), None, size, block.as_mut_ptr().cast()).ok()?;
    }
    let lang = query(&block, "\\VarFileInfo\\Translation")
        .filter(|v| v.len() >= 4)
        .map(|v| (v[0], v[1]));
    // The file's own language first, then US English with Unicode, then US English with Windows Latin.
    let mut tries = Vec::new();
    if let Some((lang, page)) = lang {
        tries.push(format!("{lang:04x}{page:04x}"));
    }
    tries.push("040904b0".to_owned());
    tries.push("040904e4".to_owned());
    tries.into_iter().find_map(|t| {
        let v = query(&block, &format!("\\StringFileInfo\\{t}\\FileDescription"))?;
        let text = String::from_utf16_lossy(&v);
        let text = text.trim_end_matches('\0').trim();
        (!text.is_empty()).then(|| text.to_owned())
    })
}

/// The UTF-16 units `VerQueryValueW` finds under `sub_block` (the translation table is read as `u16` pairs too).
fn query(block: &[u64], sub_block: &str) -> Option<Vec<u16>> {
    let sub = wide(sub_block);
    let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut len = 0u32;
    // SAFETY: `block` is a version block read by `GetFileVersionInfoW`; `ptr` and `len` are live out slots.
    let ok = unsafe {
        VerQueryValueW(
            block.as_ptr().cast(),
            PCWSTR(sub.as_ptr()),
            &mut ptr,
            &mut len,
        )
    };
    if !ok.as_bool() || ptr.is_null() || len == 0 {
        return None;
    }
    // A pointer below the block is none of ours: no slice (the subtraction must not wrap).
    let start = (ptr as usize).checked_sub(block.as_ptr() as usize)?;
    let room = (block.len() * 8).saturating_sub(start) / 2;
    // SAFETY: on success `ptr` points into `block` at `len` UTF-16 units (a string) or `len` bytes (the translation
    // table, 2 units per entry): reading `len` units is bounded by the larger of the two readings, so the length is
    // clamped to what remains of the block.
    let units = unsafe { std::slice::from_raw_parts(ptr.cast::<u16>(), (len as usize).min(room)) };
    Some(units.to_vec())
}
