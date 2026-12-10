//! The real [`Bus`]: the physical monitors of one `HMONITOR` through the Monitor Configuration API (`dxva2`).
//!
//! Only the low-level calls are used (`docs/display-item.md` 4.1): `GetVCPFeatureAndVCPFeatureReply` and
//! `SetVCPFeature` on VCP 0x10. `GetMonitorBrightness` and `GetMonitorCapabilities` are not, because the latter reads
//! the capabilities string over I²C and takes seconds on some monitors.

use std::ffi::c_void;

use windows::Win32::Devices::Display::{
    DestroyPhysicalMonitors, GetNumberOfPhysicalMonitorsFromHMONITOR,
    GetPhysicalMonitorsFromHMONITOR, GetVCPFeatureAndVCPFeatureReply, SetVCPFeature,
    PHYSICAL_MONITOR,
};
use windows::Win32::Graphics::Gdi::HMONITOR;

use super::worker::Bus;

/// The VCP code of the luminance (brightness) of the backlight.
const LUMINANCE: u8 = 0x10;

/// The physical monitors of one `HMONITOR`. Their handles are released by `Drop`, on every path of the worker.
pub(super) struct Physical {
    monitor: isize,
    list: Vec<PHYSICAL_MONITOR>,
}

impl Physical {
    pub(super) fn new(monitor: isize) -> Self {
        Self {
            monitor,
            list: Vec::new(),
        }
    }
}

impl Bus for Physical {
    fn open(&mut self) -> usize {
        let monitor = HMONITOR(self.monitor as *mut c_void);
        let mut count = 0u32;
        // SAFETY: plain call with an out pointer to a local.
        if let Err(e) = unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(monitor, &mut count) } {
            log::debug!("display ddc: counting the physical monitors: {e}");
            return 0;
        }
        if count == 0 {
            return 0;
        }
        let mut list = vec![PHYSICAL_MONITOR::default(); count as usize];
        // SAFETY: `list` has `count` entries, the number the system just gave.
        if let Err(e) = unsafe { GetPhysicalMonitorsFromHMONITOR(monitor, &mut list) } {
            log::debug!("display ddc: getting the physical monitors: {e}");
            return 0;
        }
        self.list = list;
        self.list.len()
    }

    fn read(&mut self, index: usize) -> Option<(u32, u32)> {
        let handle = self.list.get(index)?.hPhysicalMonitor;
        let (mut current, mut max) = (0u32, 0u32);
        // SAFETY: `handle` is a live physical monitor handle of this struct; the out pointers are locals.
        let ok = unsafe {
            GetVCPFeatureAndVCPFeatureReply(handle, LUMINANCE, None, &mut current, Some(&mut max))
        };
        (ok != 0).then_some((current, max))
    }

    fn write(&mut self, index: usize, raw: u32) -> bool {
        let Some(monitor) = self.list.get(index) else {
            return false;
        };
        // SAFETY: `hPhysicalMonitor` is a live handle of this struct.
        unsafe { SetVCPFeature(monitor.hPhysicalMonitor, LUMINANCE, raw) != 0 }
    }
}

impl Drop for Physical {
    fn drop(&mut self) {
        if self.list.is_empty() {
            return;
        }
        // SAFETY: releases the handles `open` got; the list is not used again.
        if let Err(e) = unsafe { DestroyPhysicalMonitors(&self.list) } {
            log::debug!("display ddc: releasing the physical monitors: {e}");
        }
        self.list.clear();
    }
}
