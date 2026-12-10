//! Reading jump lists (`docs/dock-extras.md` 3.3 to 3.5, 3.9). COM must be initialised on the calling thread (the worker
//! is an STA); none of these calls is safe to make on the UI thread (a network document can stall one).
//!
//! - [`documents`]: Recent or Frequent through the documented `IApplicationDocumentLists`.
//! - [`remove`]: `IApplicationDestinations::RemoveDestination` of one recent or frequent item. The one write.
//! - [`pinned`]: the pinned items of an `automaticDestinations-ms` file, parsed read-only behind the `DestList` checks.
//! - [`custom`]: the categories of a `customDestinations-ms` file, with the old class id scan as the fallback.
//!
//! The two files are read as bytes first (`std::fs` shares reads, writes and deletes, so explorer is never blocked by a
//! handle of ours) and the compound file is opened in memory.

mod link;

use std::{io::Read, path::Path};

use windows::{
    core::{IUnknown, HSTRING},
    Win32::{
        Foundation::{GlobalFree, HGLOBAL},
        System::{
            Com::{
                CoCreateInstance,
                StructuredStorage::{
                    CreateILockBytesOnHGlobal, IStorage, StgOpenStorageOnILockBytes,
                },
                CLSCTX_INPROC_SERVER, STGM, STGM_READ, STGM_SHARE_EXCLUSIVE,
            },
            Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
        },
        UI::Shell::{
            ApplicationDestinations, ApplicationDocumentLists, Common::IObjectArray,
            IApplicationDestinations, IApplicationDocumentLists, ADLT_FREQUENT, ADLT_RECENT,
            APPDOCLISTTYPE,
        },
    },
};

use super::{custom as custom_file, destlist, Destination, Error, Known};

/// The most that is read of one file: the spec's compound file (a few hundred KB) and custom file (1 MiB) with room.
pub const MAX_FILE_BYTES: u64 = 4 << 20;

/// The most pinned items read from one compound file.
const MAX_PINNED: usize = 256;

/// How many documents [`remove`] looks through for the one to remove.
const REMOVE_SCAN: u32 = 100;

fn list_type(kind: Known) -> APPDOCLISTTYPE {
    match kind {
        Known::Recent => ADLT_RECENT,
        Known::Frequent => ADLT_FREQUENT,
    }
}

/// The objects of one documented list, in the order the shell gives them.
fn list_objects(app_id: &str, kind: Known, n: u32) -> Result<Vec<IUnknown>, Error> {
    // SAFETY: plain COM calls on interfaces owned here.
    unsafe {
        let lists: IApplicationDocumentLists =
            CoCreateInstance(&ApplicationDocumentLists, None, CLSCTX_INPROC_SERVER)?;
        lists.SetAppID(&HSTRING::from(app_id))?;
        let array: IObjectArray = lists.GetList(list_type(kind), n)?;
        let count = array.GetCount()?;
        Ok((0..count)
            .filter_map(|i| array.GetAt::<IUnknown>(i).ok())
            .collect())
    }
}

/// The Recent or Frequent items of `app_id`, at most `n`, as the taskbar lists them (pinned items among them are
/// returned too; the model drops them). An object that is neither a shell item nor a shell link is left out. Fails
/// when the service or the list is not there (the caller then shows no such section).
pub fn documents(app_id: &str, kind: Known, n: u32) -> Result<Vec<Destination>, Error> {
    Ok(list_objects(app_id, kind, n)?
        .iter()
        .filter_map(link::object_destination)
        .collect())
}

/// Whether two parsing names are one item: equal without regard to case.
pub fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Calls `remove` on every object of `objects` whose name (`name_of`) is `parsing_name`; the count removed. The first
/// failure stops the walk and is returned. Pure over the closures, so it is tested with fakes.
pub fn remove_matching<T, E>(
    objects: &[T],
    parsing_name: &str,
    name_of: impl Fn(&T) -> Option<String>,
    mut remove: impl FnMut(&T) -> Result<(), E>,
) -> Result<usize, E> {
    let mut removed = 0;
    for object in objects {
        if name_of(object).is_some_and(|n| same_name(&n, parsing_name)) {
            remove(object)?;
            removed += 1;
        }
    }
    Ok(removed)
}

/// Removes the item whose parsing name is `parsing_name` from the Recent and Frequent lists of `app_id`
/// (`RemoveDestination` with the object re-read from `GetList`). `Ok(false)` when no item matches. A list that cannot
/// be read is skipped as long as the other one can; both failing is the first error.
pub fn remove(app_id: &str, parsing_name: &str) -> Result<bool, Error> {
    // SAFETY: plain COM calls on interfaces owned here.
    let destinations: IApplicationDestinations = unsafe {
        let d: IApplicationDestinations =
            CoCreateInstance(&ApplicationDestinations, None, CLSCTX_INPROC_SERVER)?;
        d.SetAppID(&HSTRING::from(app_id))?;
        d
    };
    let mut removed = 0;
    let mut first_error = None;
    let mut readable = false;
    for kind in [Known::Recent, Known::Frequent] {
        let objects = match list_objects(app_id, kind, REMOVE_SCAN) {
            Ok(o) => o,
            Err(e) => {
                first_error.get_or_insert(e);
                continue;
            }
        };
        readable = true;
        removed += remove_matching(
            &objects,
            parsing_name,
            |o| link::object_destination(o).map(|d| d.parsing_name),
            // SAFETY: the object came from `GetList` of this app.
            |o| unsafe { destinations.RemoveDestination(o) },
        )?;
    }
    match (readable, first_error) {
        (false, Some(e)) => Err(e),
        _ => Ok(removed > 0),
    }
}

/// The bytes of a file, at most [`MAX_FILE_BYTES`]; a larger file is an error, never a partial read.
fn read_file(path: &Path) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| Error::Win(e.into()))?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(Error::File("jump list file larger than the cap"));
    }
    Ok(bytes)
}

/// Opens a compound file held in `bytes`, read-only, in memory.
pub fn open_storage(bytes: &[u8]) -> Result<IStorage, Error> {
    // SAFETY: the memory is allocated, filled and unlocked here; on success the lock bytes object owns it and frees it
    // (`fdeleteonrelease`), on failure it is freed here.
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1))?;
        let ptr = GlobalLock(mem);
        if ptr.is_null() {
            let _ = GlobalFree(Some(mem));
            return Err(Error::File("no memory for the jump list file"));
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(mem);
        let lock_bytes = match CreateILockBytesOnHGlobal(Some(HGLOBAL(mem.0)), true) {
            Ok(l) => l,
            Err(e) => {
                let _ = GlobalFree(Some(mem));
                return Err(e.into());
            }
        };
        Ok(StgOpenStorageOnILockBytes(
            &lock_bytes,
            None,
            STGM(STGM_READ.0 | STGM_SHARE_EXCLUSIVE.0),
            None,
            Some(0),
        )?)
    }
}

/// The whole of one stream of `storage`, at most [`MAX_FILE_BYTES`].
pub fn read_stream(storage: &IStorage, name: &str) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    // SAFETY: the buffer is writable for the length given; `read` is what the call reports.
    unsafe {
        let stream = storage.OpenStream(
            &HSTRING::from(name),
            None,
            STGM(STGM_READ.0 | STGM_SHARE_EXCLUSIVE.0),
            0,
        )?;
        loop {
            let mut read = 0u32;
            stream
                .Read(
                    chunk.as_mut_ptr().cast(),
                    chunk.len() as u32,
                    Some(&mut read),
                )
                .ok()?;
            if read == 0 {
                break;
            }
            out.extend_from_slice(&chunk[..read as usize]);
            if out.len() as u64 > MAX_FILE_BYTES {
                return Err(Error::File("jump list stream larger than the cap"));
            }
        }
    }
    Ok(out)
}

/// The pinned items of an `automaticDestinations-ms` file, in pin order. The `DestList` must pass its checks (else the
/// error says which and the caller shows no Pinned section); an item whose stream is missing or does not load as a link
/// is left out.
pub fn pinned(file: &Path) -> Result<Vec<Destination>, Error> {
    let storage = open_storage(&read_file(file)?)?;
    let list = destlist::parse(&read_stream(&storage, "DestList")?)?;
    Ok(list
        .pinned()
        .into_iter()
        .take(MAX_PINNED)
        .filter_map(|e| read_stream(&storage, &format!("{:x}", e.number)).ok())
        .filter_map(|data| link::load_link(&data))
        .collect())
}

/// One category of a custom file with its items.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub kind: custom_file::Kind,
    /// The category's own name (indirect strings resolved); empty for a known category and for tasks.
    pub title: String,
    /// The links, separators and links that do not load left out. Empty for a known category.
    pub items: Vec<Destination>,
}

/// What [`custom`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomList {
    pub sections: Vec<Section>,
    /// False when the container failed a check: the sections are the whole categories before the fault, or, with none, the
    /// class id scan as one tasks section with no names.
    pub whole: bool,
}

fn load_range(bytes: &[u8], range: &std::ops::Range<usize>) -> Option<Destination> {
    link::load_link(bytes.get(range.clone())?)
}

/// The categories of a `customDestinations-ms` file. A file that cannot be read is an error; one that fails its format
/// check degrades as [`CustomList::whole`] says.
pub fn custom(file: &Path) -> Result<CustomList, Error> {
    let bytes = read_file(file)?;
    let parsed = custom_file::parse(&bytes);
    if parsed.categories.is_empty() && !parsed.whole {
        let items: Vec<Destination> = custom_file::scan(&bytes)
            .iter()
            .filter_map(|r| load_range(&bytes, r))
            .collect();
        let sections = if items.is_empty() {
            Vec::new()
        } else {
            vec![Section {
                kind: custom_file::Kind::Tasks,
                title: String::new(),
                items,
            }]
        };
        return Ok(CustomList {
            sections,
            whole: false,
        });
    }
    let sections = parsed
        .categories
        .iter()
        .filter(|c| c.kind != custom_file::Kind::Empty)
        .map(|c| Section {
            title: match &c.kind {
                custom_file::Kind::Custom(name) => link::resolve_indirect(name.clone()),
                _ => String::new(),
            },
            kind: c.kind.clone(),
            items: c
                .links
                .iter()
                .filter_map(|r| load_range(&bytes, r))
                .collect(),
        })
        .collect();
    Ok(CustomList {
        sections,
        whole: parsed.whole,
    })
}

#[cfg(test)]
mod tests;
