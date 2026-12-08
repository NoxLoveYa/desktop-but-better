use super::*;
use crate::actions;
use crate::catalog::Folded;
use crate::fold::fold;
use crate::intent::Target;
use crate::rank::rank;
use crate::usage::Usage;

fn entry(kind: Kind, name: &str, key: &str) -> Entry {
    Entry {
        key: key.to_owned(),
        kind,
        name: name.to_owned(),
        folded: fold(name),
        keywords: Vec::new(),
        detail: if kind == Kind::ControlPanel {
            "Control Panel".into()
        } else {
            String::new()
        },
        launch: Target::Path(format!("p:{key}")),
        admin_path: None,
    }
}

fn doc(n: usize) -> Doc {
    Doc {
        path: format!("C:\\d\\f{n}.txt"),
        name: format!("f{n}.txt"),
        folder: "C:\\d".into(),
        type_text: "Text".into(),
        modified: 0,
        is_folder: false,
    }
}

fn calc_row() -> Row {
    Row {
        section: Section::Calc,
        key: "calc".into(),
        kind: Kind::Calc,
        title: "4".into(),
        detail: "2+2".into(),
        icon: None,
        armed: false,
    }
}

fn rows(entries: &[Entry], query: &str, calc: Option<Row>, files: &[Doc]) -> Vec<Row> {
    let mut out = Vec::new();
    rank(entries, &fold(query), &Usage::default(), 0, true, &mut out);
    sections(&out, entries, calc, files)
}

fn titles(rows: &[Row]) -> Vec<(Section, &str)> {
    rows.iter().map(|r| (r.section, r.title.as_str())).collect()
}

#[test]
fn top_hit_first_then_sections_in_order_without_repeating_it() {
    let mut e = vec![
        entry(Kind::Action, "Net action", "act:net"),
        entry(Kind::ControlPanel, "Network and Sharing Center", "cpl:net"),
        entry(Kind::Setting, "Network settings", "set:net"),
        entry(Kind::App, "Netflix", "app:netflix"),
        entry(Kind::App, "Net", "app:net"),
    ];
    e.extend(actions::entries());
    let r = rows(&e, "net", None, &[doc(1)]);
    assert_eq!(
        titles(&r),
        [
            (Section::TopHit, "Net"),
            (Section::Apps, "Netflix"),
            (Section::Settings, "Network settings"),
            (Section::Settings, "Network and Sharing Center"),
            (Section::Actions, "Net action"),
            (Section::Files, "f1.txt"),
        ]
    );
}

#[test]
fn calc_row_comes_first() {
    let e = vec![entry(Kind::App, "2+2 Game", "app:g")];
    let r = rows(&e, "2+2", Some(calc_row()), &[]);
    assert_eq!(
        titles(&r),
        [(Section::Calc, "4"), (Section::TopHit, "2+2 Game")]
    );
}

#[test]
fn no_top_hit_below_500() {
    // A fuzzy match scores at most 330 with the app bonus.
    let e = vec![entry(Kind::App, "Notepad", "app:n")];
    let r = rows(&e, "ntp", None, &[]);
    assert_eq!(titles(&r), [(Section::Apps, "Notepad")]);
    // Exactly 500: substring on a Setting (kind bonus 0) is a top hit.
    let e = vec![entry(Kind::Setting, "Notepad", "set:n")];
    assert_eq!(rows(&e, "tep", None, &[])[0].section, Section::TopHit);
}

#[test]
fn caps_per_section() {
    let mut e = Vec::new();
    for i in 0..10 {
        e.push(entry(Kind::App, &format!("app{i:02}"), &format!("app:{i}")));
        e.push(entry(
            Kind::Setting,
            &format!("set{i:02}"),
            &format!("set:{i}"),
        ));
    }
    let files: Vec<Doc> = (0..9).map(doc).collect();
    let r = rows(&e, "app", None, &files);
    let count = |s| r.iter().filter(|x| x.section == s).count();
    // Six apps, the top hit among them.
    assert_eq!(count(Section::TopHit) + count(Section::Apps), MAX_APPS);
    assert_eq!(count(Section::Files), MAX_FILES);
    let r = rows(&e, "set", None, &[]);
    assert_eq!(
        r.iter()
            .filter(|x| matches!(x.section, Section::TopHit | Section::Settings))
            .count(),
        MAX_SETTINGS
    );
}

#[test]
fn settings_cap_counts_control_panel_rows_too() {
    let mut e = Vec::new();
    for i in 0..3 {
        e.push(entry(
            Kind::Setting,
            &format!("Display {i}"),
            &format!("set:{i}"),
        ));
        e.push(entry(
            Kind::ControlPanel,
            &format!("Display panel {i}"),
            &format!("cpl:{i}"),
        ));
    }
    let r = rows(&e, "display", None, &[]);
    assert_eq!(r.len(), MAX_SETTINGS);
    assert!(r.iter().any(|x| x.kind == Kind::ControlPanel));
}

#[test]
fn actions_cap() {
    let e = actions::entries();
    let r = rows(&e, "re", None, &[]);
    assert!(r.len() <= MAX_ACTIONS);
    assert!(!r.is_empty());
}

#[test]
fn row_content_per_kind() {
    let e = vec![
        entry(Kind::App, "Aaa tool", "app:a"),
        entry(Kind::Setting, "Aaa setting", "set:a"),
        entry(Kind::ControlPanel, "Aaa panel", "cpl:a"),
        entry(Kind::Action, "Aaa act", "act:a"),
    ];
    let r = rows(&e, "aaa", None, &[]);
    let by = |t: &str| r.iter().find(|x| x.title == t).unwrap().clone();
    let app = by("Aaa tool");
    assert_eq!(app.icon, Some(Target::Path("p:app:a".into())));
    assert_eq!(
        (app.key.as_str(), app.kind, app.armed),
        ("app:a", Kind::App, false)
    );
    assert_eq!(by("Aaa setting").icon, None);
    let cpl = by("Aaa panel");
    assert_eq!(cpl.detail, "Control Panel");
    assert_eq!(cpl.icon, Some(Target::Path("p:cpl:a".into())));
    assert_eq!(by("Aaa act").icon, None);
}

#[test]
fn file_rows() {
    let r = sections(&[], &[], None, &[doc(3)]);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].section, Section::Files);
    assert_eq!(r[0].kind, Kind::File);
    assert_eq!(r[0].key, "file:C:\\d\\f3.txt");
    assert_eq!(r[0].title, "f3.txt");
    assert_eq!(r[0].detail, "C:\\d");
    assert_eq!(r[0].icon, Some(Target::Path("C:\\d\\f3.txt".into())));
}

#[test]
fn nothing_gives_nothing() {
    assert!(sections(&[], &[], None, &[]).is_empty());
    let f = Folded::default();
    let mut out = vec![(0, 0)];
    rank(&[], &f, &Usage::default(), 0, false, &mut out);
    assert!(sections(&out, &[], None, &[]).is_empty());
}
