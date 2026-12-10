use super::*;

#[test]
fn the_parsing_name_of_each_kind_of_row() {
    let doc = OpenSpec::Document {
        parsing_name: r"C:\a.txt".into(),
    };
    let folder = OpenSpec::Folder {
        parsing_name: r"C:\dir".into(),
    };
    let task = OpenSpec::Task {
        target: Some(r"C:\app.exe".into()),
        args: None,
        dir: None,
        aumid: None,
    };
    let packaged = OpenSpec::Task {
        target: None,
        args: None,
        dir: None,
        aumid: Some("Pkg!App".into()),
    };
    assert_eq!(doc.parsing_name(), Some(r"C:\a.txt"));
    assert_eq!(folder.parsing_name(), Some(r"C:\dir"));
    assert_eq!(task.parsing_name(), Some(r"C:\app.exe"));
    assert_eq!(packaged.parsing_name(), None);
}

#[test]
fn a_list_without_sections_is_empty() {
    assert!(JumpList::default().is_empty());
}
