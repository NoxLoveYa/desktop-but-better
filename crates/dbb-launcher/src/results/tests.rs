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
    sections(&out, entries, calc, Windows::default(), files)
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
    let r = sections(&[], &[], None, Windows::default(), &[doc(3)]);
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
    assert!(sections(&[], &[], None, Windows::default(), &[]).is_empty());
    let f = Folded::default();
    let mut out = vec![(0, 0)];
    rank(&[], &f, &Usage::default(), 0, false, &mut out);
    assert!(sections(&out, &[], None, Windows::default(), &[]).is_empty());
}

fn win(hwnd: i64, title: &str, app: &str, key: Option<&str>) -> WinItem {
    WinItem {
        hwnd,
        title: title.to_owned(),
        app: app.to_owned(),
        app_key: key.map(str::to_owned),
        icon: Some(Target::Path(format!("C:\\{app}.exe"))),
        place: "Monitor 2".to_owned(),
        minimized: true,
        elevated: false,
    }
}

fn rows_with_windows(entries: &[Entry], items: &[WinItem], query: &str, files: &[Doc]) -> Vec<Row> {
    let mut out = Vec::new();
    rank(entries, &fold(query), &Usage::default(), 0, true, &mut out);
    let ranked = crate::windows::rank_windows(items, &fold(query));
    let win = Windows {
        items,
        ranked: &ranked,
    };
    sections(&out, entries, None, win, files)
}

#[test]
fn a_running_app_gives_its_latest_window_as_the_top_hit_and_stays_in_apps() {
    let e = vec![entry(Kind::App, "Discord", "app:discord")];
    let w = [
        win(11, "#general - Discord", "Discord", Some("app:discord")),
        win(12, "#random - Discord", "Discord", Some("app:discord")),
    ];
    let r = rows_with_windows(&e, &w, "discord", &[]);
    assert_eq!(
        titles(&r),
        [
            (Section::TopHit, "#general - Discord"),
            (Section::Apps, "Discord"),
            (Section::Windows, "#random - Discord"),
        ]
    );
    assert_eq!(r[0].key, "win:11");
    assert_eq!(r[0].kind, Kind::Window);
    assert_eq!(r[0].detail, "Discord \u{b7} Monitor 2 \u{b7} Minimised");
    assert_eq!(r[0].icon, Some(Target::Path("C:\\Discord.exe".into())));
    // Not running: the app is the top hit.
    let r = rows_with_windows(&e, &[], "discord", &[]);
    assert_eq!(titles(&r), [(Section::TopHit, "Discord")]);
}

#[test]
fn a_title_match_alone_is_a_top_hit_and_windows_sit_between_apps_and_places() {
    let mut e = vec![
        entry(Kind::App, "Generalist", "app:gen"),
        entry(Kind::App, "Generalissimo", "app:gen2"),
        entry(Kind::Setting, "General settings", "set:gen"),
    ];
    e.push(entry(Kind::Place, "General place", "place:gen"));
    let w: Vec<WinItem> = (0..6)
        .map(|i| win(i, &format!("general {i}"), "Notepad", None))
        .collect();
    let r = rows_with_windows(&e, &w, "general", &[doc(1)]);
    let sections: Vec<Section> = r.iter().map(|x| x.section).collect();
    let at = |s| sections.iter().position(|x| *x == s).unwrap();
    assert!(at(Section::Apps) < at(Section::Windows));
    assert!(at(Section::Windows) < at(Section::Places));
    assert!(at(Section::Places) < at(Section::Settings));
    assert!(at(Section::Settings) < at(Section::Files));
    let shown = r.iter().filter(|x| x.kind == Kind::Window).count();
    assert!(shown <= crate::windows::MAX_WINDOWS + 1, "{shown}");
}

#[test]
fn the_windows_section_holds_four_and_never_repeats_the_top_hit_window() {
    let w: Vec<WinItem> = (0..9)
        .map(|i| win(i, &format!("report {i}"), "Word", None))
        .collect();
    let r = rows_with_windows(&[], &w, "report", &[]);
    let wins: Vec<&Row> = r.iter().filter(|x| x.kind == Kind::Window).collect();
    assert_eq!(wins.len(), 1 + crate::windows::MAX_WINDOWS);
    assert_eq!(wins[0].section, Section::TopHit);
    let keys: std::collections::HashSet<&str> = wins.iter().map(|x| x.key.as_str()).collect();
    assert_eq!(keys.len(), wins.len());
}
