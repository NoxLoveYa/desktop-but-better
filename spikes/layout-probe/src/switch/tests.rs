use super::*;

fn args(s: &[&str]) -> Vec<String> {
    s.iter().map(|s| s.to_string()).collect()
}

#[test]
fn parses_the_documented_form() {
    assert_eq!(
        parse(&args(&["--after", "3", "post", "1"])),
        Ok(Args {
            after: 3,
            method: Method::Post,
            index: 1
        })
    );
}

#[test]
fn after_defaults_to_three_and_tsf_is_accepted() {
    assert_eq!(
        parse(&args(&["tsf", "0"])),
        Ok(Args {
            after: 3,
            method: Method::Tsf,
            index: 0
        })
    );
}

#[test]
fn rejects_bad_input() {
    assert!(parse(&args(&[])).is_err());
    assert!(parse(&args(&["fly", "1"])).is_err());
    assert!(parse(&args(&["post", "x"])).is_err());
    assert!(parse(&args(&["--after", "post", "1"])).is_err());
    assert!(parse(&args(&["--after"])).is_err());
}
