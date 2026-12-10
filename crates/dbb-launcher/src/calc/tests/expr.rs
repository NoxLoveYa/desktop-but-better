use super::{evaluate, text};

#[track_caller]
fn is(q: &str, want: &str) {
    assert_eq!(text(q).as_deref(), Some(want), "query {q:?}");
}

#[track_caller]
fn none(q: &str) {
    assert_eq!(text(q), None, "query {q:?}");
}

#[test]
fn precedence_and_associativity() {
    is("2+3*4", "14");
    is("(2+3)*4", "20");
    is("10-4-3", "3");
    is("8/4/2", "1");
    is("2*3+4*5", "26");
    is("7 mod 3 * 2", "2");
    is("10 mod 4", "2");
    is("-7 mod 3 + 0", "-1");
}

#[test]
fn power_is_right_associative() {
    is("2^3^2", "512");
    is("2^-1", "0.5");
    is("-2^2", "-4");
    is("(-2)^2", "4");
    is("2^0.5*2^0.5", "2");
}

#[test]
fn unary_signs() {
    is("-3+5", "2");
    is("--3+1", "4");
    is("5*-3", "-15");
    is("3-+2", "1");
    is("+3*2", "6");
    is("3 − 1", "2");
}

#[test]
fn percent_is_a_hundredth() {
    is("50%*80", "40");
    is("200*10%", "20");
    is("5+50%", "5.5");
    is("2^50%*2^50%", "2");
    none("5%%");
    none("10 % 3");
}

#[test]
fn functions() {
    is("sqrt(16)+1", "5");
    is("abs(-3.5)*2", "7");
    is("round(2.5)*1", "3");
    is("round(-2.5)*1", "-3");
    is("floor(2.7)+ceil(2.1)", "5");
    is("ln(e)+1", "2");
    is("log(1000)*1", "3");
    is("sin(0)+1", "1");
    is("cos(0)*2", "2");
    is("tan(0)+1", "1");
    is("sin(pi/2)*1", "1");
    is("SQRT(9)*1", "3");
    is("sqrt(sqrt(81))*1", "3");
    none("sqrt 4+1");
    none("sqrt()+1");
    none("foo(2)+1");
}

#[test]
fn constants() {
    is("2*pi", "6.28318530718");
    is("2*π", "6.28318530718");
    is("e^2", "7.38905609893");
    is("2*E", "5.43656365692");
}

#[test]
fn hex_numbers() {
    is("0xFF+1", "256");
    is("0x10*0X10", "256");
    is("0x1e+3", "33");
    is("0xff*(1)", "255");
    none("0xFF");
    none("0xfg+1");
}

#[test]
fn exponent_numbers() {
    is("1e3+1", "1001");
    is("2.5E-2*100", "2.5");
    is("1e+2*1", "100");
    none("2e+1x");
    none("1e3");
    none("2e*3");
}

#[test]
fn times_and_divide_signs() {
    is("3x4", "12");
    is("3 x 4", "12");
    is("3 X 4", "12");
    is("3×4", "12");
    is("12÷4", "3");
    is("2x3x4", "24");
    is("2 x (3+1)", "8");
    none("x+2");
    none("3 x");
    none("2xx3");
}

#[test]
fn trailing_equals_is_ignored() {
    is("1+1=", "2");
    is("1+1 =", "2");
    is("12 in to cm =", "30.48");
    none("1+1==");
    none("1=");
    none("=1+1");
}

#[test]
fn full_width_digits_and_operators() {
    is("１+１", "2");
    is("１２＋３＊（４－１）", "21");
    is("９÷３", "3");
    is("１．５＊２", "3");
    is("１＋１＝", "2");
    is("１２ in to cm", "30.48");
    none("１");
}

#[test]
fn answer_detail_and_value() {
    let a = evaluate("1.5*3", '.').unwrap();
    assert_eq!(a.text, "4.5");
    assert_eq!(a.detail, "= 4.5");
    assert_eq!(a.value, 4.5);
}

#[test]
fn trigger_rule() {
    none("2024");
    none("2.5");
    none("-5");
    none("+5");
    none("1e3");
    none("hello world");
    none("windows 11");
    none("7-zip");
    none("4k");
    none("pi*e");
    none("sqrt(pi)");
    none("");
    none("   ");
    none("+");
    none("(");
    is("(5)", "5");
    is("50%", "0.5");
    is("  2 + 2  ", "4");
}

#[test]
fn errors_give_no_row() {
    none("1/0");
    none("1/(2-2)");
    none("5 mod 0");
    none("sqrt(-1)+1");
    none("ln(0)+1");
    none("ln(-1)*1");
    none("0^-1+1");
    none("(-8)^0.5+1");
    none("1e308*10");
    none("1e999+1");
    none("2+");
    none("(2");
    none("2)");
    none("2 3");
    none("2 ^");
    none("2 +* 3");
    none("2 ; 3");
    none("a=2+3");
}

#[test]
fn the_forced_calculator_answers_a_bare_number() {
    use super::super::evaluate_forced;
    assert_eq!(
        text("2024"),
        None,
        "the automatic calculator leaves it to the search"
    );
    assert_eq!(
        evaluate_forced("2024", '.').map(|a| a.text).as_deref(),
        Some("2024")
    );
    assert_eq!(
        evaluate_forced("-5", '.').map(|a| a.text).as_deref(),
        Some("-5")
    );
    assert_eq!(
        evaluate_forced("2+3", '.').map(|a| a.text).as_deref(),
        Some("5")
    );
    assert_eq!(evaluate_forced("x", '.'), None);
    assert_eq!(evaluate_forced("", '.'), None);
}
