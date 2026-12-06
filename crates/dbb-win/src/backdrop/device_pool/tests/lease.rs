use super::*;

/// A real device gets a watch on its removal and ends it cleanly. Skipped without a hardware device.
#[test]
fn a_real_device_has_a_removal_watch_that_ends_with_its_handle() {
    let Ok(d3d) = D3d::new() else {
        eprintln!("no D3D11 hardware device: skipped");
        return;
    };
    let handle = Handle3d::watched(d3d.clone());
    assert!(handle._watch.is_some(), "the device reports its removal");
    assert!(!handle.removed());
    let copy = handle.clone();
    drop(handle);
    drop(copy);
}

/// A lease on a real device of an adapter nobody else uses, or `None` (skipped) without hardware.
fn real_lease(key: AdapterKey) -> Option<Lease> {
    use crate::backdrop::source::{SourceCounters, Wake};
    let Ok(d3d) = D3d::new() else {
        eprintln!("no D3D11 hardware device: skipped");
        return None;
    };
    let removal = Removal::new(Arc::new(SourceCounters::default()), Wake::new(|| {}));
    match take(key, &removal, || false) {
        Taken::Make(making) => Some(making.adopt(d3d, &removal)),
        _ => panic!("an adapter nobody holds is made"),
    }
}

fn parked_of(key: AdapterKey) -> usize {
    lock(&SHARED.state)
        .pool
        .parked
        .iter()
        .filter(|(k, ..)| *k == key)
        .count()
}

fn forget_parked(key: AdapterKey) {
    lock(&SHARED.state).pool.parked.retain(|(k, ..)| *k != key);
}

fn held_of(key: AdapterKey) -> bool {
    lock(&LENT).lent.iter().any(|l| l.key == key)
}

/// A lease that is dropped lets go of the device like one that is handed to `park`: the last holder parks it, once.
#[test]
fn a_lease_that_is_dropped_parks_the_device() {
    const KEY: AdapterKey = (0x7e57_0001, 0);
    let Some(lease) = real_lease(KEY) else {
        return;
    };
    assert!(held_of(KEY));
    drop(lease);
    assert!(!held_of(KEY), "the holder let go");
    assert_eq!(parked_of(KEY), 1, "the last holder parked the device");
    forget_parked(KEY);
}

#[test]
fn a_lease_that_was_parked_is_not_given_back_again_when_it_is_dropped() {
    const KEY: AdapterKey = (0x7e57_0002, 0);
    let Some(lease) = real_lease(KEY) else {
        return;
    };
    park(lease);
    assert!(!held_of(KEY));
    assert_eq!(parked_of(KEY), 1, "parked once, not twice");
    forget_parked(KEY);
}
