//! A hand-written COM object for `IUIAutomationPropertyChangedEventHandler`.
//!
//! `windows` 0.62.2's generated shim (`Win32/UI/Accessibility/mod.rs`, `HandlePropertyChangedEvent`, about line 14138)
//! takes `newvalue` **by value** as an owned `VARIANT` and drops it (`VariantClear`) when the handler returns, but the
//! VARIANT is a shallow copy of UIA's own: the BSTR of a `Name` change is freed twice (heap corruption, exit code
//! 0xC0000374). The only sound fix is another vtable: this one declares the parameter as `ManuallyDrop<VARIANT>`, which
//! has the same ABI as the by-value `VARIANT` (the caller passes a pointer to its copy) and is never dropped, and the
//! handler never reads it. Everything else is a plain COM object: the interface pointer points at the vtable pointer, the
//! reference count is an `AtomicU32`, the box is freed when it reaches 0.

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::ptr::null_mut;
use std::sync::atomic::{fence, AtomicU32, Ordering};

use windows::{
    core::{IUnknown, Interface, GUID, HRESULT},
    Win32::{
        Foundation::{E_NOINTERFACE, E_POINTER, S_OK},
        System::Variant::VARIANT,
        UI::Accessibility::{IUIAutomationElement, IUIAutomationPropertyChangedEventHandler},
    },
};

/// What the handler runs on a UIA thread: the cached sender (`None` when UIA passes none) and the property id.
pub(super) type OnProperty = Box<dyn Fn(Option<&IUIAutomationElement>, i32) + Send + Sync>;

/// `IAgileObject`: the object may be called from any thread of the process (it is `Send + Sync`). The binding's
/// `#[implement]` answers it too, so UIA sees no difference.
const IID_AGILE_OBJECT: GUID = GUID::from_u128(0x94ea2b94_e9cc_49e0_c0ff_ee64ca8f5b90);

/// Layout of `IUIAutomationPropertyChangedEventHandler_Vtbl`, with the VARIANT parameter that is never dropped.
#[repr(C)]
struct Vtbl {
    query_interface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    handle:
        unsafe extern "system" fn(*mut c_void, *mut c_void, i32, ManuallyDrop<VARIANT>) -> HRESULT,
}

static VTBL: Vtbl = Vtbl {
    query_interface,
    add_ref,
    release,
    handle,
};

/// The interface pointer handed to COM points at `vtbl`, the first field.
#[repr(C)]
struct Object {
    vtbl: &'static Vtbl,
    refs: AtomicU32,
    on: OnProperty,
}

/// A new handler with one reference, owned by the returned interface.
pub(super) fn new(on: OnProperty) -> IUIAutomationPropertyChangedEventHandler {
    let object = Box::new(Object {
        vtbl: &VTBL,
        refs: AtomicU32::new(1),
        on,
    });
    // SAFETY: `Object` starts with a pointer to a vtable of the interface's layout; the interface takes over the one
    // reference (released through `release`, which frees the box).
    unsafe { IUIAutomationPropertyChangedEventHandler::from_raw(Box::into_raw(object).cast()) }
}

unsafe extern "system" fn query_interface(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    if iid.is_null() || out.is_null() {
        return E_POINTER;
    }
    // SAFETY: both pointers are valid for the call (COM contract); `this` is one of our objects.
    unsafe {
        let iid = &*iid;
        if *iid == IUnknown::IID
            || *iid == IUIAutomationPropertyChangedEventHandler::IID
            || *iid == IID_AGILE_OBJECT
        {
            add_ref(this);
            *out = this;
            S_OK
        } else {
            *out = null_mut();
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
    // SAFETY: `this` is a live `Object` (the caller holds a reference).
    let object = unsafe { &*(this as *const Object) };
    object.refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn release(this: *mut c_void) -> u32 {
    // SAFETY: `this` is a live `Object` (the caller holds a reference).
    let before = unsafe { &*(this as *const Object) }
        .refs
        .fetch_sub(1, Ordering::Release);
    if before == 1 {
        fence(Ordering::Acquire);
        // SAFETY: that was the last reference: nobody else can reach the box any more.
        drop(unsafe { Box::from_raw(this as *mut Object) });
    }
    before - 1
}

unsafe extern "system" fn handle(
    this: *mut c_void,
    sender: *mut c_void,
    id: i32,
    _new_value: ManuallyDrop<VARIANT>,
) -> HRESULT {
    // SAFETY: `this` is a live `Object`; `sender` is borrowed from UIA for the call (null or an element), never released.
    unsafe {
        let object = &*(this as *const Object);
        (object.on)(IUIAutomationElement::from_raw_borrowed(&sender), id);
    }
    S_OK
}

#[cfg(test)]
mod tests;
