//! From the objects of a jump list to [`Destination`]s: shell items (what `IApplicationDocumentLists` gives for a
//! document) and shell links (what the compound file, the custom file and the same API give for a link). COM must be
//! initialised on the calling thread. Nothing here opens a document; a link's target is never touched.

use windows::{
    core::{Interface, HSTRING, PWSTR},
    Win32::{
        Foundation::PROPERTYKEY,
        Storage::EnhancedStorage::{
            PKEY_AppUserModel_ID, PKEY_AppUserModel_IsDestListSeparator, PKEY_Link_Arguments,
            PKEY_Title,
        },
        System::{
            Com::{
                CoCreateInstance, CoTaskMemFree, IPersistStream,
                StructuredStorage::{
                    PropVariantToBooleanWithDefault, PropVariantToStringAlloc, PROPVARIANT,
                },
                CLSCTX_INPROC_SERVER,
            },
            SystemServices::SFGAO_FOLDER,
        },
        UI::Shell::{
            Common::ITEMIDLIST, IShellItem, IShellLinkW, PropertiesSystem::IPropertyStore,
            SHCreateItemFromIDList, SHCreateMemStream, SHLoadIndirectString, ShellLink, SIGDN,
            SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_NORMALDISPLAY, SLGP_RAWPATH,
        },
    },
};

use crate::jumplist::{ext_of, Destination};

fn units_to_string(buf: &[u16]) -> String {
    let n = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

fn non_empty(s: String) -> Option<String> {
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// An indirect string (`@{...}`, `@file.dll,-id`, `ms-resource:`) is a reference, not text.
pub fn is_indirect(s: &str) -> bool {
    s.starts_with('@') || s.to_ascii_lowercase().starts_with("ms-resource:")
}

/// `raw` as text: an indirect string goes through `resolve` and stays as it is when that gives nothing.
pub fn resolve_with(raw: String, resolve: impl Fn(&str) -> Option<String>) -> String {
    if is_indirect(&raw) {
        if let Some(text) = resolve(&raw).and_then(non_empty) {
            return text;
        }
    }
    raw
}

fn load_indirect(source: &str) -> Option<String> {
    let mut buf = [0u16; 512];
    // SAFETY: the source outlives the call; the buffer is writable for its length.
    unsafe { SHLoadIndirectString(&HSTRING::from(source), &mut buf, None) }.ok()?;
    Some(units_to_string(&buf))
}

/// `raw` with an indirect string resolved by the shell.
pub fn resolve_indirect(raw: String) -> String {
    resolve_with(raw, load_indirect)
}

fn display_name(item: &IShellItem, form: SIGDN) -> Option<String> {
    // SAFETY: the returned string is copied and freed at once.
    unsafe {
        let p: PWSTR = item.GetDisplayName(form).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// A shell item (a document of the Recent or Frequent list): its display name, parsing name and whether it is a folder.
pub fn item_destination(item: &IShellItem) -> Option<Destination> {
    let parsing_name = display_name(item, SIGDN_DESKTOPABSOLUTEPARSING)?;
    let label = display_name(item, SIGDN_NORMALDISPLAY).unwrap_or_else(|| parsing_name.clone());
    // SAFETY: a plain call on an interface owned here.
    let folder = unsafe { item.GetAttributes(SFGAO_FOLDER) }
        .is_ok_and(|attrs| attrs.0 & SFGAO_FOLDER.0 != 0);
    Some(Destination {
        ext: if folder { None } else { ext_of(&parsing_name) },
        label,
        parsing_name,
        folder,
        ..Destination::default()
    })
}

fn property_string(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    // SAFETY: the value and the allocated string are released here.
    unsafe {
        let value: PROPVARIANT = store.GetValue(key).ok()?;
        let text: PWSTR = PropVariantToStringAlloc(&value).ok()?;
        let s = text.to_string().ok();
        CoTaskMemFree(Some(text.0 as *const _));
        s
    }
}

/// The item a link's ID list names; `None` for a link with only a path.
fn link_item(link: &IShellLinkW) -> Option<Destination> {
    // SAFETY: the ID list belongs to the caller and is freed here.
    unsafe {
        let pidl: *mut ITEMIDLIST = link.GetIDList().ok()?;
        if pidl.is_null() {
            return None;
        }
        let item = SHCreateItemFromIDList::<IShellItem>(pidl).ok();
        CoTaskMemFree(Some(pidl as *const _));
        item_destination(&item?)
    }
}

/// The last component of a path, for a link that has no title and no ID list.
fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_string()
}

/// A shell link: `None` for a separator and for a link with no title, no target and no ID list.
pub fn link_destination(link: &IShellLinkW) -> Option<Destination> {
    let store: IPropertyStore = link.cast().ok()?;
    // SAFETY: plain COM calls on interfaces owned here; the buffers outlive the calls that fill them.
    unsafe {
        let separator = store
            .GetValue(&PKEY_AppUserModel_IsDestListSeparator)
            .is_ok_and(|v| PropVariantToBooleanWithDefault(&v, false).as_bool());
        if separator {
            return None;
        }
    }
    let title = property_string(&store, &PKEY_Title)
        .and_then(non_empty)
        .map(resolve_indirect);
    let aumid = property_string(&store, &PKEY_AppUserModel_ID).and_then(non_empty);
    let mut args = [0u16; 2048];
    let mut dir = [0u16; 1024];
    let mut path = [0u16; 1024];
    // SAFETY: the buffers are writable for their length; a failed call leaves them empty.
    unsafe {
        let _ = link.GetArguments(&mut args);
        let _ = link.GetWorkingDirectory(&mut dir);
        let _ = link.GetPath(&mut path, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32);
    }
    // A packaged app's link has its arguments in the property, not in the string data.
    let args = non_empty(units_to_string(&args))
        .or_else(|| property_string(&store, &PKEY_Link_Arguments).and_then(non_empty));
    let from_ids = link_item(link);
    let path = non_empty(units_to_string(&path));
    let base = from_ids.or_else(|| {
        path.as_ref().map(|p| Destination {
            label: file_name(p),
            parsing_name: p.clone(),
            ext: ext_of(p),
            ..Destination::default()
        })
    });
    if base.is_none() && title.is_none() {
        return None;
    }
    let mut out = base.unwrap_or_default();
    if let Some(title) = title {
        out.label = title;
    }
    out.args = args;
    out.dir = non_empty(units_to_string(&dir));
    out.aumid = aumid;
    Some(out)
}

/// Loads one link from its serialised data (a whole `.lnk` stream, or what follows a class id in a custom file) and reads
/// it as a [`Destination`].
pub fn load_link(data: &[u8]) -> Option<Destination> {
    // SAFETY: plain COM calls on interfaces owned here; the stream is a copy of `data`.
    let link = unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let persist: IPersistStream = link.cast().ok()?;
        let stream = SHCreateMemStream(Some(data))?;
        persist.Load(&stream).ok()?;
        link
    };
    link_destination(&link)
}

/// A list object (what `GetList` returns) as a [`Destination`]: a shell item or a shell link.
pub fn object_destination(object: &windows::core::IUnknown) -> Option<Destination> {
    if let Ok(item) = object.cast::<IShellItem>() {
        return item_destination(&item);
    }
    object
        .cast::<IShellLinkW>()
        .ok()
        .and_then(|link| link_destination(&link))
}
