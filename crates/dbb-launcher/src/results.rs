//! Ranked entries into the sections of the results list (§4.1, §8).

use crate::catalog::{Doc, Entry, Kind, WinItem};
use crate::view::{Row, Section};
use crate::windows::{self, Top};

/// Rows per section (§4.1); the Settings section holds Settings pages and Control Panel items together,
/// the Places section the system places and the user's folders (neither apps nor settings; they take no app slots).
/// The Windows section's cap is `windows::MAX_WINDOWS`.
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

/// The open windows and their ranking (`windows::rank_windows`); the default is "no windows" (window search off).
#[derive(Clone, Copy, Debug, Default)]
pub struct Windows<'a> {
    pub items: &'a [WinItem],
    pub ranked: &'a [(usize, i32)],
}

/// The row of an open window (`win:<hwnd>`).
pub(crate) fn window_row(window: &WinItem, section: Section) -> Row {
    Row {
        section,
        key: windows::key(window.hwnd),
        kind: Kind::Window,
        title: window.title.clone(),
        detail: windows::detail(window),
        icon: window.icon.clone(),
        armed: false,
    }
}

pub(crate) fn entry_row(entry: &Entry, section: Section) -> Row {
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

/// Builds the rows in display order: the calculator row, the top hit, then Apps, Windows, Places, Settings, Actions and
/// Files.
///
/// `ranked` is `rank::rank`'s output (best first). The top hit is the best of the best item and the best window when
/// its score is at least 500, and an app with an open window gives that app's latest window (`windows::top_hit`); it
/// shows once, as the first row of the `TopHit` section, and counts against its own section's cap (a window that
/// stands for its app leaves the app in Apps). The Windows section holds at most four more windows. `files` come in
/// order and are capped at six.
pub fn sections(
    ranked: &[(usize, i32)],
    entries: &[Entry],
    calc: Option<Row>,
    win: Windows<'_>,
    files: &[Doc],
) -> Vec<Row> {
    let mut rows: Vec<Row> = calc.into_iter().collect();
    let top = windows::top_hit(ranked, entries, win.items, win.ranked);
    match top {
        Some(Top::Entry(i)) => rows.push(entry_row(&entries[i], Section::TopHit)),
        Some(Top::Window { index, .. }) => {
            rows.push(window_row(&win.items[index], Section::TopHit));
        }
        None => {}
    }
    let top_entry = match top {
        Some(Top::Entry(i)) => Some(i),
        _ => None,
    };
    for section in [
        Section::Apps,
        Section::Windows,
        Section::Places,
        Section::Settings,
        Section::Actions,
    ] {
        if section == Section::Windows {
            let shown = windows::section(win.ranked, top);
            rows.extend(
                shown
                    .into_iter()
                    .map(|i| window_row(&win.items[i], section)),
            );
            continue;
        }
        let in_section = ranked
            .iter()
            .map(|(i, _)| *i)
            .filter(|i| section_of(entries[*i].kind) == Some(section))
            .take(cap(section));
        rows.extend(
            in_section
                .filter(|i| Some(*i) != top_entry)
                .map(|i| entry_row(&entries[i], section)),
        );
    }
    rows.extend(files.iter().take(cap(Section::Files)).map(file_row));
    rows
}

#[cfg(test)]
mod tests;
