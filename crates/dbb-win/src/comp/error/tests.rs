use super::*;

#[test]
fn display_names_the_call() {
    let e = CompError::Windows {
        what: "Compositor::new",
        source: windows::core::Error::from(windows::Win32::Foundation::E_FAIL),
    };
    assert!(e.to_string().starts_with("Compositor::new: "));
    assert!(std::error::Error::source(&e).is_some());
    let s = CompError::Surface("no adapter".into());
    assert_eq!(s.to_string(), "visual surface: no adapter");
}
