use super::super::format::number;

#[test]
fn twelve_significant_digits() {
    assert_eq!(number(0.1 + 0.2, '.'), "0.3");
    assert_eq!(number(1.0 / 3.0, '.'), "0.333333333333");
    assert_eq!(number(2.0 / 3.0, '.'), "0.666666666667");
    assert_eq!(number(1234.5678, '.'), "1234.5678");
    assert_eq!(number(std::f64::consts::PI * 1000.0, '.'), "3141.59265359");
}

#[test]
fn zero_and_integers() {
    assert_eq!(number(0.0, '.'), "0");
    assert_eq!(number(-0.0, '.'), "0");
    assert_eq!(number(100.0, '.'), "100");
    assert_eq!(number(123_456_789_012.0, '.'), "123456789012");
    assert_eq!(number(1e11, '.'), "100000000000");
}

#[test]
fn scientific_outside_the_written_range() {
    assert_eq!(number(1e12, '.'), "1e12");
    assert_eq!(number(123_456_789_012_345.0, '.'), "1.23456789012e14");
    assert_eq!(number(1e21, '.'), "1e21");
    assert_eq!(number(1e-6, '.'), "0.000001");
    assert_eq!(number(1e-7, '.'), "1e-7");
    assert_eq!(number(1.5e-7, ','), "1,5e-7");
    assert_eq!(
        number(999_999_999_999.5, '.'),
        "1e12",
        "rounding carries into the exponent"
    );
}

#[test]
fn sign_and_separator() {
    assert_eq!(number(-2.5, ','), "-2,5");
    assert_eq!(number(-1234.0, '.'), "-1234");
    assert_eq!(number(-1.5e20, '.'), "-1.5e20");
}
