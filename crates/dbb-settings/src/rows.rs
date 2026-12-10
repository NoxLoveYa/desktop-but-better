//! The row table: which settings key each control of the window edits, how, and in which card of which page. The window
//! draws from this table and nothing else, so a key cannot have a control that writes the wrong field, and the ranges
//! are the ones of `dbb_config::range` (the shell clamps to the same numbers).
//!
//! Pages without rows (Pinned apps, Advanced, About) are drawn by hand.

use dbb_config::{Choice, FpsRatio, Num, Pin, Settings};

use crate::page::Page;

mod access;
mod table;

pub use access::{get, set};
pub use table::ROWS;

/// What a control reads and writes.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Num(f64),
    /// A choice name (`"magnify"`) or a free text.
    Name(String),
    /// `dock.pinned`.
    Pins(Vec<Pin>),
    /// `motion.fps_ratio`: the ratio of every monitor (no row: the Animation frame rate card draws it).
    Ratios(FpsRatio),
}

/// One option of a choice row. `note` is set while the option cannot be used yet: it is shown greyed with that note.
#[derive(Clone, Copy, Debug)]
pub struct ChoiceOpt {
    pub name: &'static str,
    pub label: &'static str,
    pub note: Option<&'static str>,
}

const fn opt(name: &'static str, label: &'static str) -> ChoiceOpt {
    ChoiceOpt {
        name,
        label,
        note: None,
    }
}

/// The control of a row.
#[derive(Clone, Copy, Debug)]
pub enum Control {
    Toggle,
    Slider {
        num: Num,
        /// Whole numbers (pixel sizes).
        integer: bool,
        /// Shown after the value (`" px"`).
        unit: &'static str,
        decimals: usize,
        /// Words at the two ends of the track.
        ends: Option<(&'static str, &'static str)>,
    },
    Choice(&'static [ChoiceOpt]),
    /// A text with ready-made values (`(value, label)`); a value that is none of them shows as "Custom".
    Text {
        presets: &'static [(&'static str, &'static str)],
    },
}

/// The row is usable only while the choice `key` has the value `name` (`"true"` or `"false"` for a toggle).
#[derive(Clone, Copy, Debug)]
pub struct Gate {
    pub key: &'static str,
    pub name: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub struct Row {
    pub page: Page,
    /// The card (a titled group of rows) on the page.
    pub card: &'static str,
    /// Dotted key of `settings.json` (`dock.icon_px`).
    pub key: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub control: Control,
    pub gate: Option<Gate>,
    /// A second gate: the row is usable while `gate` or this one is open (`gate` is set too).
    pub gate_or: Option<Gate>,
}

const fn row(
    page: Page,
    card: &'static str,
    key: &'static str,
    label: &'static str,
    hint: &'static str,
    control: Control,
) -> Row {
    Row {
        page,
        card,
        key,
        label,
        hint,
        control,
        gate: None,
        gate_or: None,
    }
}

const fn px(num: Num) -> Control {
    Control::Slider {
        num,
        integer: true,
        unit: " px",
        decimals: 0,
        ends: None,
    }
}

/// The row is usable only while the key `key` has the value `name` (`"true"` for a switch that is on).
const fn when(key: &'static str, name: &'static str, r: Row) -> Row {
    Row {
        gate: Some(Gate { key, name }),
        ..r
    }
}

/// The row is usable while either switch is on (`"true"`): `key` or `other`.
const fn when_either(key: &'static str, other: &'static str, r: Row) -> Row {
    Row {
        gate_or: Some(Gate {
            key: other,
            name: "true",
        }),
        ..when(key, "true", r)
    }
}

/// The row is usable only while `dock.label` is on.
const fn when_label(r: Row) -> Row {
    when("dock.label", "true", r)
}

/// The rows of one page, in display order.
pub fn rows_of(page: Page) -> impl Iterator<Item = &'static Row> {
    ROWS.iter().filter(move |r| r.page == page)
}

/// The row of a key.
pub fn row_of(key: &str) -> Option<&'static Row> {
    ROWS.iter().find(|r| r.key == key)
}

/// Rounds and clamps a number to a row's range. NaN gives the default.
pub fn clamp_num(num: &Num, v: f64, integer: bool) -> f64 {
    if v.is_nan() {
        return num.default;
    }
    let v = v.clamp(num.min, num.max);
    if integer {
        v.round()
    } else {
        v
    }
}

/// True while the row's gate (if any) is open in `s`: the first gate, or the second one when the row has two.
pub fn is_enabled(row: &Row, s: &Settings) -> bool {
    let open = |g: Gate| match get(s, g.key) {
        Some(Value::Name(n)) => n == g.name,
        Some(Value::Bool(b)) => g.name == if b { "true" } else { "false" },
        _ => false,
    };
    match row.gate {
        None => true,
        Some(g) => open(g) || row.gate_or.is_some_and(open),
    }
}

fn name<C: Choice>(c: C) -> Value {
    Value::Name(c.name().to_string())
}

/// A number for a key of the row table, clamped and rounded to the row's range.
fn num_of(key: &str, v: &Value) -> Option<f64> {
    let Value::Num(n) = v else { return None };
    match row_of(key)?.control {
        Control::Slider { num, integer, .. } => Some(clamp_num(&num, *n, integer)),
        _ => None,
    }
}

fn choice<C: Choice>(v: &Value) -> Option<C> {
    match v {
        Value::Name(n) => C::from_name(n),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
