use std::collections::HashSet;

use dbb_launcher::rank;
use dbb_launcher::usage::Usage;

use super::*;

fn app(id: &str, name: &str, target: Option<&str>) -> AppEntry {
    AppEntry {
        id: id.into(),
        name: name.into(),
        target: target.map(Into::into),
    }
}

fn item(id: &str, name: &str, canonical: Option<&str>) -> CplItem {
    CplItem {
        id: id.into(),
        name: name.into(),
        canonical: canonical.map(Into::into),
    }
}

/// The catalog of the lists, folded without the system call (the tests' text is plain).
fn built(apps: &[AppEntry], cpl: &[CplItem], words: &Words) -> Catalog {
    build(
        &Lists {
            apps,
            cpl,
            places: &[],
            words,
        },
        &fold::fold,
    )
}

fn find<'a>(c: &'a Catalog, key: &str) -> &'a Entry {
    c.entries
        .iter()
        .find(|e| e.key == key)
        .unwrap_or_else(|| panic!("no entry {key}"))
}

fn has_keyword(e: &Entry, word: &str) -> bool {
    e.keywords.iter().any(|k| k.text == word)
}

#[test]
fn an_app_keeps_its_id_name_launch_and_target() {
    let apps = [app(
        "{1AC14E77}\\Notepad++\\notepad++.exe",
        "Notepad++",
        Some(r"C:\Program Files\Notepad++\notepad++.exe"),
    )];
    let c = built(&apps, &[], &Words::new());
    let e = find(&c, "app:{1AC14E77}\\Notepad++\\notepad++.exe");
    assert_eq!(e.kind, Kind::App);
    assert_eq!(e.name, "Notepad++");
    assert_eq!(e.folded.text, "notepad++");
    assert_eq!(e.detail, "");
    assert_eq!(
        e.launch,
        Target::AppsFolder("{1AC14E77}\\Notepad++\\notepad++.exe".into())
    );
    assert_eq!(
        e.admin_path.as_deref(),
        Some(r"C:\Program Files\Notepad++\notepad++.exe")
    );
}

#[test]
fn the_target_s_file_stem_is_a_keyword_unless_it_is_the_name() {
    let apps = [
        app("a", "Visual Studio Code", Some(r"C:\x\Code.exe")),
        app("b", "Paint", Some(r"C:\x\paint.exe")),
    ];
    let c = built(&apps, &[], &Words::new());
    assert!(has_keyword(find(&c, "app:a"), "code"));
    assert!(find(&c, "app:b").keywords.is_empty());
}

#[test]
fn an_id_that_looks_like_a_path_or_a_url_is_still_opened_through_the_apps_folder() {
    let apps = [
        app(r"C:\x\tool.exe", "Tool", None),
        app("https://example.com/", "Web", None),
    ];
    let c = built(&apps, &[], &Words::new());
    assert_eq!(
        find(&c, r"app:C:\x\tool.exe").launch,
        Target::AppsFolder(r"C:\x\tool.exe".into())
    );
    assert_eq!(
        find(&c, "app:https://example.com/").launch,
        Target::AppsFolder("https://example.com/".into())
    );
}

#[test]
fn only_a_file_path_target_is_offered_for_run_as_administrator() {
    let apps = [
        app("a", "A", Some("https://example.com/a.exe")),
        app("b", "B", None),
        app("c", "C", Some(r"\\server\share\c.exe")),
    ];
    let c = built(&apps, &[], &Words::new());
    assert_eq!(find(&c, "app:a").admin_path, None);
    assert_eq!(find(&c, "app:b").admin_path, None);
    assert_eq!(
        find(&c, "app:c").admin_path.as_deref(),
        Some(r"\\server\share\c.exe")
    );
}

#[test]
fn an_uninstaller_stays_in_the_list() {
    let c = built(&[app("u", "Uninstall Foo", None)], &[], &Words::new());
    assert_eq!(find(&c, "app:u").folded.text, "uninstall foo");
}

#[test]
fn entries_without_an_id_or_a_name_and_repeated_ids_are_left_out() {
    let apps = [
        app("", "No id", None),
        app("x", "  ", None),
        app("dup", "First", None),
        app("dup", "Second", None),
    ];
    let c = built(&apps, &[], &Words::new());
    let apps: Vec<_> = c.entries.iter().filter(|e| e.kind == Kind::App).collect();
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0].name, "First");
}

#[test]
fn every_built_in_settings_page_is_a_row_with_its_uri() {
    let c = built(&[], &[], &Words::new());
    let rows: Vec<_> = c
        .entries
        .iter()
        .filter(|e| e.kind == Kind::Setting)
        .collect();
    assert_eq!(rows.len(), settings_fallback::pages().len());
    assert!(rows.len() >= 40);
    for (uri, name, own) in settings_fallback::pages() {
        let e = find(&c, &format!("set:{uri}"));
        assert_eq!(e.name, *name);
        assert_eq!(e.detail, "Settings");
        assert_eq!(e.launch, Target::Uri((*uri).into()));
        assert_eq!(e.admin_path, None);
        assert!(own
            .iter()
            .all(|w| has_keyword(e, &fold::fold(w).text) || fold::fold(w).text == e.folded.text));
    }
}

#[test]
fn the_index_words_join_the_row_as_keywords_and_never_make_a_row() {
    let mut words = Words::new();
    words.insert(
        "ms-settings:powersleep",
        vec![fold::fold("Charge"), fold::fold("power plan")],
    );
    words.insert("ms-settings:no-such-page", vec![fold::fold("ghost")]);
    let c = built(&[], &[], &words);
    let power = find(&c, "set:ms-settings:powersleep");
    assert!(has_keyword(power, "charge"));
    assert!(has_keyword(power, "power plan"));
    assert!(c
        .entries
        .iter()
        .all(|e| e.key != "set:ms-settings:no-such-page"));
    assert!(c.entries.iter().all(|e| !has_keyword(e, "ghost")));
}

#[test]
fn a_control_panel_item_has_its_kind_detail_keywords_and_never_an_admin_path() {
    let id =
        "::{26EE0668-A00A-44D7-9371-BEB064C98683}\\0\\::{74246BFC-4C96-11D0-ABEF-0020AF6B0B7A}";
    let cpl = [
        item(id, "Device Manager", Some("Microsoft.DeviceManager")),
        item("::{A}", "Mouse", None),
    ];
    let c = built(&[], &cpl, &Words::new());
    let e = find(&c, &format!("cpl:{id}"));
    assert_eq!(e.kind, Kind::ControlPanel);
    assert_eq!(e.detail, "Control Panel");
    assert_eq!(e.launch, Target::Path(id.into()));
    assert_eq!(e.admin_path, None);
    assert!(has_keyword(e, "device"));
    assert!(has_keyword(e, "manager"));
    assert!(find(&c, "cpl:::{A}").keywords.is_empty());
    assert!(c
        .entries
        .iter()
        .filter(|e| e.kind == Kind::ControlPanel)
        .all(|e| e.admin_path.is_none()));
}

#[test]
fn a_settings_page_and_a_control_panel_item_of_one_name_both_show() {
    let cpl = [item("::{D}", "Display", Some("Microsoft.Display"))];
    let c = built(&[], &cpl, &Words::new());
    let displays: Vec<_> = c
        .entries
        .iter()
        .filter(|e| e.folded.text == "display")
        .collect();
    assert_eq!(displays.len(), 2);
    assert!(displays.iter().any(|e| e.kind == Kind::Setting));
    assert!(displays.iter().any(|e| e.kind == Kind::ControlPanel));
}

#[test]
fn the_action_entries_come_with_their_keys() {
    let c = built(&[], &[], &Words::new());
    for key in [
        "act:lock",
        "act:restart",
        "act:update-restart",
        "act:update-shutdown",
    ] {
        let e = find(&c, key);
        assert_eq!(e.kind, Kind::Action);
        assert_eq!(e.admin_path, None);
    }
}

#[test]
fn every_key_is_unique() {
    let apps = [app("a", "A", None), app("b", "B", None)];
    let cpl = [item("::{1}", "One", None), item("::{2}", "Two", None)];
    let c = built(&apps, &cpl, &Words::new());
    let keys: HashSet<_> = c.entries.iter().map(|e| e.key.as_str()).collect();
    assert_eq!(keys.len(), c.entries.len());
}

/// The cost of one rebuild on the UI thread: 3,000 apps and 40 index words for every built-in Settings page, folded with
/// the real fold (the system decomposition). Prints the time (`-- --nocapture`); the bound is far above a debug build.
#[test]
fn a_rebuild_of_three_thousand_entries_stays_cheap() {
    let apps: Vec<AppEntry> = (0..3000)
        .map(|i| {
            app(
                &format!("id{i}"),
                &format!("Application number {i}"),
                Some(&format!(r"C:\x\app{i}.exe")),
            )
        })
        .collect();
    let mut words = Words::new();
    for (uri, _, _) in settings_fallback::pages() {
        words.insert(
            uri,
            (0..40)
                .map(|i| fold_text(&format!("Keyword {i} of the page")))
                .collect(),
        );
    }
    let started = std::time::Instant::now();
    let c = build(
        &Lists {
            apps: &apps,
            cpl: &[],
            places: &[],
            words: &words,
        },
        &fold_text,
    );
    let took = started.elapsed();
    println!(
        "catalog rebuild: {} entries, {} ms",
        c.entries.len(),
        took.as_millis()
    );
    assert!(c.entries.len() > 3000);
    assert!(took < std::time::Duration::from_millis(500), "{took:?}");
}

fn place(id: &'static str, name: &str, open: &str, system: bool, words: &[&'static str]) -> Place {
    Place {
        id,
        name: name.into(),
        open: open.into(),
        system,
        words: words.to_vec(),
    }
}

/// The catalog of `places` over the built-in Settings pages, folded without the system call.
fn built_with_places(places: &[Place]) -> Catalog {
    build(
        &Lists {
            apps: &[],
            cpl: &[],
            places,
            words: &Words::new(),
        },
        &fold::fold,
    )
}

#[test]
fn a_place_has_its_key_detail_launch_and_english_words_and_never_an_admin_path() {
    let places = [
        place(
            "recycle-bin",
            "Corbeille",
            "shell:RecycleBinFolder",
            true,
            &["Recycle Bin", "trash", "bin"],
        ),
        place(
            "downloads",
            "T\u{e9}l\u{e9}chargements",
            r"C:\Users\Ada\Downloads",
            false,
            &["Downloads"],
        ),
    ];
    let c = built_with_places(&places);
    let bin = find(&c, "place:recycle-bin");
    assert_eq!(bin.kind, Kind::Place);
    assert_eq!(bin.name, "Corbeille");
    assert_eq!(bin.detail, "System");
    assert_eq!(bin.launch, Target::Path("shell:RecycleBinFolder".into()));
    assert!(has_keyword(bin, "recycle bin") && has_keyword(bin, "trash"));
    let dl = find(&c, "place:downloads");
    assert_eq!(dl.detail, "Folder");
    assert_eq!(dl.launch, Target::Path(r"C:\Users\Ada\Downloads".into()));
    assert!(has_keyword(dl, "downloads"));
    assert!(c
        .entries
        .iter()
        .filter(|e| e.kind == Kind::Place)
        .all(|e| e.admin_path.is_none()));
}

#[test]
fn a_place_without_a_name_or_a_target_is_left_out() {
    let places = [
        place("home", "  ", r"C:\Users\Ada", false, &[]),
        place("music", "Music", "", false, &[]),
    ];
    let c = built_with_places(&places);
    assert!(c.entries.iter().all(|e| e.kind != Kind::Place));
}

/// The key of the best entry for `query` over the catalog (the Settings "Storage" page has the words as keywords).
fn best_for(c: &Catalog, query: &str) -> String {
    let mut ranked = Vec::new();
    rank::rank(
        &c.entries,
        &fold::fold(query),
        &Usage::default(),
        0,
        false,
        &mut ranked,
    );
    c.entries[ranked[0].0].key.clone()
}

#[test]
fn recycle_bin_trash_corbeille_and_downloads_find_the_place_first() {
    let places = [
        place(
            "recycle-bin",
            "Corbeille",
            "shell:RecycleBinFolder",
            true,
            &["Recycle Bin", "trash", "bin"],
        ),
        place(
            "downloads",
            "Downloads",
            r"C:\Users\Ada\Downloads",
            false,
            &["download"],
        ),
    ];
    let c = built_with_places(&places);
    assert_eq!(best_for(&c, "corbeille"), "place:recycle-bin");
    assert_eq!(best_for(&c, "trash"), "place:recycle-bin");
    assert_eq!(best_for(&c, "downloads"), "place:downloads");
    // An English shell: the name itself is "Recycle Bin", ahead of any Settings keyword.
    let english = built_with_places(&[place(
        "recycle-bin",
        "Recycle Bin",
        "shell:RecycleBinFolder",
        true,
        &["Recycle Bin", "trash"],
    )]);
    assert_eq!(best_for(&english, "recycle bin"), "place:recycle-bin");
}
#[test]
fn the_real_fold_drops_accents_through_the_system_decomposition() {
    assert_eq!(fold_text("Café Ünï").text, "cafe uni");
    assert_eq!(fold_text("VSCode").word_starts, vec![0, 2]);
}
