//! The rule that refuses a replacement device which is D3D12's fallback for a removed device that is still referenced.

use crate::glass_window::gpu::device::Expect;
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

fn never(_: i64) -> bool {
    panic!("DXGI is not asked");
}

#[test]
fn the_same_adapter_is_taken_without_asking_dxgi() {
    assert_eq!(removed_hardware().rejects(Some(OLD), false, never), None);
}

#[test]
fn the_software_adapter_after_a_hardware_one_is_refused() {
    let e = removed_hardware();
    // Whatever LUID WARP has, and whether or not the old adapter is still listed.
    assert!(e.rejects(Some(OTHER), true, |_| false).is_some());
    assert!(e.rejects(None, true, never).is_some());
    // A display that moved to another adapter is no excuse for software either.
    let moved = Expect {
        removed: false,
        ..e
    };
    assert!(moved.rejects(Some(OTHER), true, never).is_some());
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
    assert!(e.rejects(Some(OTHER), false, |old| old == OLD).is_some());
    // The old adapter is gone from DXGI (unplugged, or the driver was replaced): the new one is the way on.
    assert_eq!(e.rejects(Some(OTHER), false, |_| false), None);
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
