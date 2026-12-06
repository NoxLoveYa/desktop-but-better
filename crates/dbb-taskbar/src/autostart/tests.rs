use super::*;

#[test]
fn the_value_is_the_quoted_exe_path() {
    assert_eq!(
        run_value(Path::new(r"C:\Program Files\dbb\dbb.exe")),
        r#""C:\Program Files\dbb\dbb.exe""#
    );
    assert_eq!(run_value(Path::new(r"D:\x\dbb.exe")), r#""D:\x\dbb.exe""#);
}

#[test]
fn only_on_and_off_are_switches() {
    assert_eq!(parse_switch("on"), Some(true));
    assert_eq!(parse_switch("off"), Some(false));
    for bad in ["", "ON", "true", "1", "yes", "on "] {
        assert_eq!(parse_switch(bad), None, "{bad:?}");
    }
}
