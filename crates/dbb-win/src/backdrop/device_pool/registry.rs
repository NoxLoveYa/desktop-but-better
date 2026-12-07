//! The registry of the devices that mirrors hold now: holders, the make claim of an adapter and the wait for it.

use std::{
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};

use super::AdapterKey;
use crate::backdrop::capture::lock;

/// Which of the holders of a device a mirror is.
pub(super) type HolderId = u64;

/// Who is told when a device is removed.
pub(super) trait Notify: Clone {
    /// The driver removed or reset the device this holder runs on; `reason` is the device's `GetDeviceRemovedReason` (an
    /// HRESULT, 0 when it could not be read).
    fn device_removed(&self, reason: i32);
}

/// A device that mirrors hold at the same time, and the holders: each is told when the device is removed.
pub(super) struct Lent<H, S> {
    pub(super) key: AdapterKey,
    device: H,
    pub(super) holders: Vec<(HolderId, S)>,
}

/// What the registry needs of a handle to a device.
pub(super) trait Handle: Clone {
    /// Both handles are to the same device.
    fn same(&self, other: &Self) -> bool;
    /// The driver removed or reset it.
    fn removed(&self) -> bool;
    /// Why it was removed (an HRESULT; 0 when unknown).
    fn removed_reason(&self) -> i32 {
        0
    }
}

/// The devices that mirrors hold now, by adapter, and the adapters a device is being made for.
pub(super) struct Registry<H, S> {
    pub(super) lent: Vec<Lent<H, S>>,
    /// A mirror is making the device of this adapter ([`Registry::claim`]): the ones that start with it wait for it.
    pub(super) making: Vec<AdapterKey>,
    next_holder: HolderId,
}

impl<H: Handle, S: Notify> Registry<H, S> {
    pub(super) const fn new() -> Self {
        Self {
            lent: Vec::new(),
            making: Vec::new(),
            next_holder: 1,
        }
    }

    fn new_holder(&mut self) -> HolderId {
        let id = self.next_holder;
        self.next_holder += 1;
        id
    }

    /// The live device of `key`, with one more holder (told by `sink` when the device is removed); `None` when there is
    /// none, or only a removed one.
    pub(super) fn lend(&mut self, key: AdapterKey, sink: &S) -> Option<(H, HolderId)> {
        let at = self
            .lent
            .iter()
            .position(|l| l.key == key && !l.device.removed())?;
        let id = self.new_holder();
        let lent = &mut self.lent[at];
        lent.holders.push((id, sink.clone()));
        Some((lent.device.clone(), id))
    }

    /// `device`, just made or taken from the pool, has its first holder.
    pub(super) fn adopt(&mut self, key: AdapterKey, device: &H, sink: S) -> HolderId {
        let id = self.new_holder();
        self.lent.push(Lent {
            key,
            device: device.clone(),
            holders: vec![(id, sink)],
        });
        id
    }

    /// The holder `holder` lets go of `device`. The registry's handle to it when it was the last one (the caller parks
    /// or releases it, outside the lock: dropping the handle ends the watch of the device), a handle of the caller's when
    /// the device is not registered. `None` while other holders remain.
    pub(super) fn give_back(&mut self, device: &H, holder: HolderId) -> Option<H> {
        let Some(at) = self.lent.iter().position(|l| l.device.same(device)) else {
            return Some(device.clone());
        };
        let holders = &mut self.lent[at].holders;
        holders.retain(|(id, _)| *id != holder);
        if !holders.is_empty() {
            return None;
        }
        Some(self.lent.swap_remove(at).device)
    }

    /// The holders of the device `is` picks: the ones to tell that it was removed (outside the lock).
    pub(super) fn holders_of(&self, is: impl Fn(&H) -> bool) -> Vec<S> {
        self.lent
            .iter()
            .filter(|l| is(&l.device))
            .flat_map(|l| l.holders.iter().map(|(_, sink)| sink.clone()))
            .collect()
    }

    /// The caller is to make the device of `key`: true unless another is making it already.
    fn claim(&mut self, key: AdapterKey) -> bool {
        if self.making.contains(&key) {
            return false;
        }
        self.making.push(key);
        true
    }

    /// The device of `key` is made (or the attempt failed): the claim ends.
    fn end_claim(&mut self, key: AdapterKey) {
        self.making.retain(|k| *k != key);
    }
}

/// What a start gets of the registry.
pub(super) enum Claimed<H> {
    /// A device that is held already or came from the pool, with the new holder.
    Lent(H, HolderId),
    /// None: the caller makes it, and [`finish_making`]s (or [`abandon_making`]s). `claimed` is whether the make is the
    /// caller's claim; a start that waited out [`MAKE_WAIT`] makes a device of its own and leaves the claim of the start
    /// that is still making the other one alone.
    Make { claimed: bool },
    /// The start was cancelled while it waited: it makes nothing.
    Cancelled,
}

/// How long a start waits for another start that is making the same device before it makes its own.
pub(super) const MAKE_WAIT: Duration = Duration::from_secs(10);

/// How often a start that waits for another one's device looks at its cancel flag. The wait is on the start's worker,
/// only while another start makes the device (the driver takes a fraction of a second), never on the UI thread.
const CANCEL_SLICE: Duration = Duration::from_millis(100);

/// The device of `key` for a new holder: one that is held (every mirror of an adapter shares one), else one `pooled`
/// takes from the pool, else the caller is to make it. Starts that run together find the first one making it and wait
/// for it (`made` is notified when it is done), so they borrow its device instead of each making one: the driver leaks
/// handles for every device that makes a shared texture. The wait ends after `patience` (the caller makes one of its
/// own) and, in slices of [`CANCEL_SLICE`], when `cancelled` says so.
pub(super) fn lend_or_claim<H: Handle, S: Notify>(
    reg: &Mutex<Registry<H, S>>,
    made: &Condvar,
    key: AdapterKey,
    sink: &S,
    mut pooled: impl FnMut() -> Option<H>,
    cancelled: impl Fn() -> bool,
    patience: Duration,
) -> Claimed<H> {
    let give_up = Instant::now() + patience;
    let mut reg_guard = lock(reg);
    loop {
        if let Some((device, id)) = reg_guard.lend(key, sink) {
            return Claimed::Lent(device, id);
        }
        if let Some(device) = pooled() {
            let id = reg_guard.adopt(key, &device, sink.clone());
            return Claimed::Lent(device, id);
        }
        if reg_guard.claim(key) {
            return Claimed::Make { claimed: true };
        }
        let left = give_up.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Claimed::Make { claimed: false };
        }
        if cancelled() {
            return Claimed::Cancelled;
        }
        reg_guard = made
            .wait_timeout(reg_guard, left.min(CANCEL_SLICE))
            .unwrap_or_else(|p| p.into_inner())
            .0;
    }
}

/// The device the caller made for `key` ([`Claimed::Make`]) is shared from now on, and the caller is its first holder;
/// the starts waiting for it go on. The claim ends only when it was the caller's.
///
/// The watch of the device was made before the registration: a removal that fired in between found no holder, so the
/// state of the device is looked at now and the holder told when it is gone.
pub(super) fn finish_making<H: Handle, S: Notify>(
    reg: &Mutex<Registry<H, S>>,
    made: &Condvar,
    key: AdapterKey,
    claimed: bool,
    device: &H,
    sink: S,
) -> HolderId {
    let mut reg = lock(reg);
    let id = reg.adopt(key, device, sink.clone());
    if claimed {
        reg.end_claim(key);
    }
    drop(reg);
    made.notify_all();
    if device.removed() {
        sink.device_removed(device.removed_reason());
    }
    id
}

/// The attempt to make the device of `key` failed: the next start makes it. Another start's claim stays when the failed
/// attempt was not the claim's.
pub(super) fn abandon_making<H: Handle, S: Notify>(
    reg: &Mutex<Registry<H, S>>,
    made: &Condvar,
    key: AdapterKey,
    claimed: bool,
) {
    if claimed {
        lock(reg).end_claim(key);
        made.notify_all();
    }
}
