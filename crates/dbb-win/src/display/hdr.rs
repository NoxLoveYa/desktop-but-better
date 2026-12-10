//! HDR of a display target (`docs/display-item.md` 5.1): the read and the write, the 24H2 calls first, the older pair as
//! the fallback. Work package WP1.
//!
//! `windows` 0.62 has no `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2` and no `DISPLAYCONFIG_SET_HDR_STATE`, so the four
//! structures live here as `#[repr(C)]` definitions, with a size test. Nothing here caches which call a target needs:
//! each call tries the new one first (a read takes well under a millisecond).

use std::mem::size_of;

use windows::Win32::{
    Devices::Display::{
        DisplayConfigGetDeviceInfo, DisplayConfigSetDeviceInfo, DISPLAYCONFIG_DEVICE_INFO_HEADER,
        DISPLAYCONFIG_DEVICE_INFO_TYPE,
    },
    Foundation::{ERROR_SUCCESS, LUID},
};

use super::topology::Win32Error;
use super::{Hdr, TargetId};

/// `DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO`.
const GET_ADVANCED_COLOR_INFO: DISPLAYCONFIG_DEVICE_INFO_TYPE = DISPLAYCONFIG_DEVICE_INFO_TYPE(9);
/// `DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE`.
const SET_ADVANCED_COLOR_STATE: DISPLAYCONFIG_DEVICE_INFO_TYPE = DISPLAYCONFIG_DEVICE_INFO_TYPE(10);
/// `DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2` (Windows 11 24H2).
const GET_ADVANCED_COLOR_INFO_2: DISPLAYCONFIG_DEVICE_INFO_TYPE =
    DISPLAYCONFIG_DEVICE_INFO_TYPE(15);
/// `DISPLAYCONFIG_DEVICE_INFO_SET_HDR_STATE` (Windows 11 24H2).
const SET_HDR_STATE: DISPLAYCONFIG_DEVICE_INFO_TYPE = DISPLAYCONFIG_DEVICE_INFO_TYPE(16);

/// `DISPLAYCONFIG_ADVANCED_COLOR_MODE_HDR` (`SDR` is 0, `WCG` 1).
const COLOR_MODE_HDR: i32 = 2;

/// `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2`: the header, the bit field, the encoding, the depth and the active mode.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct AdvancedColorInfo2 {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    /// 0 `advancedColorSupported`, 1 `advancedColorActive`, 3 `advancedColorLimitedByPolicy`,
    /// 4 `highDynamicRangeSupported`, 5 `highDynamicRangeUserEnabled`, 6 `wideColorSupported`,
    /// 7 `wideColorUserEnabled`.
    bits: u32,
    color_encoding: i32,
    bits_per_color_channel: u32,
    active_color_mode: i32,
}

/// `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO`: the older read.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct AdvancedColorInfo {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    /// 0 `advancedColorSupported`, 1 `advancedColorEnabled`, 2 `wideColorEnforced`, 3 `advancedColorForceDisabled`.
    bits: u32,
    color_encoding: i32,
    bits_per_color_channel: u32,
}

/// `DISPLAYCONFIG_SET_HDR_STATE` and `DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE`: the header and one bit (`enableHdr`,
/// `enableAdvancedColor`).
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct SetState {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    bits: u32,
}

/// The `LUID` of a target's adapter. `TargetId::adapter` is `(LowPart, HighPart)`.
pub(super) fn luid_of(target: TargetId) -> LUID {
    LUID {
        LowPart: target.adapter.0,
        HighPart: target.adapter.1,
    }
}

/// The key of a target: its adapter's `LUID` and its id.
pub(super) fn target_of(adapter: LUID, id: u32) -> TargetId {
    TargetId {
        adapter: (adapter.LowPart, adapter.HighPart),
        id,
    }
}

fn header<T>(
    kind: DISPLAYCONFIG_DEVICE_INFO_TYPE,
    target: TargetId,
) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: kind,
        size: size_of::<T>() as u32,
        adapterId: luid_of(target),
        id: target.id,
    }
}

/// The state from the 24H2 read: `highDynamicRangeSupported` says whether there is a toggle, a policy limit disables
/// it, `highDynamicRangeUserEnabled` is the toggle and the active mode says whether the display is in HDR now.
pub(super) fn decode_info2(bits: u32, active_mode: i32) -> Hdr {
    let supported = bits & (1 << 4) != 0;
    let limited = bits & (1 << 3) != 0;
    let user_enabled = bits & (1 << 5) != 0;
    if !supported {
        Hdr::Unsupported
    } else if limited {
        Hdr::Limited
    } else if !user_enabled {
        Hdr::Off
    } else {
        Hdr::On {
            active: active_mode == COLOR_MODE_HDR,
        }
    }
}

/// The state from the older read: "supported" and "on" both leave out a display whose colour is only enforced wide
/// (`wideColorEnforced`: the panel is wide gamut, not HDR) [U]; `advancedColorForceDisabled` is a policy limit.
pub(super) fn decode_legacy(bits: u32) -> Hdr {
    let supported = bits & 1 != 0;
    let enabled = bits & (1 << 1) != 0;
    let wide_enforced = bits & (1 << 2) != 0;
    let force_disabled = bits & (1 << 3) != 0;
    if !supported || wide_enforced {
        Hdr::Unsupported
    } else if force_disabled {
        Hdr::Limited
    } else if enabled {
        Hdr::On { active: true }
    } else {
        Hdr::Off
    }
}

/// The 24H2 read, `None` when the system does not know the call for this target.
fn read_info2(target: TargetId) -> Option<Hdr> {
    let mut info = AdvancedColorInfo2 {
        header: header::<AdvancedColorInfo2>(GET_ADVANCED_COLOR_INFO_2, target),
        bits: 0,
        color_encoding: 0,
        bits_per_color_channel: 0,
        active_color_mode: 0,
    };
    // SAFETY: `info` is a live local whose first field is the header with the structure's size, which is what the call
    // reads and fills.
    let rc = unsafe { DisplayConfigGetDeviceInfo(&mut info.header) };
    (rc == ERROR_SUCCESS.0 as i32).then(|| decode_info2(info.bits, info.active_color_mode))
}

/// The older read, `None` when it fails too.
fn read_legacy(target: TargetId) -> Option<Hdr> {
    let mut info = AdvancedColorInfo {
        header: header::<AdvancedColorInfo>(GET_ADVANCED_COLOR_INFO, target),
        bits: 0,
        color_encoding: 0,
        bits_per_color_channel: 0,
    };
    // SAFETY: as in `read_info2`.
    let rc = unsafe { DisplayConfigGetDeviceInfo(&mut info.header) };
    (rc == ERROR_SUCCESS.0 as i32).then(|| decode_legacy(info.bits))
}

/// The HDR state of a target. Type 15 first; a failure means the older pair for this target; a failure of both is
/// `Unsupported` (no toggle).
pub fn hdr_read(target: TargetId) -> Hdr {
    read_info2(target)
        .or_else(|| read_legacy(target))
        .unwrap_or(Hdr::Unsupported)
}

/// Switches HDR of a target on or off. On a build with the 24H2 calls it is `SET_HDR_STATE`; the old advanced-colour
/// switch is used only for a target that does not know them (on 24H2 it no longer separates HDR from automatic colour
/// management, and enabling HDR through it does nothing [U]). Can take a second or two (a mode set on the link): call
/// it from the control worker.
pub fn hdr_write(target: TargetId, on: bool) -> Result<(), Win32Error> {
    let kind = if read_info2(target).is_some() {
        SET_HDR_STATE
    } else {
        SET_ADVANCED_COLOR_STATE
    };
    let packet = SetState {
        header: header::<SetState>(kind, target),
        bits: u32::from(on),
    };
    // SAFETY: `packet` is a live local whose first field is the header with the structure's size.
    let rc = unsafe { DisplayConfigSetDeviceInfo(&packet.header) };
    if rc == ERROR_SUCCESS.0 as i32 {
        Ok(())
    } else {
        log::warn!("display: HDR write (type {}) failed: error {rc}", kind.0);
        Err(Win32Error(rc as u32))
    }
}

#[cfg(test)]
mod tests;
