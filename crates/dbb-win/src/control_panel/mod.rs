//! Control Panel items: enumerate, watch, canonical names (start-launcher.md §4.5).
//!
//! The shell's Control Panel folder is enumerated once on a parked worker thread (`dbb-launcher-cpl`, COM STA, background
//! mode while it reads), then again two seconds after the last change of the registry keys where items are registered.
//! The keys are watched with `RegNotifyChangeKeyValue`: no polling, the thread sleeps between changes.

mod enumerate;
mod modules;
mod watch;

pub(crate) use enumerate::display;

#[cfg(test)]
mod tests;

use std::os::windows::io::AsRawHandle;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};

/// One Control Panel item as the shell lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CplItem {
    /// `SIGDN_DESKTOPABSOLUTEPARSING`: a parsing name `ShellExecuteExW` and `SHCreateItemFromParsingName` take. Items whose
    /// id `SHCreateItemFromParsingName` rejects are not listed.
    pub id: String,
    /// `SIGDN_NORMALDISPLAY`, in the user's display language.
    pub name: String,
    /// The item's canonical name ("Microsoft.DeviceManager") from its CLSID registration, when it has one.
    pub canonical: Option<String>,
}

/// What the worker reports.
#[derive(Clone, Debug)]
pub enum CplEvent {
    /// The complete current list (sent only when it differs from the last one sent).
    List(Arc<Vec<CplItem>>),
    /// The folder could not be read; the worker stays and tries again after the next registry change.
    Failed(String),
}

/// The worker thread. Dropping it ends the thread and joins it, waiting at most 2 s: a worker that hangs inside a vendor
/// module is leaked with its quit event.
pub struct Watcher {
    /// The quit event, as an integer so the struct is `Send`.
    quit: isize,
    thread: Option<JoinHandle<()>>,
}

/// Starts the worker: it enumerates at once, calls `notify` from its own thread, then waits for registry changes.
pub fn start(notify: impl Fn(CplEvent) + Send + 'static) -> Watcher {
    // SAFETY: an unnamed auto-reset event; closed by `Watcher::drop` after the thread is joined.
    let quit = match unsafe { CreateEventW(None, false, false, None) } {
        Ok(h) => h,
        Err(e) => {
            log::warn!("control panel worker not started: no quit event: {e}");
            return Watcher {
                quit: 0,
                thread: None,
            };
        }
    };
    let quit_raw = quit.0 as isize;
    let spawned = std::thread::Builder::new()
        .name("dbb-launcher-cpl".into())
        .spawn(move || watch::run(&notify, HANDLE(quit_raw as *mut _)));
    match spawned {
        Ok(thread) => Watcher {
            quit: quit_raw,
            thread: Some(thread),
        },
        Err(e) => {
            log::warn!("control panel worker not started: {e}");
            // SAFETY: the handle was created above and no thread holds it.
            unsafe {
                let _ = CloseHandle(quit);
            }
            Watcher {
                quit: 0,
                thread: None,
            }
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        if self.quit == 0 {
            return;
        }
        let quit = HANDLE(self.quit as *mut _);
        // SAFETY: `quit` is the live event created by `start`; the thread only waits on it.
        unsafe {
            let _ = SetEvent(quit);
        }
        if self
            .thread
            .take()
            .is_some_and(|t| !join_within(t, STOP_WAIT))
        {
            // The worker may still wait on the event: leaking the handle is safe, closing it is not.
            log::warn!("control panel: the worker did not stop within {STOP_WAIT:?}; left running");
            return;
        }
        // SAFETY: the thread is joined, so nothing waits on the handle any more.
        unsafe {
            let _ = CloseHandle(quit);
        }
    }
}

/// How long `Watcher::drop` waits for the worker: a vendor module inside a read may hang it, and the shell's exit and
/// taskbar restore must not wait for that.
const STOP_WAIT: Duration = Duration::from_secs(2);

/// Joins `thread` when it ends within `limit`; otherwise leaks it (`mem::forget`) and returns false.
fn join_within(thread: JoinHandle<()>, limit: Duration) -> bool {
    let ms = u32::try_from(limit.as_millis()).unwrap_or(u32::MAX - 1);
    // SAFETY: the handle belongs to `thread`, which is alive for the call.
    let ended = unsafe { WaitForSingleObject(HANDLE(thread.as_raw_handle()), ms) } == WAIT_OBJECT_0;
    if ended {
        let _ = thread.join();
    } else {
        std::mem::forget(thread);
    }
    ended
}

/// The words of a canonical name without its company: "Microsoft.DeviceManager" gives `["device", "manager"]`.
///
/// The part before the first dot is the company and is dropped (a name without a dot keeps all of it). The rest splits
/// at camelCase boundaries ("NetworkAndSharingCenter"), keeps a run of capitals together ("BitLockerDriveEncryption"
/// gives "bit", "locker", …; "iSCSIInitiator" gives "i", "scsi", "initiator"), keeps digits with the word before them,
/// and lowercases every word.
pub fn canonical_words(canonical: &str) -> Vec<String> {
    let rest = canonical
        .split_once('.')
        .map_or(canonical, |(_, rest)| rest);
    let chars: Vec<char> = rest.chars().collect();
    let mut words = Vec::new();
    let mut word = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if !c.is_alphanumeric() {
            flush(&mut word, &mut words);
            continue;
        }
        if i > 0 && starts_word(chars[i - 1], c, chars.get(i + 1).copied()) {
            flush(&mut word, &mut words);
        }
        word.extend(c.to_lowercase());
    }
    flush(&mut word, &mut words);
    words
}

fn flush(word: &mut String, words: &mut Vec<String>) {
    if !word.is_empty() {
        words.push(std::mem::take(word));
    }
}

/// Whether `cur` begins a new word given the character before and after it.
fn starts_word(prev: char, cur: char, next: Option<char>) -> bool {
    if !cur.is_uppercase() {
        return false;
    }
    if prev.is_lowercase() || prev.is_ascii_digit() {
        return true;
    }
    prev.is_uppercase() && next.is_some_and(char::is_lowercase)
}

/// The CLSID a parsing name ends in, braces included: the last `::{…}` of `id` when it runs to the end and holds a GUID
/// (8-4-4-4-12 hex digits). `None` for names that end in a path or anything else, so only a real GUID reaches the registry
/// path built from it.
pub fn clsid_of(id: &str) -> Option<&str> {
    let start = id.rfind("::{")? + 2;
    let clsid = &id[start..];
    is_guid_text(clsid).then_some(clsid)
}

fn is_guid_text(s: &str) -> bool {
    let Some(inner) = s.strip_prefix('{').and_then(|s| s.strip_suffix('}')) else {
        return false;
    };
    let groups: Vec<&str> = inner.split('-').collect();
    const LENS: [usize; 5] = [8, 4, 4, 4, 12];
    groups.len() == 5
        && groups
            .iter()
            .zip(LENS)
            .all(|(g, len)| g.len() == len && g.bytes().all(|b| b.is_ascii_hexdigit()))
}
