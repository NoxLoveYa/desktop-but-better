use dbb_win::jumplist::{
    custom::Kind,
    read::{CustomList, Section as FileSection},
    Destination,
};

use super::*;

fn doc(label: &str, name: &str) -> Destination {
    Destination {
        label: label.into(),
        parsing_name: name.into(),
        ext: Some(".txt".into()),
        ..Destination::default()
    }
}

fn task(label: &str, args: &str) -> Destination {
    Destination {
        label: label.into(),
        parsing_name: r"C:\app\app.exe".into(),
        args: Some(args.into()),
        ..Destination::default()
    }
}

fn file_section(kind: Kind, title: &str, items: Vec<Destination>) -> FileSection {
    FileSection {
        kind,
        title: title.into(),
        items,
    }
}

fn custom(sections: Vec<FileSection>) -> Option<CustomList> {
    Some(CustomList {
        sections,
        whole: true,
    })
}

const OPTS: Options = Options {
    per_section: 8,
    tracking: true,
};

fn no_pick(_: &[Destination]) -> Option<usize> {
    None
}

fn labels(list: &JumpList, at: usize) -> Vec<&str> {
    list.sections[at]
        .items
        .iter()
        .map(|i| i.label.as_str())
        .collect()
}

fn titles(list: &JumpList) -> Vec<&str> {
    list.sections.iter().map(|s| s.title.as_str()).collect()
}

#[test]
fn plain_app_shows_pinned_then_recent() {
    let src = Sources {
        pinned: vec![doc("p", r"C:\p.txt")],
        recent: vec![doc("r", r"C:\r.txt")],
        ..Sources::default()
    };
    let list = build(&src, OPTS, &no_pick);
    assert_eq!(titles(&list), ["Pinned", "Recent"]);
    assert!(list.sections[0].items[0].pinned);
    assert!(!list.sections[0].items[0].removable);
    assert!(list.sections[1].items[0].removable);
    assert_eq!(list.sections[1].kind, SectionKind::Known(Known::Recent));
}

#[test]
fn pinned_items_are_not_repeated_without_regard_to_case() {
    let pinned = doc("p", r"C:\Docs\A.txt");
    let src = Sources {
        pinned: vec![pinned],
        recent: vec![doc("a", r"c:\docs\a.TXT"), doc("b", r"C:\docs\b.txt")],
        frequent: vec![doc("a", r"C:\DOCS\A.txt")],
        custom: custom(vec![
            file_section(Kind::Known(Known::Frequent), "", vec![]),
            file_section(
                Kind::Custom("Mine".into()),
                "Mine",
                vec![doc("a", r"C:\Docs\A.txt"), doc("c", r"C:\c.txt")],
            ),
        ]),
    };
    let list = build(&src, OPTS, &no_pick);
    assert_eq!(titles(&list), ["Pinned", "Mine"]);
    assert_eq!(labels(&list, 1), ["c"]);
}

#[test]
fn links_to_one_exe_with_other_arguments_are_other_items() {
    let src = Sources {
        pinned: vec![task("one", "--a")],
        custom: custom(vec![file_section(
            Kind::Custom("Visited".into()),
            "Visited",
            vec![task("same", "--A"), task("other", "--b")],
        )]),
        ..Sources::default()
    };
    let list = build(&src, OPTS, &no_pick);
    assert_eq!(labels(&list, 1), ["other"]);
}

#[test]
fn custom_categories_keep_file_order_with_known_in_place_and_tasks_last() {
    let src = Sources {
        recent: vec![doc("r", r"C:\r.txt")],
        frequent: vec![doc("f", r"C:\f.txt")],
        custom: custom(vec![
            file_section(Kind::Tasks, "", vec![task("New tab", "--tab")]),
            file_section(
                Kind::Custom("Most visited".into()),
                "Most visited",
                vec![task("site", "--url")],
            ),
            file_section(Kind::Known(Known::Frequent), "", vec![]),
        ]),
        ..Sources::default()
    };
    let list = build(&src, OPTS, &no_pick);
    assert_eq!(titles(&list), ["Most visited", "Frequent", "Tasks"]);
    assert_eq!(list.sections[0].kind, SectionKind::Custom);
    assert_eq!(list.sections[2].kind, SectionKind::Tasks);
}

#[test]
fn a_file_with_only_tasks_still_shows_recent() {
    let src = Sources {
        recent: vec![doc("r", r"C:\r.txt")],
        custom: custom(vec![file_section(
            Kind::Tasks,
            "",
            vec![task("New", "--n")],
        )]),
        ..Sources::default()
    };
    assert_eq!(titles(&build(&src, OPTS, &no_pick)), ["Recent", "Tasks"]);
    assert_eq!(known_wanted(src.custom.as_ref()), [Known::Recent]);
    assert_eq!(known_wanted(None), [Known::Recent]);
}

#[test]
fn known_wanted_follows_the_file_without_repeats() {
    let c = custom(vec![
        file_section(Kind::Known(Known::Frequent), "", vec![]),
        file_section(Kind::Custom("x".into()), "x", vec![]),
        file_section(Kind::Known(Known::Frequent), "", vec![]),
    ]);
    assert_eq!(known_wanted(c.as_ref()), [Known::Frequent]);
}

#[test]
fn tracking_off_empties_recent_and_frequent_only() {
    let src = Sources {
        pinned: vec![doc("p", r"C:\p.txt")],
        recent: vec![doc("r", r"C:\r.txt")],
        frequent: vec![doc("f", r"C:\f.txt")],
        custom: custom(vec![
            file_section(Kind::Known(Known::Frequent), "", vec![]),
            file_section(Kind::Tasks, "", vec![task("New", "--n")]),
        ]),
    };
    let opts = Options {
        tracking: false,
        ..OPTS
    };
    assert_eq!(titles(&build(&src, opts, &no_pick)), ["Pinned", "Tasks"]);
}

#[test]
fn the_new_window_task_is_left_out() {
    let src = Sources {
        custom: custom(vec![file_section(
            Kind::Tasks,
            "",
            vec![
                task("Private", "--p"),
                task("New window", "--w"),
                task("Tab", "--t"),
            ],
        )]),
        ..Sources::default()
    };
    let list = build(&src, OPTS, &|tasks| {
        tasks.iter().position(|t| t.label == "New window")
    });
    assert_eq!(labels(&list, 0), ["Private", "Tab"]);
}

#[test]
fn a_task_row_is_a_task_even_without_arguments() {
    let mut plain = task("Prompt", "");
    plain.args = None;
    let src = Sources {
        custom: custom(vec![file_section(Kind::Tasks, "", vec![plain])]),
        ..Sources::default()
    };
    let list = build(&src, OPTS, &no_pick);
    let item = &list.sections[0].items[0];
    assert!(matches!(item.open, OpenSpec::Task { .. }));
    assert!(!item.removable);
}

#[test]
fn rows_open_as_what_they_are() {
    let mut folder = doc("Dir", r"C:\Dir");
    folder.folder = true;
    folder.ext = None;
    let src = Sources {
        recent: vec![doc("a", r"C:\a.txt"), folder],
        ..Sources::default()
    };
    let list = build(&src, OPTS, &no_pick);
    let items = &list.sections[0].items;
    assert_eq!(
        items[0].open,
        OpenSpec::Document {
            parsing_name: r"C:\a.txt".into()
        }
    );
    assert_eq!(items[0].ext.as_deref(), Some(".txt"));
    assert_eq!(
        items[1].open,
        OpenSpec::Folder {
            parsing_name: r"C:\Dir".into()
        }
    );
    assert_eq!(items[1].ext, None);
    assert_eq!(items[1].open.parsing_name(), Some(r"C:\Dir"));
}

#[test]
fn a_link_in_a_known_list_is_not_removable() {
    let src = Sources {
        recent: vec![task("page", "--url")],
        ..Sources::default()
    };
    let list = build(&src, OPTS, &no_pick);
    assert!(!list.sections[0].items[0].removable);
}

#[test]
fn entries_with_nothing_to_show_or_start_are_left_out() {
    let mut aumid_only = Destination {
        label: "App task".into(),
        aumid: Some("Pkg!App".into()),
        ..Destination::default()
    };
    aumid_only.args = Some("--x".into());
    let src = Sources {
        recent: vec![
            doc("", r"C:\Dir\named.txt"),
            doc("no name", ""),
            doc("", ""),
        ],
        custom: custom(vec![file_section(Kind::Tasks, "", vec![aumid_only])]),
        ..Sources::default()
    };
    let list = build(&src, OPTS, &no_pick);
    assert_eq!(titles(&list), ["Recent", "Tasks"]);
    assert_eq!(labels(&list, 0), ["named.txt"]);
    assert_eq!(labels(&list, 1), ["App task"]);
}

#[test]
fn every_section_is_cut_and_the_whole_to_three_times() {
    let many = |p: &str, n: usize| -> Vec<Destination> {
        (0..n)
            .map(|i| doc(&format!("{p}{i}"), &format!(r"C:\{p}{i}.txt")))
            .collect()
    };
    let src = Sources {
        pinned: many("p", 5),
        recent: many("r", 5),
        custom: custom(vec![file_section(Kind::Tasks, "", vec![task("t", "--t")])]),
        ..Sources::default()
    };
    let opts = Options {
        per_section: 4,
        ..OPTS
    };
    let list = build(&src, opts, &no_pick);
    assert_eq!(list.sections[0].items.len(), 4);
    assert_eq!(list.sections[1].items.len(), 4);
    assert_eq!(list.sections[2].items.len(), 1);
    // 4 + 4 + 1 is under 12; with two more sections the total cap bites.
    let src = Sources {
        pinned: many("p", 9),
        recent: many("r", 9),
        frequent: many("f", 9),
        custom: custom(vec![
            file_section(Kind::Known(Known::Recent), "", vec![]),
            file_section(Kind::Known(Known::Frequent), "", vec![]),
            file_section(Kind::Tasks, "", vec![task("t", "--t")]),
        ]),
    };
    let list = build(&src, opts, &no_pick);
    let total: usize = list.sections.iter().map(|s| s.items.len()).sum();
    assert_eq!(total, 12);
    assert_eq!(titles(&list), ["Pinned", "Recent", "Frequent"]);
}

#[test]
fn zero_rows_per_section_shows_nothing() {
    let src = Sources {
        pinned: vec![doc("p", r"C:\p.txt")],
        ..Sources::default()
    };
    let opts = Options {
        per_section: 0,
        ..OPTS
    };
    assert!(build(&src, opts, &no_pick).is_empty());
}

#[test]
fn sections_without_rows_are_not_in_the_list() {
    assert!(build(&Sources::default(), OPTS, &no_pick).is_empty());
    let src = Sources {
        custom: custom(vec![file_section(
            Kind::Custom("Empty".into()),
            "Empty",
            vec![],
        )]),
        ..Sources::default()
    };
    assert!(build(&src, OPTS, &no_pick).is_empty());
}

#[test]
fn a_custom_category_without_a_title_gets_a_name() {
    let src = Sources {
        custom: custom(vec![file_section(
            Kind::Custom(String::new()),
            "",
            vec![doc("a", r"C:\a.txt")],
        )]),
        ..Sources::default()
    };
    assert_eq!(titles(&build(&src, OPTS, &no_pick)), ["Items"]);
}
