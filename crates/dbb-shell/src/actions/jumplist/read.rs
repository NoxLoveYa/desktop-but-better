//! Reads the tasks of the `*.customDestinations-ms` files. Each file is a container of COM-serialised shell links: the
//! 16 bytes of `CLSID_ShellLink`, then the `IPersistStream` data of that link. Only those CLSIDs are looked for (the
//! rest of the container layout is not documented); the bytes between one CLSID and the next go to
//! `IPersistStream::Load` of a new shell link object, and a link that fails to load is skipped.

use std::{
    io::Read,
    path::{Path, PathBuf},
};

use windows::{
    core::{Interface, HSTRING, PWSTR},
    Win32::{
        Storage::EnhancedStorage::{
            PKEY_AppUserModel_ID, PKEY_AppUserModel_IsDestListSeparator, PKEY_Link_Arguments,
            PKEY_Title,
        },
        System::Com::{
            CoCreateInstance, CoTaskMemFree, IPersistStream,
            StructuredStorage::{
                PropVariantToBooleanWithDefault, PropVariantToStringAlloc, PROPVARIANT,
            },
            CLSCTX_INPROC_SERVER,
        },
        UI::Shell::{
            IShellLinkW, PropertiesSystem::IPropertyStore, SHCreateMemStream, SHLoadIndirectString,
            ShellLink, SLGP_RAWPATH,
        },
    },
};

use super::Task;
use crate::actions::lnk::expand_env;

/// The most that is read of one file; a larger file is read up to here (its last link may not load and is skipped).
pub(super) const MAX_FILE_BYTES: u64 = 1 << 20;

/// The bytes of `CLSID_ShellLink` {00021401-0000-0000-C000-000000000046} as COM writes them in front of a link.
pub(super) const SHELL_LINK_CLSID: [u8; 16] = [
    0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

/// The tasks of every jump list file in `dir` (in file name order), separators left out. COM must be initialised.
pub(super) fn tasks_in(dir: &Path) -> Vec<Task> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        log::debug!("jump lists: cannot read {}", dir.display());
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("customDestinations-ms"))
        })
        .collect();
    files.sort();
    files
        .iter()
        .filter_map(|f| read_capped(f).ok())
        .flat_map(|bytes| parse_container(&bytes))
        .collect()
}

/// The first [`MAX_FILE_BYTES`] of a file.
pub(super) fn read_capped(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_FILE_BYTES)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The header size of a shell link (`HeaderSize`, 0x4C, [MS-SHLLINK]): the field in front of the link's own `LinkCLSID`.
const LINK_HEADER_SIZE: [u8; 4] = [0x4C, 0, 0, 0];

/// Where the data of each link starts and ends: after a `CLSID_ShellLink`, up to the next one (or the end). The
/// header of every link holds that same CLSID (preceded by its header size); that one is part of the link's data, not
/// the start of an entry.
pub(super) fn link_ranges(bytes: &[u8]) -> Vec<(usize, usize)> {
    let mut starts = Vec::new();
    let mut at = 0;
    while let Some(i) = bytes
        .get(at..)
        .and_then(|rest| rest.windows(16).position(|w| w == SHELL_LINK_CLSID))
    {
        let p = at + i;
        if !bytes[..p].ends_with(&LINK_HEADER_SIZE) {
            starts.push(p);
        }
        at = p + 16;
    }
    starts
        .iter()
        .enumerate()
        .map(|(n, &s)| (s + 16, starts.get(n + 1).copied().unwrap_or(bytes.len())))
        .collect()
}

/// Every task of one container; the links that do not load and the separators are left out. COM must be initialised.
pub(super) fn parse_container(bytes: &[u8]) -> Vec<Task> {
    link_ranges(bytes)
        .into_iter()
        .filter_map(|(from, to)| load_task(&bytes[from..to]))
        .collect()
}

fn units_to_string(buf: &[u16]) -> String {
    let n = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

fn non_empty(s: String) -> Option<String> {
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn property_string(
    store: &IPropertyStore,
    key: &windows::Win32::Foundation::PROPERTYKEY,
) -> Option<String> {
    // SAFETY: the value and the allocated string are released here.
    unsafe {
        let value: PROPVARIANT = store.GetValue(key).ok()?;
        let text: PWSTR = PropVariantToStringAlloc(&value).ok()?;
        let s = text.to_string().ok();
        CoTaskMemFree(Some(text.0 as *const _));
        s
    }
}

/// An indirect string (`@{...}`, `@file.dll,-id`, `ms-resource:`) is a reference, not text.
pub(super) fn is_indirect(s: &str) -> bool {
    s.starts_with('@') || s.to_ascii_lowercase().starts_with("ms-resource:")
}

/// `raw` as text: an indirect string goes through `resolve` and stays as it is when that gives nothing.
pub(super) fn resolve_title(raw: String, resolve: impl Fn(&str) -> Option<String>) -> String {
    if is_indirect(&raw) {
        if let Some(text) = resolve(&raw).and_then(non_empty) {
            return text;
        }
    }
    raw
}

pub(super) fn load_indirect(source: &str) -> Option<String> {
    let mut buf = [0u16; 512];
    // SAFETY: the source outlives the call; the buffer is writable for its length.
    unsafe { SHLoadIndirectString(&HSTRING::from(source), &mut buf, None) }.ok()?;
    Some(units_to_string(&buf))
}

/// Loads one link from its serialised data and reads the task out of it.
fn load_task(data: &[u8]) -> Option<Task> {
    // SAFETY: plain COM calls on interfaces owned here; the buffers outlive the calls that fill them.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let persist: IPersistStream = link.cast().ok()?;
        let stream = SHCreateMemStream(Some(data))?;
        persist.Load(&stream).ok()?;
        let store: IPropertyStore = link.cast().ok()?;

        let separator = store
            .GetValue(&PKEY_AppUserModel_IsDestListSeparator)
            .is_ok_and(|v| PropVariantToBooleanWithDefault(&v, false).as_bool());
        if separator {
            return None;
        }
        let mut path = [0u16; 1024];
        let mut args = [0u16; 2048];
        let mut dir = [0u16; 1024];
        let _ = link.GetPath(&mut path, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32);
        let _ = link.GetArguments(&mut args);
        let _ = link.GetWorkingDirectory(&mut dir);

        let title = property_string(&store, &PKEY_Title).unwrap_or_default();
        let aumid = property_string(&store, &PKEY_AppUserModel_ID).and_then(non_empty);
        // A packaged app's link (Arc, Dia) targets an AppsFolder item, not a file: it has no arguments in its string
        // data (they are the `System.Link.Arguments` property) and `GetPath` makes up `<some folder>\<AUMID>`.
        let args = non_empty(units_to_string(&args))
            .or_else(|| property_string(&store, &PKEY_Link_Arguments).and_then(non_empty));
        let path = non_empty(units_to_string(&path))
            .filter(|p| !is_apps_folder_path(p, aumid.as_deref()))
            .map(|p| expand_env(&p, crate::actions::process_env));
        Some(Task {
            // As stored: the indirect ones are resolved only for the tasks of the app that asks (`pick`).
            title,
            path,
            args,
            dir: non_empty(units_to_string(&dir))
                .map(|d| expand_env(&d, crate::actions::process_env)),
            aumid,
        })
    }
}

/// The path `GetPath` shows for a link to an AppsFolder item: its last component is the item's AUMID, so it names no
/// file. Such a link is started through its AUMID.
pub(super) fn is_apps_folder_path(path: &str, aumid: Option<&str>) -> bool {
    let name = path
        .trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next();
    name.zip(aumid.map(str::trim))
        .is_some_and(|(n, a)| !a.is_empty() && n.eq_ignore_ascii_case(a))
}
