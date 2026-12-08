use super::*;

#[test]
fn a_failure_never_names_the_path_of_a_file() {
    let document = r"C:\Users\a\Documents\taxes 2026.pdf";
    let error = format!("{document}: the file cannot be found");
    assert_eq!(
        without(error.clone(), Some(document)),
        "<path>: the file cannot be found"
    );
    assert_eq!(without(error.clone(), None), error);
    assert_eq!(without(error.clone(), Some("")), error);
}

#[test]
fn only_an_app_keeps_its_path_in_a_failure_and_a_window_to_wait_for() {
    let by_path = Target::from_path(r"C:\Tools\tool.exe");
    assert_eq!(private_path(&by_path, true), None);
    assert_eq!(
        private_path(&by_path, false).as_deref(),
        Some(r"C:\Tools\tool.exe")
    );
    assert_eq!(noted_ids(&by_path, true), by_path.app_ids());
    assert!(!noted_ids(&by_path, true).is_empty());
    assert!(noted_ids(&by_path, false).is_empty());
    let packaged = Target::from_aumid("Contoso.C_abc!App");
    assert_eq!(private_path(&packaged, false), None);
}
