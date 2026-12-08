use super::*;

#[test]
fn local_and_unc_paths_are_file_paths() {
    for p in [
        r"C:\Windows\notepad.exe",
        r"d:\x",
        "C:/Users/a/b.txt",
        r"\\server\share\file.docx",
    ] {
        assert!(is_file_path(p), "{p}");
    }
}

#[test]
fn everything_else_is_not_a_file_path() {
    for p in [
        "",
        "notepad.exe",
        r"C:",
        r"C:file.txt",
        "https://example.com/a.exe",
        r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
        r"::{26EE0668-A00A-44D7-9371-BEB064C98683}\0\::{74246BFC-4C96-11D0-ABEF-0020AF6B0B7A}",
        "ms-settings:display",
        r"\\.\pipe\x",
        r"\\?\C:\x",
        r"\\",
        r"\\\x",
        "C:\\a\"b.exe",
        "C:\\a\nb.exe",
    ] {
        assert!(!is_file_path(p), "{p:?}");
    }
}

#[test]
fn a_key_is_named_by_its_kind_only() {
    assert_eq!(kind_of(r"file:C:\secret\plan.docx"), "file");
    assert_eq!(kind_of("app:Contoso.C_abc!App"), "app");
    assert_eq!(kind_of("set:ms-settings:display"), "set");
    assert_eq!(kind_of("cpl:::{A}"), "cpl");
    assert_eq!(kind_of("act:lock"), "act");
    assert_eq!(kind_of(r"C:\secret\plan.docx"), "unknown");
    assert_eq!(kind_of(r"secret:C:\plan.docx"), "unknown");
}

#[test]
fn folder_stem_and_extension() {
    assert_eq!(folder_of(r"C:\a\b\c.docx"), r"C:\a\b");
    assert_eq!(folder_of(r"C:\c.docx"), r"C:\");
    assert_eq!(folder_of("c.docx"), "");
    assert_eq!(stem_of(r"C:\a\notepad.exe").as_deref(), Some("notepad"));
    assert_eq!(stem_of(""), None);
    assert_eq!(extension_of(r"C:\a\b.PDF").as_deref(), Some("pdf"));
    assert_eq!(extension_of(r"C:\a\Makefile"), None);
}
