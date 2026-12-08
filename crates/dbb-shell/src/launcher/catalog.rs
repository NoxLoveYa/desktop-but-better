//! The instant search catalog: apps, Settings pages, Control Panel items and actions (`docs/start-launcher.md` 3, 4.1,
//! 4.3, 4.5, 10).
//!
//! Built from the lists the workers delivered, folded once (`nls::decompose`, then `fold::fold`; the Settings index's
//! words on the Settings worker, so a rebuild does not fold them again), and rebuilt only when a source changed. The ranking's uninstaller penalty reads the folded name ("uninstall..."), so no flag is kept
//! here. Settings rows come from the built-in table; the index adds keywords only (`sources::settings`).

use std::collections::HashSet;

use dbb_launcher::actions;
use dbb_launcher::catalog::{Catalog, Entry, Folded, Kind};
use dbb_launcher::fold;
use dbb_launcher::intent::Target;
use dbb_launcher::settings_fallback;
use dbb_win::apps_folder::AppEntry;
use dbb_win::control_panel::{canonical_words, CplItem};
use dbb_win::nls;
use dbb_win::places::Place;

use super::path::{is_file_path, stem_of};
use super::sources::Words;

/// The second text of a Settings row.
const SETTINGS_DETAIL: &str = "Settings";
/// The second text of a Control Panel row.
const CONTROL_PANEL_DETAIL: &str = "Control Panel";

/// The second text of a place that is a folder of the user's.
const FOLDER_DETAIL: &str = "Folder";
/// The second text of the account's home folder, whose title is the account name.
const HOME_DETAIL: &str = "Home folder";
/// The second text of a system place (Recycle Bin, This PC).
const SYSTEM_DETAIL: &str = "System";

/// The lists a catalog is built from.
pub(super) struct Lists<'a> {
    pub apps: &'a [AppEntry],
    pub cpl: &'a [CplItem],
    pub places: &'a [Place],
    /// Extra words of the built-in Settings pages, by `ms-settings:` URI, already folded.
    pub words: &'a Words,
}

/// The folded form of a text, as the ranking wants it: decomposed by Windows, marks dropped, lower-cased.
pub(super) fn fold_text(text: &str) -> Folded {
    fold::fold(&nls::decompose(text))
}

/// The folded words that add something to `name`: not empty, not the name itself, not seen before.
fn distinct(name: &Folded, folded: impl IntoIterator<Item = Folded>) -> Vec<Folded> {
    let mut seen = HashSet::new();
    seen.insert(name.text.clone());
    folded
        .into_iter()
        .filter(|k| !k.text.is_empty() && seen.insert(k.text.clone()))
        .collect()
}

/// [`distinct`] of the words of `words`, folded here.
fn keywords_of<'a>(
    name: &Folded,
    words: impl IntoIterator<Item = &'a str>,
    fold: &dyn Fn(&str) -> Folded,
) -> Vec<Folded> {
    distinct(name, words.into_iter().map(fold))
}

fn app_entry(app: &AppEntry, fold: &dyn Fn(&str) -> Folded) -> Entry {
    let folded = fold(&app.name);
    let stem = app.target.as_deref().and_then(stem_of);
    Entry {
        key: format!("app:{}", app.id),
        kind: Kind::App,
        name: app.name.clone(),
        keywords: keywords_of(&folded, stem.as_deref(), fold),
        folded,
        detail: String::new(),
        // The id is opened only as `shell:AppsFolder\<id>`, whatever it looks like.
        launch: Target::AppsFolder(app.id.clone()),
        admin_path: app.target.clone().filter(|t| is_file_path(t)),
    }
}

fn setting_entry(
    uri: &str,
    name: &str,
    own: &[&str],
    extra: &[Folded],
    fold: &dyn Fn(&str) -> Folded,
) -> Entry {
    let folded = fold(name);
    // The built-in words are few and folded here; the index's words come folded from the Settings worker.
    let words = own.iter().map(|w| fold(w)).chain(extra.iter().cloned());
    Entry {
        key: format!("set:{uri}"),
        kind: Kind::Setting,
        name: name.to_owned(),
        keywords: distinct(&folded, words),
        folded,
        detail: SETTINGS_DETAIL.to_owned(),
        launch: Target::Uri(uri.to_owned()),
        admin_path: None,
    }
}

fn cpl_entry(item: &CplItem, fold: &dyn Fn(&str) -> Folded) -> Entry {
    let folded = fold(&item.name);
    let canonical = item
        .canonical
        .as_deref()
        .map(canonical_words)
        .unwrap_or_default();
    Entry {
        key: format!("cpl:{}", item.id),
        kind: Kind::ControlPanel,
        name: item.name.clone(),
        keywords: keywords_of(&folded, canonical.iter().map(String::as_str), fold),
        folded,
        detail: CONTROL_PANEL_DETAIL.to_owned(),
        launch: Target::Path(item.id.clone()),
        // Never "Run as administrator" or "Open file location" for a Control Panel item.
        admin_path: None,
    }
}

/// A place: its name is the shell's (localized, follows a moved folder), its English name and words are keywords.
fn place_entry(place: &Place, fold: &dyn Fn(&str) -> Folded) -> Entry {
    let folded = fold(&place.name);
    Entry {
        key: format!("place:{}", place.id),
        kind: Kind::Place,
        name: place.name.clone(),
        keywords: keywords_of(&folded, place.words.iter().copied(), fold),
        folded,
        // The home folder's name is the account's ("Obnoxious"): the detail says what it is.
        detail: match (place.system, place.id) {
            (true, _) => SYSTEM_DETAIL,
            (false, "home") => HOME_DETAIL,
            (false, _) => FOLDER_DETAIL,
        }
        .to_owned(),
        launch: Target::Path(place.open.clone()),
        // Never "Run as administrator" or "Open file location" for a place, and it is not pinnable.
        admin_path: None,
    }
}

/// The catalog of `lists`: apps, then the built-in Settings pages, the Control Panel items, the places and the
/// actions, each key once (the first wins). An entry without a name or an id is left out.
pub(super) fn build(lists: &Lists, fold: &dyn Fn(&str) -> Folded) -> Catalog {
    let apps = lists
        .apps
        .iter()
        .filter(|a| !a.id.is_empty() && !a.name.trim().is_empty())
        .map(|a| app_entry(a, fold));
    let settings = settings_fallback::pages().iter().map(|(uri, name, own)| {
        let extra = lists.words.get(uri).map_or(&[][..], Vec::as_slice);
        setting_entry(uri, name, own, extra, fold)
    });
    let panel = lists
        .cpl
        .iter()
        .filter(|c| !c.id.is_empty() && !c.name.trim().is_empty())
        .map(|c| cpl_entry(c, fold));
    let places = lists
        .places
        .iter()
        .filter(|p| !p.open.is_empty() && !p.name.trim().is_empty())
        .map(|p| place_entry(p, fold));
    let mut keys = HashSet::new();
    let entries = apps
        .chain(settings)
        .chain(panel)
        .chain(places)
        .chain(actions::entries())
        .filter(|e| keys.insert(e.key.clone()))
        .collect();
    Catalog { entries }
}

#[cfg(test)]
mod tests;
