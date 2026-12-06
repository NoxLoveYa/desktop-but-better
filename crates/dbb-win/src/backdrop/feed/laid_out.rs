//! [`LaidOut`]: the region the tracker has laid the thumbnails out for, which the capture session tags its frames with.

use std::{
    ops::Deref,
    sync::{Arc, Mutex, Weak},
};

use crate::backdrop::{
    capture::{lock, IntervalSwitch},
    geometry::Region,
};

/// The region the thumbnails are laid out for. Reading is a plain `lock()` (it derefs to the mutex); the tracker writes it
/// with [`set`](Self::set), which also makes the capture session deliver at its fast interval at once: a layout change
/// never waits for the slow interval of a quiet spell.
pub struct LaidOut {
    region: Mutex<Region>,
    /// The switch of the session that is tagged with this region, once there is one.
    pace: Mutex<Weak<IntervalSwitch>>,
}

impl LaidOut {
    /// Laid out for `region`.
    pub fn new(region: Region) -> Self {
        Self {
            region: Mutex::new(region),
            pace: Mutex::new(Weak::new()),
        }
    }

    /// The thumbnails are laid out for `region` now; the next frame of the session is not held back.
    pub fn set(&self, region: Region) {
        *lock(&self.region) = region;
        if let Some(switch) = lock(&self.pace).upgrade() {
            switch.kick();
        }
    }

    /// The session that tags its frames with this region: its interval is released by [`set`](Self::set).
    pub(super) fn attach(&self, switch: &Arc<IntervalSwitch>) {
        *lock(&self.pace) = Arc::downgrade(switch);
    }
}

impl Deref for LaidOut {
    type Target = Mutex<Region>;

    fn deref(&self) -> &Mutex<Region> {
        &self.region
    }
}

#[cfg(test)]
mod tests;
