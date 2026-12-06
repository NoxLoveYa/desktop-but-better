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
mod tests {
    use super::*;

    fn adapter(name: &str, vendor: u32, device: u32, monitors: &[isize]) -> AdapterOutputs {
        AdapterOutputs {
            name: name.into(),
            vendor,
            device,
            luid: i64::from(device),
            software: false,
            monitors: monitors.to_vec(),
        }
    }

    const INTEL: u32 = 0x8086;
    const NVIDIA: u32 = 0x10DE;

    #[test]
    fn a_desktop_with_the_monitors_on_the_discrete_card_gets_the_discrete_card_not_the_igpu() {
        // The iGPU is enabled and listed first, with no monitor; both monitors are on the card.
        let adapters = [
            adapter("iGPU", INTEL, 1, &[]),
            adapter("dGPU", NVIDIA, 2, &[10, 11]),
        ];
        assert_eq!(
            display_adapter(&adapters, Some(10)),
            Some((1, Why::PrimaryMonitor))
        );
        assert_eq!(
            display_adapter(&adapters, None),
            Some((1, Why::MostMonitors))
        );
    }

    #[test]
    fn a_hybrid_laptop_with_the_panel_on_the_igpu_gets_the_igpu_even_with_an_external_monitor_on_the_card(
    ) {
        let adapters = [
            adapter("iGPU", INTEL, 1, &[10]),
            adapter("dGPU", NVIDIA, 2, &[11, 12]),
        ];
        assert_eq!(
            display_adapter(&adapters, Some(10)),
            Some((0, Why::PrimaryMonitor)),
            "the primary (the panel) decides"
        );
        // Without a known primary monitor the card with more monitors wins.
        assert_eq!(
            display_adapter(&adapters, None),
            Some((1, Why::MostMonitors))
        );
        // A laptop whose card drives nothing: the iGPU.
        let adapters = [
            adapter("iGPU", INTEL, 1, &[10]),
            adapter("dGPU", NVIDIA, 2, &[]),
        ];
        assert_eq!(
            display_adapter(&adapters, Some(10)),
            Some((0, Why::PrimaryMonitor))
        );
    }

    #[test]
    fn a_primary_monitor_on_no_adapter_falls_back_to_the_most_monitors_and_a_tie_to_the_first() {
        let adapters = [
            adapter("a", INTEL, 1, &[10]),
            adapter("b", NVIDIA, 2, &[11]),
        ];
        assert_eq!(
            display_adapter(&adapters, Some(99)),
            Some((0, Why::MostMonitors)),
            "tie: the first"
        );
        let adapters = [
            adapter("a", INTEL, 1, &[10]),
            adapter("b", NVIDIA, 2, &[11, 12]),
        ];
        assert_eq!(
            display_adapter(&adapters, Some(99)),
            Some((1, Why::MostMonitors))
        );
    }

    #[test]
    fn a_software_adapter_is_never_chosen_and_nothing_known_means_no_choice() {
        let mut warp = adapter("WARP", 0x1414, 0x8c, &[10]);
        warp.software = true;
        assert_eq!(display_adapter(&[warp.clone()], Some(10)), None);
        let adapters = [warp, adapter("dGPU", NVIDIA, 2, &[11])];
        assert_eq!(
            display_adapter(&adapters, Some(10)),
            Some((1, Why::MostMonitors))
        );
        assert_eq!(display_adapter(&[], Some(10)), None);
        assert_eq!(
            display_adapter(&[adapter("idle", INTEL, 1, &[])], None),
            None,
            "no monitor anywhere"
        );
    }

    fn wgpu_id(luid: Option<i64>, vendor: u32, device: u32) -> WgpuId {
        WgpuId {
            luid,
            vendor,
            device,
        }
    }

    #[test]
    fn two_identical_cards_with_the_monitors_on_the_second_map_to_the_second_wgpu_adapter() {
        // Same vendor and device id; only the LUID differs. The monitors hang on the second card.
        let mut first = adapter("card 1", NVIDIA, 2, &[]);
        first.luid = 100;
        let mut second = adapter("card 2", NVIDIA, 2, &[10, 11]);
        second.luid = 200;
        let adapters = [first, second];
        let (index, _) = display_adapter(&adapters, Some(10)).expect("a pick");
        let wgpu_adapters = [wgpu_id(Some(100), NVIDIA, 2), wgpu_id(Some(200), NVIDIA, 2)];
        assert_eq!(match_wgpu(&wgpu_adapters, &adapters[index]), Some(1));
        // Listed in the other order by wgpu: the LUID still finds it.
        let swapped = [wgpu_id(Some(200), NVIDIA, 2), wgpu_id(Some(100), NVIDIA, 2)];
        assert_eq!(match_wgpu(&swapped, &adapters[index]), Some(0));
    }

    #[test]
    fn a_wgpu_adapter_without_a_readable_luid_is_matched_by_its_ids_and_a_known_other_luid_is_not()
    {
        let chosen = adapter("dGPU", NVIDIA, 2, &[10]);
        let unknown = [
            wgpu_id(None, INTEL, 1),
            wgpu_id(None, NVIDIA, 2),
            wgpu_id(None, NVIDIA, 2),
        ];
        assert_eq!(
            match_wgpu(&unknown, &chosen),
            Some(1),
            "ids, the first on a tie"
        );
        assert_eq!(match_wgpu(&[wgpu_id(None, INTEL, 2)], &chosen), None);
        assert_eq!(match_wgpu(&[], &chosen), None);
        // Another card with the same ids but a known, different LUID is not this one.
        assert_eq!(match_wgpu(&[wgpu_id(Some(999), NVIDIA, 2)], &chosen), None);
        // A LUID match wins over an earlier id-only match.
        assert_eq!(
            match_wgpu(
                &[wgpu_id(None, NVIDIA, 2), wgpu_id(Some(2), NVIDIA, 2)],
                &chosen
            ),
            Some(1)
        );
    }

    #[test]
    fn a_luid_is_one_number_with_the_high_part_above() {
        assert_eq!(
            luid_value(LUID {
                LowPart: 5,
                HighPart: 0
            }),
            5
        );
        assert_eq!(
            luid_value(LUID {
                LowPart: u32::MAX,
                HighPart: 1
            }),
            (1 << 32) | 0xFFFF_FFFF
        );
        assert_ne!(
            luid_value(LUID {
                LowPart: 1,
                HighPart: 0
            }),
            luid_value(LUID {
                LowPart: 1,
                HighPart: 1
            })
        );
        assert!(
            luid_value(LUID {
                LowPart: 1,
                HighPart: -1
            }) < 0,
            "a negative high part stays distinct"
        );
    }

    #[test]
    fn the_device_is_rebuilt_only_when_both_adapters_are_known_and_differ() {
        assert!(should_switch(Some(1), Some(2)));
        assert!(!should_switch(Some(1), Some(1)));
        assert!(
            !should_switch(None, Some(2)),
            "the device's adapter is unknown"
        );
        assert!(
            !should_switch(Some(1), None),
            "no adapter drives the monitors: keep what works"
        );
        assert!(!should_switch(None, None));
    }

    #[test]
    fn the_fallback_prefers_the_igpu_for_low_power_the_card_for_high_performance_and_never_software_first(
    ) {
        use wgpu::{DeviceType::*, PowerPreference as P};
        let types = [DiscreteGpu, Cpu, IntegratedGpu];
        assert_eq!(by_preference(&types, P::LowPower), Some(2));
        assert_eq!(by_preference(&types, P::HighPerformance), Some(0));
        assert_eq!(by_preference(&types, P::None), Some(0));
        assert_eq!(
            by_preference(&[Cpu, DiscreteGpu], P::LowPower),
            Some(1),
            "the discrete card beats software"
        );
        assert_eq!(
            by_preference(&[Cpu], P::LowPower),
            Some(0),
            "software when it is all there is"
        );
        assert_eq!(
            by_preference(&[IntegratedGpu, IntegratedGpu], P::LowPower),
            Some(0),
            "a tie: the first"
        );
        assert_eq!(by_preference(&[], P::LowPower), None);
    }
}
