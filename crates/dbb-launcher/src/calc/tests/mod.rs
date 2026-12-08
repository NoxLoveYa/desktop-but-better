//! Tests for the calculator (§4.4), one file per topic.

use super::evaluate;

mod expr;
mod format;
mod fuzz;
mod limits;
mod locale;
mod units;

/// The shown text of the answer for `q` with `.` as the decimal separator.
fn text(q: &str) -> Option<String> {
    evaluate(q, '.').map(|a| a.text)
}

/// The shown text with `,` as the decimal separator.
fn text_comma(q: &str) -> Option<String> {
    evaluate(q, ',').map(|a| a.text)
}
