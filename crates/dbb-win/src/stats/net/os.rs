//! The Windows side of the interface list: `GetIfTable2`, `GetIfEntry2` and the change notification.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::{
    Foundation::{HANDLE, NO_ERROR},
    NetworkManagement::{
        IpHelper::{
            CancelMibChangeNotify2, FreeMibTable, GetIfEntry2, GetIfTable2,
            NotifyIpInterfaceChange, MIB_IF_ROW2, MIB_IF_TABLE2, MIB_IPINTERFACE_ROW,
            MIB_NOTIFICATION_TYPE,
        },
        Ndis::IfOperStatusUp,
    },
    Networking::WinSock::AF_UNSPEC,
};

use super::{Indexed, Interfaces, Row};

/// Set by Windows' notification thread, taken by the worker. One worker runs at a time.
static CHANGED: AtomicBool = AtomicBool::new(false);

/// Runs on a thread of the system pool: only raises the flag.
unsafe extern "system" fn on_change(
    _context: *const c_void,
    _row: *const MIB_IPINTERFACE_ROW,
    _kind: MIB_NOTIFICATION_TYPE,
) {
    CHANGED.store(true, Ordering::Release);
}

fn to_row(r: &MIB_IF_ROW2) -> Row {
    Row {
        flags: r.InterfaceAndOperStatusFlags._bitfield,
        up: r.OperStatus == IfOperStatusUp,
        in_octets: r.InOctets,
        out_octets: r.OutOctets,
    }
}

/// The real interfaces. Registers for interface changes at creation and unregisters on drop; when the registration
/// fails, every read rebuilds the list (the old behaviour, slower but correct).
pub(in crate::stats) struct OsIfs {
    watch: Option<HANDLE>,
}

impl OsIfs {
    pub fn new() -> Self {
        let mut handle = HANDLE::default();
        // SAFETY: `on_change` lives for the whole process and ignores its arguments; `handle` is a valid out pointer.
        let rc = unsafe {
            NotifyIpInterfaceChange(AF_UNSPEC, Some(on_change), None, false, &mut handle)
        };
        let watch = (rc == NO_ERROR).then_some(handle);
        if watch.is_none() {
            log::warn!("stats: NotifyIpInterfaceChange failed ({rc:?}): the network list is rebuilt at every read");
        }
        Self { watch }
    }
}

impl Drop for OsIfs {
    fn drop(&mut self) {
        if let Some(handle) = self.watch {
            // SAFETY: cancels the registration `new` made; the handle is not used again.
            let _ = unsafe { CancelMibChangeNotify2(handle) };
        }
    }
}

impl Interfaces for OsIfs {
    fn table(&mut self) -> Option<Vec<Indexed>> {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        // SAFETY: `table` is a valid out pointer; a successful call hands over a table that `FreeMibTable` releases.
        if unsafe { GetIfTable2(&mut table) } != NO_ERROR || table.is_null() {
            return None;
        }
        // SAFETY: the table holds `NumEntries` rows from `Table` on and lives until `FreeMibTable` below.
        let rows = unsafe {
            let rows =
                std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
            rows.iter()
                .map(|r| Indexed {
                    index: r.InterfaceIndex,
                    row: to_row(r),
                })
                .collect()
        };
        // SAFETY: releases the table `GetIfTable2` allocated; nothing points into it any more.
        unsafe { FreeMibTable(table.cast()) };
        Some(rows)
    }

    fn entry(&mut self, index: u32) -> Option<Row> {
        let mut row = MIB_IF_ROW2 {
            InterfaceIndex: index,
            ..Default::default()
        };
        // SAFETY: `row` is a valid in/out structure with only the index set.
        (unsafe { GetIfEntry2(&mut row) } == NO_ERROR).then(|| to_row(&row))
    }

    fn changed(&mut self) -> bool {
        self.watch.is_none() || CHANGED.swap(false, Ordering::Acquire)
    }
}
