//! The keyboard layout for the top bar's keyboard item (`docs/status-items-extra.md` 4): the layout of the app the user
//! types in, the list of the user's input methods with their names, and switching. Documented APIs only.
//!
//! # What the UI thread uses
//!
//! * [`current`]: the layout handle of the app whose window you pass (a few µs, any thread).
//! * [`state`]: the list ([`State`]): [`State::shown`] (two entries or more), [`State::code_of`] (the bar's text for a
//!   handle), [`match_entry`] (the check mark in the popover).
//! * [`switch`] (`choose`, `retry`, `apply`): picking an entry for the app the user came from.
//! * [`refresh`], [`refresh_soon`]: read the list again (the popover opened; `HSHELL_LANGUAGE` came).
//!
//! # No polling
//!
//! One thread (STA, `keyboard`) owns the TSF objects and waits on the registry keys where Windows keeps the user's input
//! methods (`RegNotifyChangeKeyValue`), on a job event, and on its message queue (the TSF language bar sink's
//! callbacks). It reads the list at start and after a registry change (300 ms after the last write: Settings writes
//! several values in a row), publishes it for [`state`], and calls the `notify` function given to [`start`] with
//! [`Change::List`] only when the list differs from the last one it published.
//!
//! [`Change::Layout`] comes from the language bar sink (`OnThreadItemChange`, `OnSetFocus`): the current layout may
//! have changed, read it again with [`current`]. Whether the sink fires for a switch in another process on every
//! build is unproven, so nothing depends on it: the UI also reads on every foreground change, on `HSHELL_LANGUAGE`
//! and after its own pick (§4.3). The sink is allowed to be noisy; reading is cheap.
//! It is advised only while the published list has two entries or more (the item is shown) and unadvised when the list
//! drops below: with one layout every focus change of every app would otherwise wake the thread for nothing.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, MutexGuard};

use windows::core::GUID;

mod names;
mod read;
pub mod switch;
mod tsf;
mod watch;

pub use names::{code_of, codes, Locale};
pub use read::{current, input_thread, installed, match_entry, per_window_mode};

use self::watch::{Event, Job};

/// A keyboard layout handle (`HKL`); its low word is the language id.
pub type Hkl = usize;

/// What an entry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A plain keyboard layout (`TF_PROFILETYPE_KEYBOARDLAYOUT`).
    Layout,
    /// A text input processor, an IME (`TF_PROFILETYPE_INPUTPROCESSOR`).
    Tip,
}

/// One input method of the user.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub kind: Kind,
    pub langid: u16,
    /// The layout handle: the entry's own, else its substitute; `0` for a TIP that has none.
    pub hkl: Hkl,
    pub clsid: GUID,
    pub profile: GUID,
    /// The bar's text (`FR`, `EN-US`, `FR2`; `docs/status-items-extra.md` 4.1).
    pub code: String,
    /// "French (France)".
    pub language: String,
    /// The layout's display name ("French"), or the TIP's description ("Microsoft IME"). Cleaned, at most 64
    /// characters, possibly empty.
    pub name: String,
}

/// The user's input methods, in Settings' order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub entries: Vec<Entry>,
    /// The list came from TSF. `false`: TSF failed and `entries` are the plain layouts of `GetKeyboardLayoutList`
    /// (no IMEs), or empty when that failed too.
    pub tsf: bool,
    /// Each app window keeps its own input method ([`per_window_mode`]); only changes how a pick is applied.
    pub per_window: bool,
}

impl State {
    /// The item is shown with two entries or more: with one there is nothing to switch to, with none the list is
    /// unknown (`docs/status-items-extra.md` 4.6).
    pub fn shown(&self) -> bool {
        self.entries.len() >= 2
    }

    /// The bar's text for the layout `hkl` of the current app: the code of its entry, else the language id's code
    /// (a layout an app loaded that is not in the user's list).
    pub fn code_of(&self, hkl: Hkl) -> String {
        match match_entry(&self.entries, hkl) {
            Some(i) => self.entries[i].code.clone(),
            None => code_of((hkl & 0xFFFF) as u16),
        }
    }
}

/// What the worker tells the UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// [`state`] differs from the last published list.
    List,
    /// The language bar says a thread's layout changed or a thread got the focus: read [`current`] again.
    Layout,
}

// --- the list -----------------------------------------------------------------------------------------------------

fn build_entries(raw: &[tsf::Raw]) -> Vec<Entry> {
    let locales: Vec<Locale> = raw.iter().map(|r| names::locale_of(r.langid)).collect();
    let codes = codes(&locales);
    raw.iter()
        .zip(codes)
        .map(|(r, code)| {
            let kind = tsf::kind_of(r.kind);
            let hkl = if r.hkl != 0 { r.hkl } else { r.substitute };
            let name = match kind {
                Kind::Layout => names::layout_name(hkl),
                Kind::Tip => tsf::description(&r.clsid, r.langid, &r.profile),
            };
            Entry {
                kind,
                langid: r.langid,
                hkl,
                clsid: r.clsid,
                profile: r.profile,
                code,
                language: names::language_display(r.langid),
                name,
            }
        })
        .collect()
}

/// The plain layouts of `GetKeyboardLayoutList`, the list when TSF fails.
fn fallback_entries() -> Vec<Entry> {
    let handles = installed();
    let locales: Vec<Locale> = handles
        .iter()
        .map(|h| names::locale_of((h & 0xFFFF) as u16))
        .collect();
    handles
        .iter()
        .zip(codes(&locales))
        .map(|(&hkl, code)| {
            let langid = (hkl & 0xFFFF) as u16;
            Entry {
                kind: Kind::Layout,
                langid,
                hkl,
                clsid: GUID::zeroed(),
                profile: GUID::zeroed(),
                code,
                language: names::language_display(langid),
                name: names::layout_name(hkl),
            }
        })
        .collect()
}

/// Reads the list now: TSF, else `GetKeyboardLayoutList`. About 2 ms cold, 0.3 ms warm (S1). The calling thread needs
/// COM initialised; the worker is the one that normally calls it.
pub fn read_list() -> State {
    let per_window = per_window_mode().unwrap_or(false);
    match tsf::enumerate() {
        Ok(raw) => State {
            entries: build_entries(&raw),
            tsf: true,
            per_window,
        },
        Err(e) => {
            log::warn!("keyboard: no TSF profile list ({e}); the plain layouts only, no IMEs");
            State {
                entries: fallback_entries(),
                tsf: false,
                per_window,
            }
        }
    }
}

// --- the service --------------------------------------------------------------------------------------------------

struct Service {
    jobs: Sender<Job>,
    wake: Arc<Event>,
}

static SERVICE: Mutex<Option<Service>> = Mutex::new(None);
static STATE: Mutex<State> = Mutex::new(State {
    entries: Vec::new(),
    tsf: false,
    per_window: false,
});
/// Counts starts and stops. A worker publishes only while the number is the one it started with, so a stopped worker
/// never publishes again and [`stop`] does not wait for it.
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The list as the worker last published it (empty before the first read).
pub fn state() -> State {
    lock(&STATE).clone()
}

/// Whether the item is shown ([`State::shown`] of the published list), checked under the lock without a copy of the
/// list: the UI asks this before it reads anything else.
pub fn shown() -> bool {
    shown_in(&STATE)
}

fn shown_in(shared: &Mutex<State>) -> bool {
    lock(shared).shown()
}

/// `true` when the worker runs.
pub fn running() -> bool {
    lock(&SERVICE).is_some()
}

/// Starts the worker (nothing happens when it runs already). `notify` is called from the worker thread: keep it short
/// (a posted message).
pub fn start(notify: impl Fn(Change) + Send + 'static) -> Result<(), String> {
    let mut service = lock(&SERVICE);
    if service.is_some() {
        return Ok(());
    }
    let wake = Arc::new(Event::new()?);
    let (jobs, queue) = channel();
    let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    let context = watch::Context {
        generation,
        queue,
        jobs: jobs.clone(),
        wake: wake.clone(),
        notify: Box::new(notify),
    };
    std::thread::Builder::new()
        .name("keyboard".into())
        .spawn(move || watch::worker(context))
        .map_err(|e| format!("keyboard worker: {e}"))?;
    *service = Some(Service { jobs, wake });
    Ok(())
}

/// Stops the worker and forgets the list. Does not wait for it: it leaves on its own and publishes nothing any more.
/// Harmless when it does not run.
pub fn stop() {
    let service = lock(&SERVICE).take();
    GENERATION.fetch_add(1, Ordering::AcqRel);
    if let Some(service) = service {
        let _ = service.jobs.send(Job::Stop);
        service.wake.set();
    }
    *lock(&STATE) = State::default();
}

fn send(job: Job) -> bool {
    lock(&SERVICE).as_ref().is_some_and(|s| {
        let sent = s.jobs.send(job).is_ok();
        s.wake.set();
        sent
    })
}

/// Reads the list again now (the popover opened). A repeat of the published list wakes nobody. No effect while the
/// worker does not run.
pub fn refresh() {
    send(Job::Relist);
}

/// Reads the list again 300 ms after the last call (`HSHELL_LANGUAGE` says a layout was loaded). No effect while the
/// worker does not run.
pub fn refresh_soon() {
    send(Job::RelistSoon);
}

/// Writes the list for the worker of `generation`; `None` (nothing written) when it was stopped meanwhile, else
/// whether the list differs from the one before.
fn publish(generation: u64, state: State) -> Option<bool> {
    let mut shared = lock(&STATE);
    if GENERATION.load(Ordering::Acquire) != generation {
        return None;
    }
    let changed = *shared != state;
    *shared = state;
    Some(changed)
}

fn is_current(generation: u64) -> bool {
    GENERATION.load(Ordering::Acquire) == generation
}

#[cfg(test)]
mod tests;
