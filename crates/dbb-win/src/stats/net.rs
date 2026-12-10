//! Network throughput (`docs/status-items-extra.md` 6.1): the octet counters of the hardware interfaces that are up,
//! summed, and their growth over the wall time. Read only while the network value is wanted.
//!
//! `GetIfTable2` fills a row for every interface (virtual adapters, filters, tunnels: about 0.7 ms), so it is called
//! only to learn which interfaces are hardware and up; each tick then reads just those with `GetIfEntry2`. The list is
//! rebuilt when Windows reports an interface change (`NotifyIpInterfaceChange`, which covers an interface that comes
//! up or is added) or when a listed interface is gone or no longer up, never on a timer.

use std::time::Instant;

mod os;

pub(super) use self::os::OsIfs;

/// `MIB_IF_ROW2::InterfaceAndOperStatusFlags` bits.
const HARDWARE_INTERFACE: u8 = 1;
const FILTER_INTERFACE: u8 = 1 << 1;

/// What the sum needs from one interface row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub flags: u8,
    pub up: bool,
    pub in_octets: u64,
    pub out_octets: u64,
}

impl Row {
    /// A hardware interface that is not a filter: the kind that is worth reading (up or not).
    fn is_physical(&self) -> bool {
        self.flags & HARDWARE_INTERFACE != 0 && self.flags & FILTER_INTERFACE == 0
    }
}

/// The summed counters of the interfaces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct NetCounters {
    pub down: u64,
    pub up: u64,
}

/// Sums the rows that are hardware interfaces, not filter interfaces, and up.
pub(super) fn sum(rows: impl IntoIterator<Item = Row>) -> NetCounters {
    rows.into_iter()
        .filter(|r| r.up && r.is_physical())
        .fold(NetCounters::default(), |acc, r| NetCounters {
            down: acc.down.wrapping_add(r.in_octets),
            up: acc.up.wrapping_add(r.out_octets),
        })
}

/// The rate over time: the previous sum and the last value, in bytes per second as `(down, up)`.
#[derive(Debug, Default)]
pub(super) struct Net {
    prev: Option<(NetCounters, Instant)>,
    last: Option<(u64, u64)>,
}

impl Net {
    /// The rate since the previous call. `None` for the first call (it only sets the baseline). A counter that went
    /// backwards (an interface left, a driver reset) restarts the baseline and the call returns the last value.
    pub fn step(&mut self, now: NetCounters, at: Instant) -> Option<(u64, u64)> {
        let (before, before_at) = self.prev.replace((now, at))?;
        let seconds = at.saturating_duration_since(before_at).as_secs_f64();
        if now.down >= before.down && now.up >= before.up && seconds > 0.0 {
            let rate = |a: u64, b: u64| ((a - b) as f64 / seconds).round() as u64;
            self.last = Some((rate(now.down, before.down), rate(now.up, before.up)));
        }
        self.last
    }

    /// Forgets the baseline and the last value (sampling paused, or the value no longer wanted).
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

// --- the interface list -----------------------------------------------------------------------------------------------

/// An interface's index and its row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Indexed {
    pub index: u32,
    pub row: Row,
}

/// Where the rows come from (a fake in the tests).
pub(super) trait Interfaces {
    /// Every interface (the expensive read); `None` when the table cannot be read.
    fn table(&mut self) -> Option<Vec<Indexed>>;
    /// One interface; `None` when it is gone or cannot be read.
    fn entry(&mut self, index: u32) -> Option<Row>;
    /// `true` once after Windows reported that an interface was added, removed or changed.
    fn changed(&mut self) -> bool;
}

/// The interfaces worth reading and when the list is rebuilt.
pub(super) struct NetReader<I> {
    pub(super) source: I,
    indexes: Vec<u32>,
    loaded: bool,
    /// A listed interface could not be read: rebuild before the next read.
    stale: bool,
}

impl<I: Interfaces> NetReader<I> {
    pub fn new(source: I) -> Self {
        Self {
            source,
            indexes: Vec::new(),
            loaded: false,
            stale: false,
        }
    }

    /// The indexes the next read goes through.
    #[cfg(test)]
    pub fn indexes(&self) -> &[u32] {
        &self.indexes
    }

    /// Rebuilds the list from the full table when it is due. A table that cannot be read keeps the old list.
    fn refresh(&mut self) {
        let changed = self.source.changed();
        if self.loaded && !self.stale && !changed {
            return;
        }
        if let Some(table) = self.source.table() {
            self.indexes = table
                .iter()
                .filter(|i| i.row.is_physical() && i.row.up)
                .map(|i| i.index)
                .collect();
            self.loaded = true;
            self.stale = false;
        }
    }

    /// The summed counters of the listed interfaces; `None` while no list could be built. An interface that is gone
    /// or no longer up makes the list stale. One that comes up is found through the change notice.
    pub fn read(&mut self) -> Option<NetCounters> {
        self.refresh();
        if !self.loaded {
            return None;
        }
        let mut rows = Vec::with_capacity(self.indexes.len());
        for &index in &self.indexes {
            match self.source.entry(index) {
                Some(row) if row.up => rows.push(row),
                _ => self.stale = true,
            }
        }
        Some(sum(rows))
    }
}
