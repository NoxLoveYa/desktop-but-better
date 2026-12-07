//! Our own forwards, which explorer's hook sees too.
//!
//! The hook reports every tray call explorer receives, and that includes each one the host forwards after applying it. The
//! host remembers the bytes of its recent forwards in a small ring ([`push_forward`] before the send); a report equal to a
//! remembered payload is ours and is dropped, and **consumed** ([`Ring::take_match`]): one forward, one dropped report.
//!
//! The ring, not a stack of the forwards in progress, because a forward can time out while explorer still handles it later:
//! its report then comes after the host stopped waiting, and the app may have made other calls meanwhile (an add that timed
//! out, the app's delete that reached us, the late add reported by explorer: applied as the app's call it would bring the
//! icon back). A forward that was answered is forgotten at once ([`OwnForward::settle`]: explorer's hook reports a call
//! before the sender gets its answer, so a report that has not come will not come); one that was not stays until its report
//! comes, the ring is full or [`MAX_AGE`] has passed.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use dbb_win::tray::payload::MAX_PAYLOAD;
use windows::Win32::Foundation::LPARAM;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;

use super::super::{DW_DATA_TRAY, FORWARD_TIMEOUT_MS};

/// Forwards remembered at most (the host has two in flight, and a timed-out one stays): the oldest is forgotten first.
pub const RING: usize = 8;
/// A forward whose report has not come this long after it was sent is forgotten: explorer did not take it, or its hook did
/// not report it (a spent circuit breaker). Twice the forward's own wait: explorer that does handle a call handles it within
/// that wait or soon after (the host stopped waiting, explorer's thread is merely busy), and one it still has not handled by
/// then is not coming.
pub const MAX_AGE: Duration = Duration::from_millis(2 * FORWARD_TIMEOUT_MS as u64);

struct Entry {
    id: u64,
    bytes: Vec<u8>,
    at: Instant,
}

/// The recent forwards, oldest first.
pub struct Ring {
    entries: VecDeque<Entry>,
    next_id: u64,
}

impl Ring {
    pub const fn new() -> Self {
        Self {
            entries: VecDeque::new(),
            next_id: 1,
        }
    }

    /// Remembers `bytes`, forwarded at `now`; the id [`Ring::settle`] takes. A full ring forgets its oldest entry.
    pub fn push(&mut self, bytes: Vec<u8>, now: Instant) -> u64 {
        self.expire(now);
        while self.entries.len() >= RING {
            self.entries.pop_front();
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.entries.push_back(Entry { id, bytes, at: now });
        id
    }

    /// Whether `bytes`, a call explorer reported at `now`, is one of our forwards: the oldest equal entry is consumed.
    pub fn take_match(&mut self, bytes: &[u8], now: Instant) -> bool {
        self.expire(now);
        match self.entries.iter().position(|e| e.bytes == bytes) {
            Some(i) => {
                self.entries.remove(i);
                true
            }
            None => false,
        }
    }

    /// The forward `id` was answered: its report is behind us. Nothing is left of it (an entry already consumed is gone).
    pub fn settle(&mut self, id: u64) {
        self.entries.retain(|e| e.id != id);
    }

    fn expire(&mut self, now: Instant) {
        self.entries
            .retain(|e| now.saturating_duration_since(e.at) < MAX_AGE);
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

static FORWARDS: Mutex<Ring> = Mutex::new(Ring::new());

fn ring() -> std::sync::MutexGuard<'static, Ring> {
    FORWARDS.lock().unwrap_or_else(|p| p.into_inner())
}

/// [`Ring::take_match`] against the host's ring now.
pub fn reported_is_ours(bytes: &[u8]) -> bool {
    ring().take_match(bytes, Instant::now())
}

/// A forward in the ring; [`OwnForward::settle`] it when the send is over.
pub struct OwnForward {
    id: u64,
}

impl OwnForward {
    /// The send returned: `answered` is whether explorer's answer came (then its report came before it, or never will).
    /// A send that timed out is left in the ring: explorer may still handle the call, and its report comes later.
    pub fn settle(self, answered: bool) {
        if answered {
            ring().settle(self.id);
        }
    }
}

/// Puts the payload of the `WM_COPYDATA` `lp` in the ring, for a forward about to be sent; `None` when it is not a tray call
/// of a size the observer would take.
pub fn push_forward(lp: LPARAM) -> Option<OwnForward> {
    let cds = lp.0 as *const COPYDATASTRUCT;
    if cds.is_null() {
        return None;
    }
    // SAFETY: `lp` is the `COPYDATASTRUCT` of a `WM_COPYDATA` the system gave us, valid until we return; the size is capped
    // before the slice is made and the pointer is checked.
    let bytes = unsafe {
        let c = &*cds;
        let size = c.cbData as usize;
        if c.dwData != DW_DATA_TRAY || size == 0 || size > MAX_PAYLOAD || c.lpData.is_null() {
            return None;
        }
        std::slice::from_raw_parts(c.lpData as *const u8, size).to_vec()
    };
    let id = ring().push(bytes, Instant::now());
    Some(OwnForward { id })
}
