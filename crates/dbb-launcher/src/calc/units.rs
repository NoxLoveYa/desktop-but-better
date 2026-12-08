//! Local unit answers (§4.4): `<number> <unit> (to|in) <unit>` with fixed factors. No currency (it needs live rates).
//! Unit words are case-insensitive, except the data symbols: they are case-sensitive on the final `B` (`Mb` is a bit
//! unit and gives no answer). `KB`, `MB` … are powers of 1000 and `KiB`, `MiB` … powers of 1024.

use super::{format, lex, Answer};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dim {
    Length,
    Mass,
    Temp,
    Data,
    Time,
}

/// `(accepted words, dimension, factor to the base unit, label shown)`. Bases: metre, gram, byte, second. A
/// temperature has no factor; it converts through kelvin by its label.
type Unit = (&'static [&'static str], Dim, f64, &'static str);

const UNITS: &[Unit] = &[
    (
        &[
            "mm",
            "millimeter",
            "millimeters",
            "millimetre",
            "millimetres",
        ],
        Dim::Length,
        0.001,
        "mm",
    ),
    (
        &[
            "cm",
            "centimeter",
            "centimeters",
            "centimetre",
            "centimetres",
        ],
        Dim::Length,
        0.01,
        "cm",
    ),
    (
        &["m", "meter", "meters", "metre", "metres"],
        Dim::Length,
        1.0,
        "m",
    ),
    (
        &["km", "kilometer", "kilometers", "kilometre", "kilometres"],
        Dim::Length,
        1000.0,
        "km",
    ),
    (&["in", "inch", "inches"], Dim::Length, 0.0254, "in"),
    (&["ft", "foot", "feet"], Dim::Length, 0.3048, "ft"),
    (&["yd", "yard", "yards"], Dim::Length, 0.9144, "yd"),
    (&["mi", "mile", "miles"], Dim::Length, 1609.344, "mi"),
    (&["g", "gram", "grams"], Dim::Mass, 1.0, "g"),
    (&["kg", "kilogram", "kilograms"], Dim::Mass, 1000.0, "kg"),
    (&["oz", "ounce", "ounces"], Dim::Mass, 28.349_523_125, "oz"),
    (
        &["lb", "lbs", "pound", "pounds"],
        Dim::Mass,
        453.592_37,
        "lb",
    ),
    (&["c", "°c", "℃", "celsius"], Dim::Temp, 1.0, "°C"),
    (&["f", "°f", "℉", "fahrenheit"], Dim::Temp, 1.0, "°F"),
    (&["k", "kelvin"], Dim::Temp, 1.0, "K"),
    (&["B", "byte", "bytes"], Dim::Data, 1.0, "B"),
    (&["KB", "kB"], Dim::Data, 1e3, "KB"),
    (&["MB"], Dim::Data, 1e6, "MB"),
    (&["GB"], Dim::Data, 1e9, "GB"),
    (&["TB"], Dim::Data, 1e12, "TB"),
    (&["KiB"], Dim::Data, 1024.0, "KiB"),
    (&["MiB"], Dim::Data, 1_048_576.0, "MiB"),
    (&["GiB"], Dim::Data, 1_073_741_824.0, "GiB"),
    (&["TiB"], Dim::Data, 1_099_511_627_776.0, "TiB"),
    (
        &["s", "sec", "secs", "second", "seconds"],
        Dim::Time,
        1.0,
        "s",
    ),
    (
        &["min", "mins", "minute", "minutes"],
        Dim::Time,
        60.0,
        "min",
    ),
    (&["h", "hr", "hrs", "hour", "hours"], Dim::Time, 3600.0, "h"),
    (&["d", "day", "days"], Dim::Time, 86400.0, "d"),
];

/// The unit for `word`. Data symbols match exactly, because the case of the final `B` tells bits from bytes: `Mb` and
/// `kb` give no unit rather than a wrong one. Every other word, and `byte` or `bytes`, ignores case.
fn find(word: &str) -> Option<&'static Unit> {
    if let Some(unit) = UNITS.iter().find(|u| u.0.contains(&word)) {
        return Some(unit);
    }
    let lower = word.to_lowercase();
    if matches!(lower.as_str(), "byte" | "bytes") {
        return find("B");
    }
    UNITS
        .iter()
        .find(|u| u.1 != Dim::Data && u.0.contains(&lower.as_str()))
}

fn to_kelvin(v: f64, label: &str) -> f64 {
    match label {
        "°C" => v + 273.15,
        "°F" => (v - 32.0) * 5.0 / 9.0 + 273.15,
        _ => v,
    }
}

fn from_kelvin(k: f64, label: &str) -> f64 {
    match label {
        "°C" => k - 273.15,
        "°F" => (k - 273.15) * 9.0 / 5.0 + 32.0,
        _ => k,
    }
}

/// Converts `v` between two units of one dimension; `None` for different dimensions, a temperature below absolute
/// zero or a non-finite result. Returns the value and the two labels.
pub(super) fn convert(v: f64, from: &str, to: &str) -> Option<(f64, &'static str, &'static str)> {
    let (_, dim, f_from, l_from) = *find(from)?;
    let (_, dim_to, f_to, l_to) = *find(to)?;
    if dim != dim_to {
        return None;
    }
    let out = if dim == Dim::Temp {
        let k = to_kelvin(v, l_from);
        if k < -1e-9 {
            return None;
        }
        from_kelvin(k, l_to)
    } else {
        v * f_from / f_to
    };
    out.is_finite().then_some((out, l_from, l_to))
}

/// The answer for `<number> <unit> (to|in) <unit>`, or `None` when the query has another shape. The number may carry a
/// sign and the unit may touch it (`12in to cm`). `text` is the converted number alone, so Enter copies a number.
pub(super) fn answer(query: &str, decimal: char) -> Option<Answer> {
    let chars: Vec<char> = query.chars().collect();
    let sign = usize::from(matches!(chars.first(), Some('-' | '−' | '+')));
    if !chars.get(sign).is_some_and(char::is_ascii_digit) {
        return None;
    }
    let (n, next) = lex::number(&chars, sign, decimal)?;
    let n = if matches!(chars.first(), Some('-' | '−')) {
        -n
    } else {
        n
    };
    let rest: String = chars[next..].iter().collect();
    let [from, connector, to] = rest.split_whitespace().collect::<Vec<_>>()[..] else {
        return None;
    };
    if !matches!(connector.to_lowercase().as_str(), "to" | "in") {
        return None;
    }
    let (value, l_from, l_to) = convert(n, from, to)?;
    let text = format::number(value, decimal);
    let detail = format!("{} {l_from} → {text} {l_to}", format::number(n, decimal));
    Some(Answer {
        value,
        text,
        detail,
    })
}
