//! The newest items of a folder (`docs/dock-extras.md` 4.4).
//!
//! [`newest_counted`] reads a folder with one `FindFirstFileExW(FindExInfoBasic, FIND_FIRST_EX_LARGE_FETCH)` pass and
//! keeps the best `n` entries in a bounded heap, so a Downloads folder of 5,000 files costs one directory read and no
//! file is opened. The ranking and the exclusions are pure ([`Picker`]); only `newest_counted` touches the OS.

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::ffi::OsString;
use std::fmt;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, HANDLE},
        Storage::FileSystem::{
            FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_OFFLINE,
            FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
            FILE_ATTRIBUTE_SYSTEM, FIND_FIRST_EX_LARGE_FETCH, WIN32_FIND_DATAW,
        },
    },
};

#[cfg(test)]
mod tests;

/// Extensions of files a browser is still writing (compared lower-case, without the dot).
const PARTIAL_EXTENSIONS: [&str; 5] = ["crdownload", "part", "partial", "download", "opdownload"];

/// How often the directory loop looks at the cancel flag.
const CANCEL_EVERY: usize = 256;

/// `FILETIME` ticks (100 ns) between 1601-01-01 and the Unix epoch.
const FILETIME_UNIX_EPOCH: u64 = 116_444_736_000_000_000;

/// The order of a folder's items (`dock.stacks[].sort`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    /// Creation time, newest first (a download is created when it starts).
    Added,
    /// Last write time, newest first.
    Modified,
    /// Case-insensitive name, A first.
    Name,
}

/// One item of a folder: a file or a sub-folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The file name (no directory).
    pub name: String,
    /// The folder joined with the name.
    pub path: PathBuf,
    /// Creation time (the epoch when the file system has none).
    pub created: SystemTime,
    /// Last write time.
    pub modified: SystemTime,
    /// `FILE_ATTRIBUTE_*` bits as the directory read returned them.
    pub attrs: u32,
    pub is_dir: bool,
}

impl Entry {
    /// Cloud placeholders (`RECALL_ON_DATA_ACCESS`, `RECALL_ON_OPEN`, `OFFLINE`): a thumbnail must not download them.
    pub fn is_cloud_placeholder(&self) -> bool {
        self.attrs
            & (FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0
                | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
                | FILE_ATTRIBUTE_OFFLINE.0)
            != 0
    }
}

/// Why a folder could not be listed. Every variant reads as "Folder not available" to the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListError {
    /// The folder (or a part of its path) does not exist, or the path is not a folder.
    NotFound,
    AccessDenied,
    /// Any other Win32 error code.
    Os(u32),
    /// The cancel flag went up while the folder was read.
    Cancelled,
}

impl fmt::Display for ListError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("folder not found"),
            Self::AccessDenied => f.write_str("access denied"),
            Self::Os(code) => write!(f, "Win32 error {code}"),
            Self::Cancelled => f.write_str("cancelled"),
        }
    }
}

impl std::error::Error for ListError {}

/// The best `n` entries of `dir` by `sort`, best first. One directory read; `cancel` is looked at every few hundred
/// entries and ends the read with [`ListError::Cancelled`].
#[cfg(test)]
pub fn newest(
    dir: &Path,
    n: usize,
    sort: Sort,
    cancel: &AtomicBool,
) -> Result<Vec<Entry>, ListError> {
    newest_counted(dir, n, sort, cancel).map(|(entries, _)| entries)
}

/// The best `n` entries of `dir` by `sort`, best first, and how many items the folder holds in all, under the same exclusions (what "N more" counts from).
pub fn newest_counted(
    dir: &Path,
    n: usize,
    sort: Sort,
    cancel: &AtomicBool,
) -> Result<(Vec<Entry>, usize), ListError> {
    let mut picker = Picker::new(n, sort);
    let mut pattern: Vec<u16> = dir.join("*").as_os_str().encode_wide().collect();
    pattern.push(0);
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: `pattern` is NUL-terminated and outlives the call; `data` is a `WIN32_FIND_DATAW`, the type
    // `FindExInfoBasic` fills.
    let handle = unsafe {
        FindFirstFileExW(
            PCWSTR(pattern.as_ptr()),
            FindExInfoBasic,
            std::ptr::from_mut(&mut data).cast(),
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )
    }
    .map_err(|e| list_error(win32_code(e.code().0)))?;
    let _guard = FindGuard(handle);
    let mut seen = 0usize;
    loop {
        if let Some(entry) = entry_of(dir, &data) {
            picker.push(entry);
        }
        seen += 1;
        if seen.is_multiple_of(CANCEL_EVERY) && cancel.load(AtomicOrdering::Relaxed) {
            return Err(ListError::Cancelled);
        }
        // SAFETY: `handle` is open (closed by the guard) and `data` is a valid out buffer.
        if unsafe { FindNextFileW(handle, &mut data) }.is_err() {
            // ERROR_NO_MORE_FILES ends the read; any other error ends it with what was read so far.
            break;
        }
    }
    if cancel.load(AtomicOrdering::Relaxed) {
        return Err(ListError::Cancelled);
    }
    let total = picker.total();
    Ok((picker.finish(), total))
}

/// Closes a `FindFirstFileExW` handle.
struct FindGuard(HANDLE);

impl Drop for FindGuard {
    fn drop(&mut self) {
        // SAFETY: the handle came from `FindFirstFileExW` and is closed once.
        let _ = unsafe { FindClose(self.0) };
    }
}

/// The Win32 code of an `HRESULT` made by `HRESULT_FROM_WIN32` (the code itself otherwise).
fn win32_code(hresult: i32) -> u32 {
    let bits = hresult as u32;
    if bits >> 16 == 0x8007 {
        bits & 0xFFFF
    } else {
        bits
    }
}

fn list_error(code: u32) -> ListError {
    if code == ERROR_FILE_NOT_FOUND.0 || code == ERROR_PATH_NOT_FOUND.0 || code == ERROR_DIRECTORY {
        ListError::NotFound
    } else if code == ERROR_ACCESS_DENIED.0 {
        ListError::AccessDenied
    } else {
        ListError::Os(code)
    }
}

/// `ERROR_DIRECTORY`: the path names a file, not a folder.
const ERROR_DIRECTORY: u32 = 267;

/// The entry a find record describes; `None` for `.` and `..`.
fn entry_of(dir: &Path, data: &WIN32_FIND_DATAW) -> Option<Entry> {
    let len = data
        .cFileName
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(data.cFileName.len());
    let wide = &data.cFileName[..len];
    // The label may lose an unpaired surrogate; the path keeps the exact wide name, so a delete hits the right file.
    let name = String::from_utf16_lossy(wide);
    if name == "." || name == ".." {
        return None;
    }
    let attrs = data.dwFileAttributes;
    Some(Entry {
        path: dir.join(OsString::from_wide(wide)),
        name,
        created: file_time(
            data.ftCreationTime.dwHighDateTime,
            data.ftCreationTime.dwLowDateTime,
        ),
        modified: file_time(
            data.ftLastWriteTime.dwHighDateTime,
            data.ftLastWriteTime.dwLowDateTime,
        ),
        attrs,
        is_dir: attrs & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
    })
}

/// A `FILETIME` as a `SystemTime`; a time before 1970 (or none) is the epoch.
fn file_time(high: u32, low: u32) -> SystemTime {
    let ticks = (u64::from(high) << 32) | u64::from(low);
    match ticks.checked_sub(FILETIME_UNIX_EPOCH) {
        Some(since) => UNIX_EPOCH + Duration::from_nanos(since.saturating_mul(100)),
        None => UNIX_EPOCH,
    }
}

/// True for what a stack never lists: hidden or system items, `desktop.ini`, partial downloads.
pub fn is_excluded(name: &str, attrs: u32) -> bool {
    if attrs & (FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0) != 0 {
        return true;
    }
    if name.eq_ignore_ascii_case("desktop.ini") {
        return true;
    }
    match name.rsplit_once('.') {
        Some((_, ext)) => PARTIAL_EXTENSIONS
            .iter()
            .any(|p| ext.eq_ignore_ascii_case(p)),
        None => false,
    }
}

/// `Less` when `a` comes before `b` in the list: newest first for the time sorts, A first for the name sort; ties by
/// case-insensitive name, then by exact name so the order is total.
pub fn rank(a: &Entry, b: &Entry, sort: Sort) -> Ordering {
    let by_time = match sort {
        Sort::Added => b.created.cmp(&a.created),
        Sort::Modified => b.modified.cmp(&a.modified),
        Sort::Name => Ordering::Equal,
    };
    by_time
        .then_with(|| lower(&a.name).cmp(&lower(&b.name)))
        .then_with(|| a.name.cmp(&b.name))
}

fn lower(name: &str) -> String {
    name.chars().flat_map(char::to_lowercase).collect()
}

/// A heap item ordered by [`rank`]: the top of the max-heap is the worst entry kept.
struct Ranked {
    entry: Entry,
    sort: Sort,
}

impl PartialEq for Ranked {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Ranked {}

impl PartialOrd for Ranked {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Ranked {
    fn cmp(&self, other: &Self) -> Ordering {
        rank(&self.entry, &other.entry, self.sort)
    }
}

/// Keeps the best `n` entries of a stream, dropping the excluded ones.
pub struct Picker {
    heap: BinaryHeap<Ranked>,
    n: usize,
    sort: Sort,
    /// Entries seen that are not excluded, kept or not.
    total: usize,
}

impl Picker {
    pub fn new(n: usize, sort: Sort) -> Self {
        Self {
            heap: BinaryHeap::with_capacity(n.saturating_add(1).min(1024)),
            n,
            sort,
            total: 0,
        }
    }

    /// How many entries pushed so far are not excluded (the folder's count for "N more").
    pub fn total(&self) -> usize {
        self.total
    }

    pub fn push(&mut self, entry: Entry) {
        if is_excluded(&entry.name, entry.attrs) {
            return;
        }
        self.total += 1;
        if self.n == 0 {
            return;
        }
        self.heap.push(Ranked {
            entry,
            sort: self.sort,
        });
        if self.heap.len() > self.n {
            self.heap.pop();
        }
    }

    /// The kept entries, best first.
    pub fn finish(self) -> Vec<Entry> {
        self.heap
            .into_sorted_vec()
            .into_iter()
            .map(|r| r.entry)
            .collect()
    }
}

/// The best `n` of `entries` by `sort`, best first, without the excluded ones (see [`is_excluded`]).
#[cfg(test)]
pub fn pick_newest(entries: impl IntoIterator<Item = Entry>, n: usize, sort: Sort) -> Vec<Entry> {
    let mut picker = Picker::new(n, sort);
    for entry in entries {
        picker.push(entry);
    }
    picker.finish()
}
