use super::*;

#[test]
fn disown_empties_the_copy_without_freeing_the_original() {
    // `owner` stands for UIA's VARIANT, `copy` for the shim's shallow by-value copy of it.
    let owner = VARIANT::from("tab title");
    // SAFETY: a bitwise copy that is never dropped, as the shim's copy never is meant to free what UIA owns.
    let copy: VARIANT = unsafe { std::ptr::read(&owner) };
    disown(&copy);
    assert!(copy.is_empty());
    drop(copy); // the shim's drop: must not touch the string
    assert_eq!(bstr_of(&owner), "tab title"); // still intact; `owner` frees it once
}

fn bstr_of(v: &VARIANT) -> String {
    windows::core::BSTR::try_from(v)
        .map(|b| b.to_string())
        .unwrap_or_default()
}
