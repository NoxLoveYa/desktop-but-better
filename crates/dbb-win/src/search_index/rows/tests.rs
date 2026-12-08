use std::ffi::c_void;
use std::mem::ManuallyDrop;

use windows::core::BSTR;
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARENUM, VARIANT, VT_ARRAY, VT_BSTR, VT_BYREF};

use super::{is_folder_word, kind_is_folder};

/// A one-element array of strings.
unsafe fn bstr_array(word: &str) -> *mut SAFEARRAY {
    let psa = SafeArrayCreateVector(VT_BSTR, 0, 1);
    assert!(!psa.is_null());
    let item = BSTR::from(word);
    SafeArrayPutElement(psa, &0, item.as_ptr().cast::<c_void>()).expect("put element");
    psa
}

/// A VARIANT of type `vt` whose array pointer is `psa`. Never cleared: the test destroys the array itself.
unsafe fn array_variant(psa: *mut SAFEARRAY, vt: u16) -> ManuallyDrop<VARIANT> {
    let mut v = VARIANT::default();
    let inner = &mut *v.Anonymous.Anonymous;
    inner.vt = VARENUM(vt);
    inner.Anonymous.parray = psa;
    ManuallyDrop::new(v)
}

#[test]
fn folder_word_ignores_case() {
    assert!(is_folder_word("folder"));
    assert!(is_folder_word("Folder"));
    assert!(!is_folder_word("document"));
    assert!(!is_folder_word("folders"));
}

#[test]
fn kind_reads_a_string_or_an_array_of_strings() {
    // SAFETY: the arrays and variants are made and destroyed here; the test thread is not in a COM apartment but
    // SAFEARRAY and BSTR calls need none.
    unsafe {
        assert!(kind_is_folder(&VARIANT::from(BSTR::from("folder"))));
        assert!(!kind_is_folder(&VARIANT::from(BSTR::from("document"))));
        assert!(!kind_is_folder(&VARIANT::default()));

        let array = VT_ARRAY.0 | VT_BSTR.0;
        let folder = bstr_array("folder");
        assert!(kind_is_folder(&array_variant(folder, array)));
        let document = bstr_array("document");
        assert!(!kind_is_folder(&array_variant(document, array)));
        SafeArrayDestroy(folder).expect("destroy");
        SafeArrayDestroy(document).expect("destroy");
    }
}

#[test]
fn a_by_reference_array_is_never_read_as_an_array_pointer() {
    // SAFETY: as above. The by-reference variant holds the array pointer where a pointer to it belongs (a real one
    // would be read as a wrong address): the function must refuse it without reading the pointer, even though this
    // one would happen to read as a folder.
    unsafe {
        let folder = bstr_array("folder");
        let by_ref = array_variant(folder, VT_ARRAY.0 | VT_BYREF.0 | VT_BSTR.0);
        assert!(!kind_is_folder(&by_ref));
        SafeArrayDestroy(folder).expect("destroy");
    }
}
