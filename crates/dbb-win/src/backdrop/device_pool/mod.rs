//! The capture device of each adapter: shared by every mirror that runs, parked for the next mirror when none holds it,
//! released after a while.
//!
//! One device per adapter. A device, its immediate context and its driver threads cost memory and wake-ups, and the
//! driver leaks handles for each one (below); the rings of all mirrors (bars, docks, popups) run on one. That needs no
//! ordering between rings: the writer never waits on the GPU for the glass queue (`share::ring` skips a slot whose
//! read has not run), it only copies and signals its own fence, so two rings on one immediate context cannot make a
//! cycle. [`take`] lends the live device of an adapter (a new holder), [`adopt`] registers a device that was just made,
//! [`park`] is a holder letting go: the last one parks the device.
//!
//! Why they are kept. The display driver leaks two kernel handles (a mutant and a section, named `{GUID}_v<n>`) and a
//! little GPU memory (about 0.28 MB) for every D3D11 device that ever made a shared NT-handle texture, and does not give
//! them back when the device is released (measured with a device per mirror: +2 handles and +0.28 MB per start of the
//! refraction mode, linear over 60 mode switches; a single device that makes any number of shared textures leaks them
//! once). A mirror that is stopped and started again, as a switch of the glass mode does, takes the device of the one
//! before from here, so the devices made are as many as the mirrors that ran at the same time. A very fast toggle
//! while a start still runs finds the pool empty and makes a new device (+2 handles); that is rare and bounded.
//!
//! A parked device is flushed first (Direct3D 11 destroys a released resource only when its context runs again) and
//! costs its driver thread's wake-ups while it waits, so it is released when [`KEEP`] has passed without a mirror
//! taking it.
//!
//! A parked device is handed out only when it is alive and its queue is idle: a context stuck behind work that never
//! finishes (a device loss and rebuild of the glass) would freeze every bar that uses it. [`park`] ends an event query
//! after the flush; [`take`] asks it without waiting and releases a device whose query is not done, as it does a
//! removed one. A live device that the driver removed is not lent again; its holders let it go as they stop.
//!
//! A device the driver removes while mirrors hold it freezes every one of them with no sign (no frame, no error). Each
//! lent device has a watch (`ID3D11Device4::RegisterDeviceRemovedEvent`, an event waited for on the thread pool: nothing
//! runs while the device lives); when it fires, every holder's `SourceCounters::device_removed` is set and its owner is
//! woken, which treats it like a closed capture: option B, then a new start, which finds the removed device refused
//! and makes another.
//!
//! Mirrors that start together find nobody holding a device and each would make one (+2 leaked handles each): the
//! first one claims the make ([`Taken::Make`]), the others wait for its device and borrow it.

mod pool;
mod registry;
#[cfg(test)]
mod tests;
mod watch;

use std::{
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};

use pool::{end_queue, park_into, take_from, Parked, SHARED};
use registry::{
    abandon_making, finish_making, lend_or_claim, Claimed, HolderId, Registry, MAKE_WAIT,
};
use watch::Handle3d;
pub use watch::Removal;

use super::capture::{lock, D3d};

/// How long a parked device waits for the next mirror.
pub const KEEP: Duration = Duration::from_secs(60);

/// The identity of an adapter (`LUID` low and high part): a device serves only its own.
pub type AdapterKey = (u32, i32);

fn device_removed(d3d: &D3d) -> bool {
    removal_reason(d3d) != 0
}

/// The HRESULT a removed device reports (0 while it lives).
fn removal_reason(d3d: &D3d) -> i32 {
    // SAFETY: a plain call on a live device; a removed device reports why.
    unsafe { d3d.device.GetDeviceRemovedReason() }.map_or_else(|e| e.code().0, |()| 0)
}

static LENT: Mutex<Registry<Handle3d, Removal>> = Mutex::new(Registry::new());

/// Notified when a device was made or its attempt failed ([`lend_or_claim`]).
static MADE: Condvar = Condvar::new();

/// A mirror's hold on the capture device of an adapter: its holder number in the registry. Give it back with [`park`];
/// one that is dropped is parked the same way.
pub struct Lease {
    key: AdapterKey,
    d3d: D3d,
    holder: HolderId,
    /// The hold was given back already.
    given_back: bool,
}

impl Lease {
    fn new(key: AdapterKey, d3d: D3d, holder: HolderId) -> Self {
        Self {
            key,
            d3d,
            holder,
            given_back: false,
        }
    }

    /// Lets go of the device, once: the last holder parks it.
    fn give_back(&mut self) {
        if !std::mem::replace(&mut self.given_back, true) {
            park_device(self.key, self.d3d.clone(), self.holder);
        }
    }

    /// The adapter the device is on.
    pub fn key(&self) -> AdapterKey {
        self.key
    }

    /// The device.
    pub fn d3d(&self) -> &D3d {
        &self.d3d
    }

    /// The driver removed or reset the device.
    pub fn is_removed(&self) -> bool {
        device_removed(&self.d3d)
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.give_back();
    }
}

/// What [`take`] found for a start.
pub enum Taken {
    /// The device, held now: another mirror's, or a parked one that is alive with an idle queue.
    Lease(Lease),
    /// There is none: the caller makes it and hands it to [`Making::adopt`] (starts that run together wait for it).
    Make(Making),
    /// The start was cancelled while it waited for another start's device: it makes nothing.
    Cancelled,
}

/// The duty to make the capture device of an adapter; ends with [`adopt`](Self::adopt) or when it is dropped (a failed
/// attempt: the next start makes it).
pub struct Making {
    key: AdapterKey,
    /// The make is the claim of the adapter ([`Claimed::Make`]): it ends with this duty. A start that waited out the
    /// cap has none, and must not end the claim of the start that is still making.
    claimed: bool,
    done: bool,
}

impl Making {
    /// `d3d`, the device the caller just made, is shared from now on, and the caller is its first holder.
    pub fn adopt(mut self, d3d: D3d, removal: &Removal) -> Lease {
        let handle = Handle3d::watched(d3d.clone());
        let holder = finish_making(
            &LENT,
            &MADE,
            self.key,
            self.claimed,
            &handle,
            removal.clone(),
        );
        self.done = true;
        Lease::new(self.key, d3d, holder)
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        if !self.done {
            abandon_making::<Handle3d, Removal>(&LENT, &MADE, self.key, self.claimed);
        }
    }
}

/// The capture device of the adapter `key`, with a new holder that `removal` tells when the driver removes the device:
/// the live one that other mirrors hold, else a parked one that is alive with an idle queue (a removed one, or one whose
/// queue is stuck, is released), else the caller makes it ([`Taken::Make`]; a start that finds another making it waits
/// for that one's device, unless `cancelled` says the start is over: [`Taken::Cancelled`]). Every lease is matched by
/// one [`park`].
pub fn take(key: AdapterKey, removal: &Removal, cancelled: impl Fn() -> bool) -> Taken {
    // Devices the pool refused: released after the lock is gone.
    let mut rejected = Vec::new();
    let claimed = lend_or_claim(
        &LENT,
        &MADE,
        key,
        removal,
        || {
            let (found, mut refused) = take_from(&SHARED, key);
            rejected.append(&mut refused);
            found.map(|parked| Handle3d::watched(parked.d3d))
        },
        cancelled,
        MAKE_WAIT,
    );
    // Releasing a device takes the driver a moment: not under the lock.
    drop(rejected);
    match claimed {
        Claimed::Lent(handle, holder) => Taken::Lease(Lease::new(key, handle.d3d, holder)),
        Claimed::Make { claimed } => Taken::Make(Making {
            key,
            claimed,
            done: false,
        }),
        Claimed::Cancelled => Taken::Cancelled,
    }
}

/// A holder lets go of its device (one [`take`] or [`Making::adopt`]). While other mirrors hold it, nothing else
/// happens. The last one parks it for the next mirror, which releases it after [`KEEP`] if none took it. The caller
/// dropped the ring made on it first; a frame that the glass still holds may keep that ring alive after the park, which
/// is harmless (nothing writes it again).
pub fn park(mut lease: Lease) {
    lease.give_back();
}

/// [`park`] of the hold `holder` on `d3d`.
fn park_device(key: AdapterKey, d3d: D3d, holder: HolderId) {
    let registered = lock(&LENT).give_back(&Handle3d::plain(d3d.clone()), holder);
    // Kept to the end: the watch of the device ends after the park, outside the lock.
    let Some(_registered) = registered else {
        return;
    };
    let Some(done) = end_queue(&d3d) else {
        // Without the query the queue cannot be checked: release the device.
        log::warn!("device pool: cannot make an event query; the capture device is released");
        return;
    };
    park_into(&SHARED, KEEP, key, Parked { d3d, done }, Instant::now());
}
