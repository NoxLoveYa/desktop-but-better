//! Tokens for the calculator (§4.4): numbers in the user's decimal separator, operators and words. Nothing here builds
//! anything executable; a token is plain data.

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Tok {
    Num(f64),
    /// One of `+ - * / ^ % ( )`; `×` is folded to `*`, `÷` to `/` and `−` to `-`.
    Op(char),
    /// A run of letters, lower-cased: a constant, a function, `x` (times) or `mod`.
    Word(String),
}

pub(super) fn lex(chars: &[char], decimal: char) -> Option<Vec<Tok>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() {
            let (n, next) = number(chars, i, decimal)?;
            out.push(Tok::Num(n));
            i = next;
        } else if let Some(op) = operator(c) {
            out.push(Tok::Op(op));
            i += 1;
        } else if c.is_alphabetic() {
            let end = i + chars[i..].iter().take_while(|c| c.is_alphabetic()).count();
            out.push(Tok::Word(
                chars[i..end]
                    .iter()
                    .flat_map(|c| c.to_lowercase())
                    .collect(),
            ));
            i = end;
        } else {
            return None;
        }
    }
    Some(out)
}

fn operator(c: char) -> Option<char> {
    match c {
        '+' | '*' | '/' | '^' | '%' | '(' | ')' => Some(c),
        '-' | '−' => Some('-'),
        '×' => Some('*'),
        '÷' => Some('/'),
        _ => None,
    }
}

/// Reads one number that starts with an ASCII digit at `start`; returns its value and the index after it.
///
/// `0x` plus hex digits is a hex integer. Otherwise: digits, an optional fraction after `decimal` (which needs a digit
/// behind it), and an optional exponent (`e`, an optional sign, digits). With `.` as the decimal separator a comma
/// between digit groups of exactly three (`1,000`) is a thousands separator; with any other separator a comma never is.
pub(super) fn number(chars: &[char], start: usize, decimal: char) -> Option<(f64, usize)> {
    let at = |i: usize| chars.get(i).copied();
    if at(start) == Some('0')
        && matches!(at(start + 1), Some('x' | 'X'))
        && at(start + 2).is_some_and(|c| c.is_ascii_hexdigit())
    {
        return hex(chars, start + 2);
    }
    let mut text = String::new();
    let mut i = start;
    let head = digits(chars, &mut i, &mut text);
    if decimal == '.' && head <= 3 {
        while at(i) == Some(',') && group_follows(chars, i + 1) {
            text.extend(&chars[i + 1..i + 4]);
            i += 4;
        }
    }
    if at(i) == Some(decimal) && at(i + 1).is_some_and(|c| c.is_ascii_digit()) {
        text.push('.');
        i += 1;
        digits(chars, &mut i, &mut text);
    }
    if let Some(len) = exponent_len(chars, i) {
        text.extend(&chars[i..i + len]);
        i += len;
    }
    let value: f64 = text.parse().ok()?;
    value.is_finite().then_some((value, i))
}

/// Appends the ASCII digits at `*i` to `text`; returns how many.
fn digits(chars: &[char], i: &mut usize, text: &mut String) -> usize {
    let n = chars[*i..]
        .iter()
        .take_while(|c| c.is_ascii_digit())
        .count();
    text.extend(&chars[*i..*i + n]);
    *i += n;
    n
}

/// Three digits at `from` and no fourth one: a thousands group.
fn group_follows(chars: &[char], from: usize) -> bool {
    let digit = |i: usize| chars.get(i).is_some_and(|c| c.is_ascii_digit());
    digit(from) && digit(from + 1) && digit(from + 2) && !digit(from + 3)
}

/// Length of an exponent (`e`, optional sign, at least one digit) that starts at `i`, or `None`.
fn exponent_len(chars: &[char], i: usize) -> Option<usize> {
    if !matches!(chars.get(i), Some('e' | 'E')) {
        return None;
    }
    let sign = usize::from(matches!(chars.get(i + 1), Some('+' | '-')));
    let n = chars[(i + 1 + sign).min(chars.len())..]
        .iter()
        .take_while(|c| c.is_ascii_digit())
        .count();
    (n > 0).then_some(1 + sign + n)
}

fn hex(chars: &[char], from: usize) -> Option<(f64, usize)> {
    let mut value = 0.0_f64;
    let mut i = from;
    while let Some(d) = chars.get(i).and_then(|c| c.to_digit(16)) {
        value = value * 16.0 + f64::from(d);
        i += 1;
    }
    value.is_finite().then_some((value, i))
}
