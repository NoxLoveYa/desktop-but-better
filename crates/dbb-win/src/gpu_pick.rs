//! Which graphics adapter the shell's windows use: the one that drives the monitors.
//!
//! wgpu's `LowPower` request picks the integrated GPU. On a desktop with the iGPU enabled and the monitors on the
//! discrete card that puts the glass on the wrong adapter: every present and every capture then crosses adapters. On a
//! laptop the internal panel hangs on the iGPU, the same rule gives the iGPU, which is also the power-saving one (owner,
//! 2026-12-05), and a laptop whose panel is on the discrete card (a MUX switch) gets that card, which is right too.
//!
//! The rule ([`display_adapter`], pure): the adapter that has the primary monitor, else the one with the most monitors
//! attached, never a software adapter; nothing known: the caller asks for `LowPower` as before. The adapter is found
//! through DXGI (`EnumAdapters1` / `EnumOutputs`, the `HMONITOR` of each output) and mapped to a wgpu adapter by LUID
//! ([`match_wgpu`]: the DX12 adapter wgpu wraps is a DXGI adapter, so `GetDesc1` gives the same LUID, which tells two
//! identical cards apart). An adapter whose LUID wgpu cannot read is matched by vendor and device id, the first on a tie.

use windows::Win32::{
    Foundation::{LUID, POINT},
    Graphics::{
        Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE},
        Gdi::{MonitorFromPoint, MONITOR_DEFAULTTOPRIMARY},
    },
};

/// One DXGI adapter and what is attached to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterOutputs {
    /// The adapter's description, for the log.
    pub name: String,
    /// PCI vendor id.
    pub vendor: u32,
    /// PCI device id.
    pub device: u32,
    /// The adapter's LUID (`AdapterLuid`), see [`luid_value`]: tells identical cards apart.
    pub luid: i64,
    /// A software adapter (WARP): never chosen.
    pub software: bool,
    /// The `HMONITOR`s of its outputs that are part of the desktop.
    pub monitors: Vec<isize>,
}

/// Why an adapter was chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// It drives the primary monitor.
    PrimaryMonitor,
    /// It drives the most monitors (the primary one was not found on any adapter).
    MostMonitors,
}

impl Why {
    /// For the log.
    pub fn describe(self) -> &'static str {
        match self {
            Self::PrimaryMonitor => "it drives the primary monitor",
            Self::MostMonitors => "it drives the most monitors",
        }
    }
}

/// The adapter of `adapters` the shell should use, and why: the one with the `primary` monitor, else the first one with
/// the most monitors; `None` when no hardware adapter has a monitor.
pub fn display_adapter(
    adapters: &[AdapterOutputs],
    primary: Option<isize>,
) -> Option<(usize, Why)> {
    let hardware = || adapters.iter().enumerate().filter(|(_, a)| !a.software);
    if let Some(primary) = primary {
        if let Some((i, _)) = hardware().find(|(_, a)| a.monitors.contains(&primary)) {
            return Some((i, Why::PrimaryMonitor));
        }
    }
    // `max_by_key` keeps the last of equals: reverse so the first adapter wins a tie.
    hardware()
        .filter(|(_, a)| !a.monitors.is_empty())
        .rev()
        .max_by_key(|(_, a)| a.monitors.len())
        .map(|(i, _)| (i, Why::MostMonitors))
}

/// What identifies a wgpu adapter: its LUID when it can be read, and its PCI ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WgpuId {
    /// `None` when the adapter is not a DX12 one or its LUID could not be read.
    pub luid: Option<i64>,
    /// PCI vendor id.
    pub vendor: u32,
    /// PCI device id.
    pub device: u32,
}

/// A `LUID` as one number (`HighPart` in the upper half), the form [`AdapterOutputs::luid`] and [`WgpuId::luid`] use.
pub fn luid_value(luid: LUID) -> i64 {
    (i64::from(luid.HighPart) << 32) | i64::from(luid.LowPart)
}

/// The index in `wgpu_adapters` of the adapter `chosen` is: the one with its LUID; else, among those whose LUID is
/// unknown, the first with its vendor and device id. An adapter with a known LUID that differs is another card.
pub fn match_wgpu(wgpu_adapters: &[WgpuId], chosen: &AdapterOutputs) -> Option<usize> {
    wgpu_adapters
        .iter()
        .position(|a| a.luid == Some(chosen.luid))
        .or_else(|| {
            wgpu_adapters.iter().position(|a| {
                a.luid.is_none() && a.vendor == chosen.vendor && a.device == chosen.device
            })
        })
}

/// The LUID of the DXGI adapter behind a wgpu adapter; `None` when it is not a DX12 adapter.
pub fn wgpu_luid(adapter: &wgpu::Adapter) -> Option<i64> {
    // SAFETY: `as_hal` hands out the live hal adapter behind a guard; we only read its description and do not keep the
    // guard.
    let hal = unsafe { adapter.as_hal::<wgpu::hal::api::Dx12>() }?;
    // SAFETY: a plain call on a live adapter.
    let desc = unsafe { hal.raw_adapter().GetDesc1() }.ok()?;
    Some(luid_value(desc.AdapterLuid))
}

/// The LUID of the adapter that drives the monitors now ([`display_adapter`] on what DXGI lists), `None` when none is
/// known. Enumerating adapters can wake a discrete card: call it off the UI thread.
pub fn display_adapter_luid() -> Option<i64> {
    let adapters = dxgi_adapters();
    display_adapter(&adapters, primary_monitor()).map(|(i, _)| adapters[i].luid)
}

/// The shell must build its device again: it is on an adapter and the display now picks another one. Unknown on either
/// side changes nothing.
pub fn should_switch(current: Option<i64>, picked: Option<i64>) -> bool {
    matches!((current, picked), (Some(c), Some(p)) if c != p)
}

/// The index in `types` (the device type of each adapter) of the adapter a `preference` asks for: the preferred kind
/// first, a software adapter last, the first one on a tie.
pub fn by_preference(
    types: &[wgpu::DeviceType],
    preference: wgpu::PowerPreference,
) -> Option<usize> {
    use wgpu::{DeviceType::*, PowerPreference as P};
    let rank = |t: &wgpu::DeviceType| match (preference, t) {
        (_, Cpu) => 3,
        (P::LowPower, IntegratedGpu) | (P::HighPerformance, DiscreteGpu) => 0,
        (P::LowPower, DiscreteGpu) | (P::HighPerformance, IntegratedGpu) => 1,
        (P::None, _) => 0,
        _ => 2,
    };
    types
        .iter()
        .enumerate()
        .min_by_key(|(_, t)| rank(t))
        .map(|(i, _)| i)
}

/// The adapters DXGI lists, with their desktop monitors; empty when DXGI fails.
pub fn dxgi_adapters() -> Vec<AdapterOutputs> {
    // SAFETY: plain factory calls; every interface is a new COM reference released on drop.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for i in 0.. {
        // SAFETY: as above; the call fails with `DXGI_ERROR_NOT_FOUND` past the last adapter.
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(i) }) else {
            break;
        };
        // SAFETY: a plain call on a live adapter.
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        let mut monitors = Vec::new();
        for j in 0.. {
            // SAFETY: fails with `DXGI_ERROR_NOT_FOUND` past the last output.
            let Ok(output) = (unsafe { adapter.EnumOutputs(j) }) else {
                break;
            };
            // SAFETY: a plain call on a live output.
            if let Ok(d) = unsafe { output.GetDesc() } {
                if d.AttachedToDesktop.as_bool() {
                    monitors.push(d.Monitor.0 as isize);
                }
            }
        }
        let len = desc
            .Description
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(desc.Description.len());
        out.push(AdapterOutputs {
            name: String::from_utf16_lossy(&desc.Description[..len]),
            vendor: desc.VendorId,
            device: desc.DeviceId,
            luid: luid_value(desc.AdapterLuid),
            software: desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0,
            monitors,
        });
    }
    out
}

/// The `HMONITOR` of the primary monitor.
fn primary_monitor() -> Option<isize> {
    // SAFETY: a plain call; the origin is on the primary monitor.
    let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    (!monitor.0.is_null()).then_some(monitor.0 as isize)
}

/// A wgpu adapter for the shell's windows: the one that drives the monitors ([`display_adapter`]), else what a
/// `fallback` power preference picks. With a `surface` only an adapter that can present to it is taken. The choice and
/// the reason are logged.
pub fn request_shell_adapter(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'_>>,
    fallback: wgpu::PowerPreference,
) -> Result<wgpu::Adapter, String> {
    let dxgi = dxgi_adapters();
    let mut usable: Vec<wgpu::Adapter> =
        pollster::block_on(instance.enumerate_adapters(wgpu::Backends::DX12))
            .into_iter()
            .filter(|a| surface.is_none_or(|s| a.is_surface_supported(s)))
            .collect();
    if let Some((index, why)) = display_adapter(&dxgi, primary_monitor()) {
        let chosen = &dxgi[index];
        let ids: Vec<WgpuId> = usable
            .iter()
            .map(|a| {
                let info = a.get_info();
                WgpuId {
                    luid: wgpu_luid(a),
                    vendor: info.vendor,
                    device: info.device,
                }
            })
            .collect();
        if let Some(i) = match_wgpu(&ids, chosen) {
            log::info!(
                "graphics adapter: {} ({}; {} adapter(s) seen)",
                chosen.name,
                why.describe(),
                dxgi.len()
            );
            return Ok(usable.swap_remove(i));
        }
        log::warn!("graphics adapter: {} drives the monitors but wgpu has no usable adapter for it; asking for {fallback:?}", chosen.name);
    } else {
        log::info!(
            "graphics adapter: no adapter with a monitor found ({} seen); asking for {fallback:?}",
            dxgi.len()
        );
    }
    let types: Vec<wgpu::DeviceType> = usable.iter().map(|a| a.get_info().device_type).collect();
    let Some(i) = by_preference(&types, fallback) else {
        return Err("no adapter: wgpu lists no usable DX12 adapter".into());
    };
    let adapter = usable.swap_remove(i);
    log::info!(
        "graphics adapter: {} ({fallback:?} preference)",
        adapter.get_info().name
    );
    Ok(adapter)
}

#[cfg(test)]
mod tests;
