//! The microphone service for the top bar's microphone item (`docs/audio-items.md` 5, 7.3): the mute and level of the
//! default capture devices, the list of capture devices, switching the default capture device, and which apps capture
//! now. Runs while `top_bar.microphone` is on.
//!
//! # In use
//!
//! The consent store is dead on build 26300, so the source is the audio sessions of the **active capture endpoints**
//! (`IAudioSessionManager2`; every shared-mode capture stream is one). A session that is `Active` and whose image is not
//! on the ignore list makes the microphone "in use" ([`in_use`]). The manager is enumerated first and registered after
//! (it sends nothing before a client enumerated); each session has an `IAudioSessionEvents` for start, stop and end.
//!
//! # Mute and level
//!
//! A mute reaches the console capture default and, when it is another device, the communications default
//! ([`users::mute_targets`]); [`MicState::muted`] is "every target is muted". [`toggle_muted`] mutes all unless all are
//! muted. The level is the console default's, and an app's AGC moves it many times a second during a call: it is read and
//! published **only while [`want_level`] is on** (the popover is open). With it off, an AGC callback that leaves the mute
//! as it was is dropped in the callback itself (`events::needs_read`): no job on the worker and no message to the UI.
//!
//! # No polling
//!
//! One worker thread (`audio-mic`, MTA) blocks on a channel. Its wake-ups are COM callbacks that only send a job: device
//! events, a session created on a capture endpoint, a session's state or end, and the level or mute of a target. It reads
//! the state, keeps it for [`state`] and calls `notify` when it differs from the last one published. The only timer is
//! the 1500 ms wait for the change event of a pending switch.
//!
//! [`set_muted`], [`toggle_muted`] and [`set_volume`] update the shared state at once and ask the worker to apply it;
//! until it has applied every such job a read of the system must not overwrite them (the pattern of [`super`]). Our own
//! calls carry [`EVENT_CONTEXT`], so their echo is not news. [`stop`] does not wait: each worker has a generation and
//! publishes only while it is the current one. When the audio service restarts the worker builds its objects again.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Mutex, MutexGuard};

use windows::core::GUID;

mod events;
mod users;
mod worker;

pub use users::{in_use, mute_targets, muted_of, normalise_ignore, toggle_of, users_of};
pub use users::{Activity, Session};

use super::{Device, SwitchStatus};
use worker::worker;

/// The id of our own mute and level changes.
const EVENT_CONTEXT: GUID = GUID::from_u128(0x9d3e_5b17_c602_4f8a_a1d4_2e7b_93c0_58f1);

/// The ignore list until [`set_ignore`] is called: NVIDIA Container holds the microphone all the time.
pub const DEFAULT_IGNORE: &[&str] = &["nvcontainer.exe"];

/// An app that captures now, or that would (ignored).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MicUser {
    /// The capture endpoint the app captures from.
    pub device_id: String,
    /// `aumid:<AUMID>`, `path:<image path, lower case>` or `pid:<n>`: the same app on one endpoint is one user.
    pub group: String,
    /// The first process of the group (a WebView2 helper answers with its host).
    pub pid: u32,
    pub image: Option<String>,
    pub aumid: Option<String>,
    /// Its image name is on the ignore list: it does not count for [`in_use`]. Ignored users come last.
    pub ignored: bool,
}

/// What the top bar and the popover show of the microphone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MicState {
    /// An active capture endpoint exists (and the audio service runs).
    pub available: bool,
    /// Every target endpoint is muted (the console default, and the communications default when it is another one).
    pub muted: bool,
    /// The console capture default's level, 0.0 to 1.0. Refreshed live only while [`want_level`] is on.
    pub volume: f32,
    /// The active capture endpoints, in the system's order.
    pub devices: Vec<Device>,
    /// Apps with an `Active` capture session, ignored ones flagged and last.
    pub users: Vec<MicUser>,
    /// The default capture device can be switched: `IPolicyConfig` is there, the kill switch is on, and fewer than two
    /// switches failed in this run.
    pub can_switch: bool,
    pub switch: SwitchStatus,
}

impl MicState {
    /// The level in whole percent.
    pub fn percent(&self) -> u32 {
        (self.volume.clamp(0.0, 1.0) * 100.0).round() as u32
    }
}

enum Job {
    /// Scan the sessions again; `devices`: the endpoints or the defaults may have changed, so follow them first.
    Rescan {
        devices: bool,
    },
    /// An endpoint (of either flow) was added, removed or changed state: scan again when it is a capture one.
    DeviceEvent(String),
    /// The watched session with this key (its instance identifier) disconnected: let it go, then scan again.
    Disconnected(String),
    /// A session started or stopped, or a target's level or mute changed from outside: read again.
    Changed,
    SetMuted(bool),
    /// Mute every target unless all are muted ([`toggle_of`]).
    ToggleMuted,
    SetVolume(f32),
    /// Make this capture device the default ([`set_default`]).
    SetDefault {
        id: String,
    },
    /// The kill switch changed ([`set_switch_enabled`]).
    Switching(bool),
    /// The console capture default changed (`None`: there is none now).
    DefaultChanged(Option<String>),
    /// The pending switch has waited long enough (the worker's own timeout).
    Expire,
    /// The audio service stopped or runs again: drop every Core Audio object and build them again.
    Rebuild,
    Stop,
}

struct Service {
    jobs: Sender<Job>,
    /// The worker sends one `()` when it is done (its COM objects released); a disconnected channel means the same.
    done: Receiver<()>,
}

/// The state the UI sees, and how many set jobs the worker has not applied yet.
#[derive(Default)]
struct Shared {
    state: MicState,
    /// Set jobs sent and not yet applied. While it is above 0 the mute and level in `state` are the UI's: a read of the
    /// system may be older than them.
    pending: u32,
}

impl Shared {
    /// What the worker read. The mute and level stay as they are while a set job is pending, and the level also while
    /// nobody wants it (`want_level`: the popover is open). `true` when `state` changed.
    fn publish(&mut self, read: MicState, want_level: bool) -> bool {
        let mut next = read;
        let held = next.available && self.state.available;
        if held && (self.pending > 0 || !want_level) {
            next.volume = self.state.volume;
        }
        if held && self.pending > 0 {
            next.muted = self.state.muted;
        }
        let changed = next != self.state;
        self.state = next;
        changed
    }

    fn volume_set(&mut self, volume: f32) {
        self.pending += 1;
        self.state.volume = volume;
    }

    fn muted_set(&mut self, muted: bool) {
        self.pending += 1;
        self.state.muted = muted;
    }

    /// The worker applied `n` set jobs.
    fn applied(&mut self, n: u32) {
        self.pending = self.pending.saturating_sub(n);
    }
}

/// Lock order: `SERVICE`, then `SHARED`.
static SERVICE: Mutex<Option<Service>> = Mutex::new(None);
static SHARED: Mutex<Shared> = Mutex::new(Shared {
    state: MicState {
        available: false,
        muted: false,
        volume: 0.0,
        devices: Vec::new(),
        users: Vec::new(),
        can_switch: false,
        switch: SwitchStatus::Idle,
    },
    pending: 0,
});
/// Which worker is the current one: [`start`] and [`stop`] move it on; a worker publishes only while its own is current.
static GENERATION: AtomicU64 = AtomicU64::new(0);
/// The popover is open: publish the level ([`want_level`]).
static WANT_LEVEL: AtomicBool = AtomicBool::new(false);
/// The ignore list ([`set_ignore`]); `None`: [`DEFAULT_IGNORE`].
static IGNORE: Mutex<Option<Vec<String>>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The ignore list in force.
fn ignore_list() -> Vec<String> {
    lock(&IGNORE)
        .clone()
        .unwrap_or_else(|| DEFAULT_IGNORE.iter().map(|name| name.to_string()).collect())
}

/// The state as the worker last read it (with the changes of [`set_muted`], [`toggle_muted`] and [`set_volume`]
/// applied).
pub fn state() -> MicState {
    lock(&SHARED).state.clone()
}

/// Starts the worker (nothing happens when it runs already; one that ended, because Core Audio was not there, is
/// started again). `notify` is called from the worker thread each time [`state`] changed: keep it short (a posted
/// message). Call [`set_ignore`] and [`super::set_switch_enabled`] with the settings' values before it.
pub fn start(notify: impl Fn() + Send + 'static) -> Result<(), String> {
    let mut service = lock(&SERVICE);
    if let Some(s) = service.as_ref() {
        if matches!(s.done.try_recv(), Err(TryRecvError::Empty)) {
            return Ok(());
        }
        // The worker is gone (or about to be): make sure of it, then replace it.
        let _ = s.jobs.send(Job::Stop);
        *service = None;
    }
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    *lock(&SHARED) = Shared::default();
    let (jobs, queue) = channel();
    let (finished, done) = channel();
    let events = jobs.clone();
    std::thread::Builder::new()
        .name("audio-mic".into())
        .spawn(move || {
            worker(queue, events, generation, Box::new(notify));
            let _ = finished.send(());
        })
        .map_err(|e| format!("audio mic worker: {e}"))?;
    *service = Some(Service { jobs, done });
    Ok(())
}

/// Stops the worker (it unregisters every callback on its own) and forgets the state. Does not wait; what the worker
/// does after this call is not published. Harmless when it does not run.
pub fn stop() {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    let service = lock(&SERVICE).take();
    if let Some(service) = service {
        let _ = service.jobs.send(Job::Stop);
    }
    *lock(&SHARED) = Shared::default();
}

/// Sends a job that changes nothing in the shared state. No effect while the worker does not run.
fn send(job: Job) {
    if let Some(s) = lock(&SERVICE).as_ref() {
        let _ = s.jobs.send(job);
    }
}

/// Sends a set job and, when the worker took it, counts it as pending and applies `change` to the shared state, both
/// before the worker can see either. Nothing happens while there is no microphone to set.
fn submit(job: Job, change: impl FnOnce(&mut Shared)) {
    let service = lock(&SERVICE);
    let Some(s) = service.as_ref() else { return };
    let mut shared = lock(&SHARED);
    if shared.state.available && s.jobs.send(job).is_ok() {
        change(&mut shared);
    }
}

/// Mutes or unmutes every target endpoint ([`MicState::muted`]). No effect while the worker does not run.
pub fn set_muted(muted: bool) {
    submit(Job::SetMuted(muted), |s| s.muted_set(muted));
}

/// What a click on the item does: mutes every target unless all are muted, then unmutes them.
pub fn toggle_muted() {
    let service = lock(&SERVICE);
    let Some(s) = service.as_ref() else { return };
    let mut shared = lock(&SHARED);
    if shared.state.available && s.jobs.send(Job::ToggleMuted).is_ok() {
        let next = toggle_of(&[shared.state.muted]);
        shared.muted_set(next);
    }
}

/// Sets the level of the console capture default (0.0 to 1.0). No effect while the worker does not run.
pub fn set_volume(volume: f32) {
    if !volume.is_finite() {
        return;
    }
    let volume = volume.clamp(0.0, 1.0);
    submit(Job::SetVolume(volume), |s| s.volume_set(volume));
}

/// Makes the capture device `id` (an id from [`MicState::devices`]) the default. Console and multimedia move;
/// communications moves only when it was on the same device as console before. The outcome shows in
/// [`MicState::switch`]. No effect while the worker does not run or [`MicState::can_switch`] is false.
pub fn set_default(id: &str) {
    send(Job::SetDefault { id: id.to_string() });
}

/// The popover is open (`true`): publish the level, now and when it changes. Closed (`false`): publish it no more.
pub fn want_level(want: bool) {
    WANT_LEVEL.store(want, Ordering::SeqCst);
    if want {
        send(Job::Changed);
    }
}

/// The popover is open ([`want_level`]): [`MicState::volume`] is live. Closed, it is the last one published.
pub fn level_wanted() -> bool {
    WANT_LEVEL.load(Ordering::SeqCst)
}

/// The image names of apps that never count as "in use" (`top_bar.microphone_ignore`; compared without case, a path is
/// cut to its file name). Until it is called the list is [`DEFAULT_IGNORE`]. Applies at once while the worker runs.
pub fn set_ignore(images: Vec<String>) {
    *lock(&IGNORE) = Some(normalise_ignore(images));
    send(Job::Changed);
}

/// The kill switch `top_bar.volume_switch` for the capture flow. The output service's [`super::set_switch_enabled`]
/// stores the value that the next worker reads; this one tells the running worker.
pub fn set_switch_enabled(enabled: bool) {
    send(Job::Switching(enabled));
}

#[cfg(test)]
mod tests;
