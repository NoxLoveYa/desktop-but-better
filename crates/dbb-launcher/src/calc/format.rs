//! Number formatting for answers (§4.4): up to 12 significant digits, trailing zeros dropped, the user's decimal
//! separator, no thousands separator. Magnitudes from 1e-6 up to 1e12 (exclusive) are written out; others use `1.5e-7`.

const SIGNIFICANT: usize = 12;
const POSITIONAL_MIN_EXP: i32 = -6;
const POSITIONAL_MAX_EXP: i32 = SIGNIFICANT as i32 - 1;

/// `v` must be finite (every caller checks that).
pub(super) fn number(v: f64, decimal: char) -> String {
    debug_assert!(v.is_finite());
    let sci = format!("{:.*e}", SIGNIFICANT - 1, v.abs());
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let digits = digits.trim_end_matches('0');
    if digits.is_empty() {
        return "0".into();
    }
    let sign = if v < 0.0 { "-" } else { "" };
    if !(POSITIONAL_MIN_EXP..=POSITIONAL_MAX_EXP).contains(&exp) {
        let (first, rest) = digits.split_at(1);
        let point = if rest.is_empty() {
            String::new()
        } else {
            format!("{decimal}{rest}")
        };
        return format!("{sign}{first}{point}e{exp}");
    }
    if exp < 0 {
        let zeros = "0".repeat((-exp - 1) as usize);
        return format!("{sign}0{decimal}{zeros}{digits}");
    }
    let int_len = exp as usize + 1;
    if digits.len() <= int_len {
        format!("{sign}{digits}{}", "0".repeat(int_len - digits.len()))
    } else {
        let (int, frac) = digits.split_at(int_len);
        format!("{sign}{int}{decimal}{frac}")
    }
}
