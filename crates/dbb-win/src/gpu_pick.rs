//! Which graphics adapter the shell's windows use: the one that drives the monitors.
//!
//! wgpu's `LowPower` request picks the integrated GPU. On a desktop with the iGPU enabled and the monitors on the
//! discrete card that puts the glass on the wrong adapter: every present and every capture then crosses adapters. On a
//! laptop the internal panel hangs on the iGPU, the same rule gives the iGPU, which is also the power-saving one (owner,
//! 2026-12-05), and a laptop whose panel is on the discrete card (a MUX switch) gets that card, which is right too.
//!
//! The rule ([`display_adapter`], pure): the adapter that has the primary monitor, else the one with the most monitors
//! attached, never a software adapter; nothing known: the caller asks for `LowPower` as before. The adapter is found
//! through DXGI (`EnumAdapters1` / `EnumOutputs`, the `HMONITOR` of each output) and mapped to a wgpu adapter by vendor and
//! device id ([`match_wgpu`]; wgpu does not expose the LUID, and two identical cards in one machine pick the first).

use windows::{
    Win32::{
        Foundation::POINT,
        Graphics::{
            Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE},
            Gdi::{MonitorFromPoint, MONITOR_DEFAULTTOPRIMARY},
        },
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
pub fn display_adapter(adapters: &[AdapterOutputs], primary: Option<isize>) -> Option<(usize, Why)> {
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

/// The index in `wgpu_adapters` (`(vendor, device)` of each) of the adapter with these ids, the first one on a tie.
pub fn match_wgpu(wgpu_adapters: &[(u32, u32)], vendor: u32, device: u32) -> Option<usize> {
    wgpu_adapters.iter().position(|&(v, d)| v == vendor && d == device)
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
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(i) }) else { break };
        // SAFETY: a plain call on a live adapter.
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else { continue };
        let mut monitors = Vec::new();
        for j in 0.. {
            // SAFETY: fails with `DXGI_ERROR_NOT_FOUND` past the last output.
            let Ok(output) = (unsafe { adapter.EnumOutputs(j) }) else { break };
            // SAFETY: a plain call on a live output.
            if let Ok(d) = unsafe { output.GetDesc() } {
                if d.AttachedToDesktop.as_bool() {
                    monitors.push(d.Monitor.0 as isize);
                }
            }
        }
        let len = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
        out.push(AdapterOutputs {
            name: String::from_utf16_lossy(&desc.Description[..len]),
            vendor: desc.VendorId,
            device: desc.DeviceId,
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
    if let Some((index, why)) = display_adapter(&dxgi, primary_monitor()) {
        let chosen = &dxgi[index];
        let usable: Vec<wgpu::Adapter> = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::DX12))
            .into_iter()
            .filter(|a| surface.is_none_or(|s| a.is_surface_supported(s)))
            .collect();
        let ids: Vec<(u32, u32)> = usable
            .iter()
            .map(|a| {
                let info = a.get_info();
                (info.vendor, info.device)
            })
            .collect();
        if let Some(i) = match_wgpu(&ids, chosen.vendor, chosen.device) {
            log::info!("graphics adapter: {} ({}; {} adapter(s) seen)", chosen.name, why.describe(), dxgi.len());
            return Ok(usable.into_iter().nth(i).expect("index of a listed adapter"));
        }
        log::warn!("graphics adapter: {} drives the monitors but wgpu has no usable adapter for it; asking for {fallback:?}", chosen.name);
    } else {
        log::info!("graphics adapter: no adapter with a monitor found ({} seen); asking for {fallback:?}", dxgi.len());
    }
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: fallback,
        compatible_surface: surface,
        ..Default::default()
    }))
    .map_err(|e| format!("no adapter: {e}"))?;
    log::info!("graphics adapter: {} ({fallback:?} request)", adapter.get_info().name);
    Ok(adapter)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(name: &str, vendor: u32, device: u32, monitors: &[isize]) -> AdapterOutputs {
        AdapterOutputs { name: name.into(), vendor, device, software: false, monitors: monitors.to_vec() }
    }

    const INTEL: u32 = 0x8086;
    const NVIDIA: u32 = 0x10DE;

    #[test]
    fn a_desktop_with_the_monitors_on_the_discrete_card_gets_the_discrete_card_not_the_igpu() {
        // The iGPU is enabled and listed first, with no monitor; both monitors are on the card.
        let adapters = [adapter("iGPU", INTEL, 1, &[]), adapter("dGPU", NVIDIA, 2, &[10, 11])];
        assert_eq!(display_adapter(&adapters, Some(10)), Some((1, Why::PrimaryMonitor)));
        assert_eq!(display_adapter(&adapters, None), Some((1, Why::MostMonitors)));
    }

    #[test]
    fn a_hybrid_laptop_with_the_panel_on_the_igpu_gets_the_igpu_even_with_an_external_monitor_on_the_card() {
        let adapters = [adapter("iGPU", INTEL, 1, &[10]), adapter("dGPU", NVIDIA, 2, &[11, 12])];
        assert_eq!(display_adapter(&adapters, Some(10)), Some((0, Why::PrimaryMonitor)), "the primary (the panel) decides");
        // Without a known primary monitor the card with more monitors wins.
        assert_eq!(display_adapter(&adapters, None), Some((1, Why::MostMonitors)));
        // A laptop whose card drives nothing: the iGPU.
        let adapters = [adapter("iGPU", INTEL, 1, &[10]), adapter("dGPU", NVIDIA, 2, &[])];
        assert_eq!(display_adapter(&adapters, Some(10)), Some((0, Why::PrimaryMonitor)));
    }

    #[test]
    fn a_primary_monitor_on_no_adapter_falls_back_to_the_most_monitors_and_a_tie_to_the_first() {
        let adapters = [adapter("a", INTEL, 1, &[10]), adapter("b", NVIDIA, 2, &[11])];
        assert_eq!(display_adapter(&adapters, Some(99)), Some((0, Why::MostMonitors)), "tie: the first");
        let adapters = [adapter("a", INTEL, 1, &[10]), adapter("b", NVIDIA, 2, &[11, 12])];
        assert_eq!(display_adapter(&adapters, Some(99)), Some((1, Why::MostMonitors)));
    }

    #[test]
    fn a_software_adapter_is_never_chosen_and_nothing_known_means_no_choice() {
        let mut warp = adapter("WARP", 0x1414, 0x8c, &[10]);
        warp.software = true;
        assert_eq!(display_adapter(&[warp.clone()], Some(10)), None);
        let adapters = [warp, adapter("dGPU", NVIDIA, 2, &[11])];
        assert_eq!(display_adapter(&adapters, Some(10)), Some((1, Why::MostMonitors)));
        assert_eq!(display_adapter(&[], Some(10)), None);
        assert_eq!(display_adapter(&[adapter("idle", INTEL, 1, &[])], None), None, "no monitor anywhere");
    }

    #[test]
    fn a_dxgi_adapter_maps_to_the_wgpu_adapter_with_its_ids() {
        let wgpu_adapters = [(INTEL, 1), (NVIDIA, 2), (NVIDIA, 2)];
        assert_eq!(match_wgpu(&wgpu_adapters, NVIDIA, 2), Some(1), "two identical cards: the first");
        assert_eq!(match_wgpu(&wgpu_adapters, INTEL, 2), None);
        assert_eq!(match_wgpu(&[], INTEL, 1), None);
    }
}
