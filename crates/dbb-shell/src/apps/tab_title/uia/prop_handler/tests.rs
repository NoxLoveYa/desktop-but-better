use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Arc;

use windows::core::{IUnknown, Interface, GUID};
use windows::Win32::Foundation::E_NOINTERFACE;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    IUIAutomationElement, IUIAutomationPropertyChangedEventHandler, UIA_PROPERTY_ID,
};

use super::{new, Object, IID_AGILE_OBJECT};

fn refs(h: &IUIAutomationPropertyChangedEventHandler) -> u32 {
    // SAFETY: `h` was made by `new`: its raw pointer is an `Object`.
    unsafe { &*(h.as_raw() as *const Object) }
        .refs
        .load(Ordering::SeqCst)
}

#[test]
fn the_reference_count_follows_clone_and_drop_and_the_object_is_freed_at_zero() {
    // The closure owns a clone of `witness`: its strong count says whether the object (and the closure) still lives.
    let witness = Arc::new(());
    let held = witness.clone();
    let h = new(Box::new(move |_, _| {
        let _ = &held;
    }));
    assert_eq!(refs(&h), 1);
    assert_eq!(Arc::strong_count(&witness), 2);
    let h2 = h.clone();
    assert_eq!(refs(&h), 2);
    drop(h);
    assert_eq!(refs(&h2), 1);
    assert_eq!(Arc::strong_count(&witness), 2);
    drop(h2);
    assert_eq!(Arc::strong_count(&witness), 1);
}

#[test]
fn query_interface_answers_iunknown_the_handler_and_agile_object_only() {
    let h = new(Box::new(|_, _| {}));
    for iid in [
        IUnknown::IID,
        IUIAutomationPropertyChangedEventHandler::IID,
        IID_AGILE_OBJECT,
    ] {
        let mut out = std::ptr::null_mut();
        // SAFETY: a valid interface pointer and out pointer.
        assert!(unsafe { h.query(&iid, &mut out) }.is_ok(), "{iid:?}");
        assert_eq!(out, h.as_raw());
        // SAFETY: the query added one reference; this adopts and releases it.
        drop(unsafe { IUnknown::from_raw(out) });
    }
    assert_eq!(refs(&h), 1);
    let mut out = std::ptr::null_mut();
    // SAFETY: as above.
    let hr = unsafe { h.query(&IUIAutomationElement::IID, &mut out) };
    assert_eq!(hr, E_NOINTERFACE);
    assert!(out.is_null());
    // SAFETY: as above; a zeroed GUID is no interface of ours.
    assert_eq!(unsafe { h.query(&GUID::zeroed(), &mut out) }, E_NOINTERFACE);
    assert_eq!(refs(&h), 1);
}

#[test]
fn the_event_reaches_the_closure_and_the_variant_is_left_alone() {
    let seen = Arc::new(AtomicI32::new(0));
    let s = seen.clone();
    let h = new(Box::new(move |sender, id| {
        assert!(sender.is_none());
        s.store(id, Ordering::SeqCst);
    }));
    let value = VARIANT::from("tab title");
    // SAFETY: a valid interface pointer; the wrapper passes a bitwise copy of `value`, which the handler must not free.
    unsafe {
        h.HandlePropertyChangedEvent(
            None::<&IUIAutomationElement>,
            UIA_PROPERTY_ID(30005),
            &value,
        )
    }
    .unwrap();
    assert_eq!(seen.load(Ordering::SeqCst), 30005);
    // Still the one string, freed once when `value` drops (a second free would corrupt the heap here).
    assert_eq!(
        windows::core::BSTR::try_from(&value).unwrap().to_string(),
        "tab title"
    );
}
