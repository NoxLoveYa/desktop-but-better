use super::*;

#[test]
fn ext_of_gives_the_lower_case_extension_with_its_dot() {
    assert_eq!(ext_of(r"C:\Docs\Report.DOCX").as_deref(), Some(".docx"));
    assert_eq!(ext_of("a/b/c.tar.gz").as_deref(), Some(".gz"));
}

#[test]
fn ext_of_is_none_for_what_has_no_extension() {
    assert_eq!(ext_of(r"C:\Docs\Folder"), None);
    assert_eq!(ext_of(r"C:\Docs\Folder.v2\"), None);
    assert_eq!(ext_of(r"C:\Docs\.hidden"), None);
    assert_eq!(ext_of(r"C:\Docs\name."), None);
    assert_eq!(ext_of(""), None);
}

#[test]
fn ext_of_is_none_for_shell_objects() {
    assert_eq!(
        ext_of("shell:AppsFolder\\Microsoft.Windows.Photos_8wekyb3d8bbwe!App"),
        None
    );
    assert_eq!(ext_of("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"), None);
}

#[test]
fn errors_name_no_path() {
    assert_eq!(
        Error::from(destlist::Error::Version(9)).to_string(),
        "destlist version 9 unknown"
    );
    assert_eq!(Error::File("too big").to_string(), "too big");
}
