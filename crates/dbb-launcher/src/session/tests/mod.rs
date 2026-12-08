//! Scenario tests over a fixed catalog. Time is the tests' own clock; the file generation counter is process-wide,
//! so tests read generations from the intents they get and never assume a value.

use std::sync::Arc;

use super::input::*;
use super::*;
use crate::actions;
use crate::catalog::{Entry, Kind};
use crate::fold::fold;
use crate::intent::Target;
use crate::view::View;

mod basics;
mod files;
mod late;
mod menus;
mod power;

pub(super) const T0: u64 = 10_000;

pub(super) fn facts() -> Facts {
    Facts {
        updates_pending: false,
        file_search: true,
        recent: true,
        history: true,
        decimal: '.',
        now_day: 100,
        apps_loaded: true,
    }
}

pub(super) fn entry(
    key: &str,
    kind: Kind,
    name: &str,
    keywords: &[&str],
    launch: Target,
    admin: Option<&str>,
) -> Entry {
    Entry {
        key: key.to_owned(),
        kind,
        name: name.to_owned(),
        // The tests' stand-in for `nls::decompose`: the names are written decomposed where it matters.
        folded: fold(&name.replace('\u{e9}', "e\u{301}")),
        keywords: keywords.iter().map(|k| fold(k)).collect(),
        detail: match kind {
            Kind::Setting => "Settings",
            Kind::ControlPanel => "Control Panel",
            _ => "",
        }
        .to_owned(),
        launch,
        admin_path: admin.map(str::to_owned),
    }
}

pub(super) fn app(key: &str, name: &str, admin: Option<&str>) -> Entry {
    let launch = Target::AppsFolder(format!("id.{key}"));
    entry(key, Kind::App, name, &[], launch, admin)
}

pub(super) fn base_entries() -> Vec<Entry> {
    let mut entries = vec![
        app("app:notepad", "Notepad", Some("C:\\Windows\\notepad.exe")),
        app("app:notepad2", "Notepad 2", None),
        app("app:cafe", "Caf\u{e9}", None),
        entry(
            "set:display",
            Kind::Setting,
            "Display",
            &[],
            Target::Uri("ms-settings:display".to_owned()),
            None,
        ),
        entry(
            "cpl:devmgmt",
            Kind::ControlPanel,
            "Device Manager",
            &["devmgmt"],
            Target::Path("devmgmt.msc".to_owned()),
            None,
        ),
    ];
    entries.extend(actions::entries());
    entries
}

pub(super) fn catalog_of(entries: Vec<Entry>) -> Arc<Catalog> {
    Arc::new(Catalog { entries })
}

pub(super) fn catalog() -> Arc<Catalog> {
    catalog_of(base_entries())
}

pub(super) fn tile(key: &str) -> Tile {
    Tile {
        key: key.to_owned(),
        name: key.to_owned(),
        launch: Target::AppsFolder(format!("id.{key}")),
        admin_path: Some(format!("C:\\{key}.exe")),
    }
}

pub(super) fn doc(path: &str) -> Doc {
    let (folder, name) = path.rsplit_once('\\').unwrap_or(("", path));
    Doc {
        path: path.to_owned(),
        name: name.to_owned(),
        folder: folder.to_owned(),
        type_text: String::new(),
        modified: 0,
        is_folder: false,
    }
}

pub(super) fn session_with(entries: Vec<Entry>, facts: Facts) -> Session {
    Session::new(
        catalog_of(entries),
        Vec::new(),
        Vec::new(),
        "Ada".to_owned(),
        facts,
    )
}

pub(super) fn session() -> Session {
    session_with(base_entries(), facts())
}

/// Types `text` one character at a time at `now`, as the keyboard does.
pub(super) fn type_at(s: &mut Session, text: &str, now: u64) {
    for c in text.chars() {
        let c = c.to_string();
        s.text(&c, &c, now);
    }
}

pub(super) fn type_text(s: &mut Session, text: &str) {
    type_at(s, text, T0);
}

pub(super) fn press(s: &mut Session, vk: u32) -> Outcome {
    s.key(vk, false, false, T0)
}

pub(super) fn press_at(s: &mut Session, vk: u32, now: u64) -> Outcome {
    s.key(vk, false, false, now)
}

pub(super) fn keys(v: &View) -> Vec<&str> {
    v.rows.iter().map(|r| r.key.as_str()).collect()
}

pub(super) fn power_intent(p: Power) -> Intent {
    Intent::Power(p)
}

#[test]
fn a_new_session_shows_the_empty_state() {
    let s = session();
    let v = s.view();
    assert_eq!(v.user, "Ada");
    assert!(v.rows.is_empty() && v.tiles.is_empty());
    assert_eq!(v.focus, Some(Focus::Field));
    assert_eq!(v.hint, Some(crate::view::Hint::NoPins));
    assert!(v.menu.is_none() && !v.files_pending);
}
