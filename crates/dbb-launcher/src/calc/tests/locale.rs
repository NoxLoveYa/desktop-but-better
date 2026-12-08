use super::{evaluate, text, text_comma};

#[test]
fn comma_decimal_reads_and_writes_comma() {
    assert_eq!(text_comma("1,5+2").as_deref(), Some("3,5"));
    assert_eq!(text_comma("0,1+0,2").as_deref(), Some("0,3"));
    assert_eq!(text_comma("1,5e1*2").as_deref(), Some("30"));
    let a = evaluate("1,5*3", ',').unwrap();
    assert_eq!(a.detail, "= 4,5");
    assert_eq!(a.value, 4.5);
}

#[test]
fn comma_is_never_thousands_when_it_is_the_decimal() {
    assert_eq!(text_comma("1,000+1").as_deref(), Some("2"));
    assert_eq!(text_comma("1,000,000+1"), None);
    assert_eq!(text_comma("1.5+1"), None);
}

#[test]
fn point_decimal_accepts_thousands_groups_only() {
    assert_eq!(text("1,000+1").as_deref(), Some("1001"));
    assert_eq!(text("1,000,000*2").as_deref(), Some("2000000"));
    assert_eq!(text("1,000.5+1").as_deref(), Some("1001.5"));
    assert_eq!(text("1,5+2"), None);
    assert_eq!(text("1,00+2"), None);
    assert_eq!(text("1,0000+2"), None);
    assert_eq!(text("12345,678+1"), None);
    assert_eq!(text("12,34,567+1"), None);
}

#[test]
fn a_separator_needs_a_digit_behind_it() {
    assert_eq!(text("5.+1"), None);
    assert_eq!(text(".5+1"), None);
    assert_eq!(text_comma("5,+1"), None);
}
