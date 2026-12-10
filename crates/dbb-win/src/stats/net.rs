//! Network throughput from `GetIfTable2` (`docs/status-items-extra.md` 6.1): the octet counters of the hardware
//! interfaces that are up, summed, and their growth over the wall time. Read only while the network value is wanted.

use std::time::Instant;

use windows::Win32::{
    Foundation::NO_ERROR,
    NetworkManagement::{
        IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2},
        Ndis::IfOperStatusUp,
    },
};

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

/// The summed counters of the interfaces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct NetCounters {
    pub down: u64,
    pub up: u64,
}

/// Sums the rows that are hardware interfaces, not filter interfaces, and up.
pub(super) fn sum(rows: impl IntoIterator<Item = Row>) -> NetCounters {
    rows.into_iter()
        .filter(|r| r.up && r.flags & HARDWARE_INTERFACE != 0 && r.flags & FILTER_INTERFACE == 0)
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

/// The counters now; `None` when the table cannot be read.
pub(super) fn read_counters() -> Option<NetCounters> {
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    // SAFETY: `table` is a valid out pointer; a successful call hands over a table that `FreeMibTable` releases.
    if unsafe { GetIfTable2(&mut table) } != NO_ERROR || table.is_null() {
        return None;
    }
    // SAFETY: the table holds `NumEntries` rows from `Table` on and lives until `FreeMibTable` below.
    let counters = unsafe {
        let rows =
            std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        sum(rows.iter().map(|r| Row {
            flags: r.InterfaceAndOperStatusFlags._bitfield,
            up: r.OperStatus == IfOperStatusUp,
            in_octets: r.InOctets,
            out_octets: r.OutOctets,
        }))
    };
    // SAFETY: releases the table `GetIfTable2` allocated; nothing points into it any more.
    unsafe { FreeMibTable(table.cast()) };
    Some(counters)
}
