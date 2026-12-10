//! Ranked entries into the sections of the results list (§4.1, §8).

use crate::catalog::{Doc, Entry, Kind};
use crate::rank::TOP_HIT_MIN;
use crate::view::{Row, Section};

/// Rows per section (§4.1); the Settings section holds Settings pages and Control Panel items together,
/// the Places section the system places and the user's folders (neither apps nor settings; they take no app slots).
pub const MAX_APPS: usize = 6;
pub const MAX_SETTINGS: usize = 4;
pub const MAX_PLACES: usize = 3;
pub const MAX_ACTIONS: usize = 3;
pub const MAX_FILES: usize = 6;

fn section_of(kind: Kind) -> Option<Section> {
    match kind {
        Kind::App => Some(Section::Apps),
        Kind::Setting | Kind::ControlPanel => Some(Section::Settings),
        Kind::Place => Some(Section::Places),
        Kind::Action => Some(Section::Actions),
        Kind::Window => Some(Section::Windows),
        Kind::Recent | Kind::File | Kind::Calc | Kind::Command | Kind::Process | Kind::Web => None,
    }
}

fn cap(section: Section) -> usize {
    match section {
        Section::Apps => MAX_APPS,
        Section::Settings => MAX_SETTINGS,
        Section::Places => MAX_PLACES,
        Section::Actions => MAX_ACTIONS,
        Section::Files => MAX_FILES,
        _ => usize::MAX,
    }
}

fn entry_row(entry: &Entry, section: Section) -> Row {
    // Apps, Control Panel items and places have an icon of their own; Settings pages and actions get the kind's glyph.
    let icon = matches!(entry.kind, Kind::App | Kind::ControlPanel | Kind::Place)
        .then(|| entry.launch.clone());
    Row {
        section,
        key: entry.key.clone(),
        kind: entry.kind,
        title: entry.name.clone(),
        detail: entry.detail.clone(),
        icon,
        armed: false,
    }
}

fn file_row(doc: &Doc) -> Row {
    Row {
        section: Section::Files,
        key: format!("file:{}", doc.path),
        kind: Kind::File,
        title: doc.name.clone(),
        detail: doc.folder.clone(),
        icon: Some(crate::intent::Target::Path(doc.path.clone())),
        armed: false,
    }
}

/// Builds the rows in display order: the calculator row, the top hit, then Apps, Places, Settings, Actions and Files.
///
/// `ranked` is `rank::rank`'s output (best first). The top hit is the best item when its score is at least 500; it
/// shows once, as the first row of the `TopHit` section, and counts against its own section's cap. `files` come in
/// order and are capped at six.
pub fn sections(
    ranked: &[(usize, i32)],
    entries: &[Entry],
    calc: Option<Row>,
    files: &[Doc],
) -> Vec<Row> {
    let mut rows: Vec<Row> = calc.into_iter().collect();
    let top = ranked
        .first()
        .filter(|(_, score)| *score >= TOP_HIT_MIN)
        .map(|(i, _)| *i);
    if let Some(i) = top {
        rows.push(entry_row(&entries[i], Section::TopHit));
    }
    for section in [
        Section::Apps,
        Section::Places,
        Section::Settings,
        Section::Actions,
    ] {
        let in_section = ranked
            .iter()
            .map(|(i, _)| *i)
            .filter(|i| section_of(entries[*i].kind) == Some(section))
            .take(cap(section));
        rows.extend(
            in_section
                .filter(|i| Some(*i) != top)
                .map(|i| entry_row(&entries[i], section)),
        );
    }
    rows.extend(files.iter().take(cap(Section::Files)).map(file_row));
    rows
}

#[cfg(test)]
mod tests;
