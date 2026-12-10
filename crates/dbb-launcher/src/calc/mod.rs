//! The calculator and quick answers: expressions, units, temperatures (§4.4). Pure: no I/O, no clock, no variables, and
//! nothing the parser builds can run. `evaluate` is the one entry point.

mod format;
mod lex;
mod parse;
mod units;

#[cfg(test)]
mod tests;

/// Longest query (in characters) that is evaluated.
const MAX_CHARS: usize = 128;

/// One calculator row's content.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    /// The result as a number: the expression's value, or the converted value of a unit answer.
    pub value: f64,
    /// The result as shown and copied: up to 12 significant digits in the user's decimal separator, without a unit.
    pub text: String,
    /// The second line: `"= 4.5"` for an expression, `"12 in → 30.48 cm"` for a unit answer.
    pub detail: String,
}

/// Answers `query` when it is an arithmetic expression or a unit conversion, else `None` (the query is a search).
///
/// `decimal` is the user's decimal separator (`.` or `,`). With `,` a comma is never a thousands separator; with `.`
/// a comma between groups of exactly three digits (`1,000`) is one. Needs a digit and at least one operator, function
/// or parenthesis (a bare number is a search). Refused: over 128 characters, nesting deeper than 32, division by zero
/// and any step that is not finite. `sin`, `cos` and `tan` take radians; `log` is base 10; `mod` is the remainder of
/// the division, with the sign of the left operand. One trailing `=` is ignored (`1+1=`) and full-width digits and
/// operators are read as ASCII.
pub fn evaluate(query: &str, decimal: char) -> Option<Answer> {
    answer(query, decimal, false)
}

/// The `=` mode (`launcher-extras.md` §3.5): as [`evaluate`], but a number alone is an answer too (`=2024` copies 2024).
pub fn evaluate_forced(query: &str, decimal: char) -> Option<Answer> {
    answer(query, decimal, true)
}

fn answer(query: &str, decimal: char, bare_number: bool) -> Option<Answer> {
    let query = query.trim();
    if query.chars().count() > MAX_CHARS {
        return None;
    }
    let folded: String = query.chars().map(fold_full_width).collect();
    let query = folded.strip_suffix('=').unwrap_or(&folded).trim_end();
    if !query.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    units::answer(query, decimal).or_else(|| expression(query, decimal, bare_number))
}

/// Full-width forms (`１`, `＋`, `（`) to their ASCII twins, so `１+１` is `1+1`.
fn fold_full_width(c: char) -> char {
    match c {
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(u32::from(c) - 0xFEE0).unwrap_or(c),
        _ => c,
    }
}

fn expression(query: &str, decimal: char, bare_number: bool) -> Option<Answer> {
    let chars: Vec<char> = query.chars().collect();
    let toks = lex::lex(&chars, decimal)?;
    if !bare_number && is_bare_number(&toks) {
        return None;
    }
    let value = parse::eval(&toks)?;
    let text = format::number(value, decimal);
    Some(Answer {
        value,
        detail: format!("= {text}"),
        text,
    })
}

/// A number alone, with at most one leading sign: "2024", "-5", "1e3", "0xFF".
fn is_bare_number(toks: &[lex::Tok]) -> bool {
    use lex::Tok::{Num, Op};
    matches!(toks, [Num(_)] | [Op('+' | '-'), Num(_)])
}
