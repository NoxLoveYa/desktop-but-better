//! The preview of a pasted preset (`docs/settings-presets.md` 2.10): the change list with the labels and values of the
//! row table, and the notes of the import.

use dbb_config::preset::{self, Change, Imported, Preset};
use dbb_config::Settings;
use serde_json::Value as Json;

use crate::rows::{row_of, Control};

/// The change list scrolls from this many rows on.
pub const SCROLL_AFTER: usize = 12;
/// Most notes shown; the rest are counted ("and N more").
pub const MAX_NOTES: usize = 50;

/// `Page › Card › Label` of the row of `key`, or the dotted key when it has no row. A card without a title is left out.
pub fn label_of(key: &str) -> String {
    let Some(r) = row_of(key) else {
        return key.to_string();
    };
    let mut parts = vec![r.page.title()];
    if !r.card.is_empty() {
        parts.push(r.card);
    }
    parts.push(r.label);
    parts.join(" \u{203a} ")
}

/// A value as the row's control shows it: On or Off, a number with its decimals and unit, the label of a choice. A key
/// without a row shows the plain value.
pub fn value_text(key: &str, v: &Json) -> String {
    let plain = || match v {
        Json::String(s) => s.clone(),
        other => other.to_string(),
    };
    let Some(r) = row_of(key) else {
        return plain();
    };
    match (&r.control, v) {
        (Control::Toggle, Json::Bool(on)) => if *on { "On" } else { "Off" }.to_string(),
        (Control::Slider { decimals, unit, .. }, Json::Number(n)) => n
            .as_f64()
            .map_or_else(plain, |n| format!("{n:.*}{unit}", *decimals)),
        (Control::Choice(opts), Json::String(s)) => opts
            .iter()
            .find(|o| o.name == s)
            .map_or_else(plain, |o| o.label.to_string()),
        (Control::Text { presets }, Json::String(s)) => presets
            .iter()
            .find(|(value, _)| value == s)
            .map_or_else(plain, |(_, label)| (*label).to_string()),
        _ => plain(),
    }
}

/// One line of the change list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeRow {
    pub label: String,
    pub from: String,
    pub to: String,
}

impl ChangeRow {
    fn new(c: &Change) -> Self {
        Self {
            label: label_of(&c.key),
            from: value_text(&c.key, &c.from),
            to: value_text(&c.key, &c.to),
        }
    }
}

/// A pasted preset waiting for the user's choice: Apply, Save as preset or Cancel.
#[derive(Clone, Debug)]
pub struct Preview {
    pub name: String,
    pub preset: Preset,
    pub rows: Vec<ChangeRow>,
    /// The notes of the import, at most [`MAX_NOTES`].
    pub notes: Vec<String>,
    /// Notes beyond [`MAX_NOTES`].
    pub more_notes: usize,
}

impl Preview {
    pub fn new(imported: Imported, current: &Settings) -> Self {
        let Imported {
            name,
            preset,
            notes,
        } = imported;
        let more_notes = notes.len().saturating_sub(MAX_NOTES);
        let mut me = Self {
            name,
            preset,
            rows: Vec::new(),
            notes: notes
                .into_iter()
                .take(MAX_NOTES)
                .map(|n| n.message)
                .collect(),
            more_notes,
        };
        me.refresh(current);
        me
    }

    /// The change list again, for the settings as they are now.
    pub fn refresh(&mut self, current: &Settings) {
        self.rows = preset::diff(current, &self.preset)
            .iter()
            .map(ChangeRow::new)
            .collect();
    }

    /// Apply needs something to change.
    pub fn can_apply(&self) -> bool {
        !self.rows.is_empty()
    }

    /// The card's title.
    pub fn title(&self) -> String {
        format!("Preset from the clipboard: \u{201c}{}\u{201d}", self.name)
    }

    /// The line over the change list.
    pub fn summary(&self) -> String {
        match self.rows.len() {
            0 => "No changes: this is the look you have.".to_string(),
            1 => "1 change".to_string(),
            n => format!("{n} changes"),
        }
    }

    /// The change list needs a scroll area.
    pub fn scrolls(&self) -> bool {
        self.rows.len() > SCROLL_AFTER
    }

    /// The line over the notes.
    pub fn notes_title(&self) -> String {
        format!("Notes ({})", self.notes.len() + self.more_notes)
    }

    /// "and N more" under the notes, when some were cut.
    pub fn more_text(&self) -> Option<String> {
        (self.more_notes > 0).then(|| format!("and {} more", self.more_notes))
    }
}
