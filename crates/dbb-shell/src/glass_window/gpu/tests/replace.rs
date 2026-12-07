//! The rule that refuses a replacement device which is D3D12's fallback for a removed device that is still referenced.

use crate::glass_window::gpu::device::{Expect, Listing};
use crate::glass_window::gpu::{waiting_for_holders, warm_deadline_due};

const OLD: i64 = 0x1_0000_2222;
const OTHER: i64 = 0x1_0000_3333;

fn removed_hardware() -> Expect {
    Expect {
        luid: Some(OLD),
        software: false,
        removed: true,
    }
}

const WARP: i64 = 0x1_0000_4444;

fn never() -> Listing {
    panic!("DXGI is not asked");
}

/// DXGI lists the old adapter (hardware) and WARP; the display is on the old adapter.
fn old_listed() -> Listing {
    Listing {
        luids: vec![OLD, WARP],
        hardware: true,
        display: Some(OLD),
    }
}

/// DXGI lists WARP only: the driver did not come back.
fn only_warp() -> Listing {
    Listing {
        luids: vec![WARP],
        hardware: false,
        display: None,
    }
}

#[test]
fn the_same_adapter_is_taken_without_asking_dxgi() {
    assert_eq!(removed_hardware().rejects(Some(OLD), false, never), None);
}

#[test]
fn the_software_adapter_after_a_hardware_one_is_refused_while_hardware_is_listed() {
    let e = removed_hardware();
    // The old adapter is listed.
    assert!(e.rejects(Some(WARP), true, old_listed).is_some());
    // Another hardware adapter is listed, the old one is not.
    let other_only = || Listing {
        luids: vec![OTHER, WARP],
        hardware: true,
        display: Some(OTHER),
    };
    assert!(e.rejects(Some(WARP), true, other_only).is_some());
    // A WARP without a readable LUID is judged the same way.
    assert!(e.rejects(None, true, old_listed).is_some());
    // A display that moved to another adapter is no excuse for software either.
    let moved = Expect {
        removed: false,
        ..e
    };
    assert!(moved.rejects(Some(WARP), true, old_listed).is_some());
}

#[test]
fn the_software_adapter_is_taken_when_dxgi_lists_no_hardware_adapter() {
    // A driver that does not come back (code 43), or a remote session: WARP is all there is.
    let e = removed_hardware();
    assert_eq!(e.rejects(Some(WARP), true, only_warp), None);
    assert_eq!(e.rejects(None, true, only_warp), None);
    // Nothing listed at all (DXGI failed): no reason to refuse either.
    assert_eq!(e.rejects(Some(WARP), true, Listing::default), None);
}

#[test]
fn a_machine_that_only_has_the_software_adapter_may_replace_it_with_the_software_adapter() {
    let e = Expect {
        luid: Some(OLD),
        software: true,
        removed: true,
    };
    assert_eq!(e.rejects(Some(OLD), true, never), None);
}

#[test]
fn another_adapter_is_refused_only_when_dxgi_still_lists_the_old_one() {
    let e = removed_hardware();
    assert!(e.rejects(Some(OTHER), false, old_listed).is_some());
    // The old adapter is gone from DXGI (unplugged, or the driver was replaced): the new one is the way on.
    let gone = || Listing {
        luids: vec![OTHER, WARP],
        hardware: true,
        display: Some(OTHER),
    };
    assert_eq!(e.rejects(Some(OTHER), false, gone), None);
}

#[test]
fn another_adapter_is_taken_when_it_is_the_one_that_drives_the_display_now() {
    let e = removed_hardware();
    // The old adapter is still listed (it came back as a ghost), but the monitors are on the new one.
    let on_new = || Listing {
        luids: vec![OLD, OTHER],
        hardware: true,
        display: Some(OTHER),
    };
    assert_eq!(e.rejects(Some(OTHER), false, on_new), None);
    // Not the display's adapter, and the old one is listed: refused.
    let on_third = || Listing {
        display: Some(0x1_0000_5555),
        ..on_new()
    };
    assert!(e.rejects(Some(OTHER), false, on_third).is_some());
    // The display adapter is unknown: refused too.
    let unknown = || Listing {
        display: None,
        ..on_new()
    };
    assert!(e.rejects(Some(OTHER), false, unknown).is_some());
}

#[test]
fn a_display_that_moved_to_another_adapter_is_not_refused_for_its_luid() {
    let moved = Expect {
        removed: false,
        ..removed_hardware()
    };
    assert_eq!(moved.rejects(Some(OTHER), false, never), None);
}

#[test]
fn an_adapter_whose_luid_cannot_be_read_is_not_judged_by_it() {
    let e = removed_hardware();
    assert_eq!(e.rejects(None, false, never), None);
    let unknown_old = Expect { luid: None, ..e };
    assert_eq!(unknown_old.rejects(Some(OTHER), false, never), None);
}

#[test]
fn nothing_waits_and_no_deadline_is_due_without_a_loss_or_a_warm_up() {
    // Idle slot, no lost device on this thread.
    assert!(!waiting_for_holders());
    assert!(!warm_deadline_due(false));
    assert!(!warm_deadline_due(true));
}
