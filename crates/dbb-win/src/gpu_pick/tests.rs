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
fn a_wgpu_adapter_without_a_readable_luid_is_matched_by_its_ids_and_a_known_other_luid_is_not() {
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
