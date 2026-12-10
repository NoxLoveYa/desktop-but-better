//! The jump list part of the dock icon menu: sections above the groups, row ids and what they carry, the picks, and the
//! request the dock sends.

use super::super::jump::{groups, request_from, Source, MAX_JUMP_ROWS};
use super::super::pick::AppCtx;
use super::*;
use crate::apps::icons::IconKey;
use crate::apps::launch::Target;
use crate::dock::jump::{
    worker::Answer, JumpItem, JumpList, Known, OpenSpec, Section, SectionKind,
};
use dbb_win::glyph::Glyph;

fn doc(name: &str, removable: bool, pinned: bool) -> JumpItem {
    JumpItem {
        label: name.into(),
        ext: Some(".txt".into()),
        open: OpenSpec::Document {
            parsing_name: format!(r"C:\docs\{name}.txt"),
        },
        removable,
        pinned,
    }
}

fn folder(name: &str) -> JumpItem {
    JumpItem {
        label: name.into(),
        ext: None,
        open: OpenSpec::Folder {
            parsing_name: format!(r"C:\docs\{name}"),
        },
        removable: true,
        pinned: false,
    }
}

fn task(name: &str) -> JumpItem {
    JumpItem {
        label: name.into(),
        ext: None,
        open: OpenSpec::Task {
            target: Some(r"C:\n\notes.exe".into()),
            args: Some("--new".into()),
            dir: None,
            aumid: None,
        },
        removable: false,
        pinned: false,
    }
}

fn section(kind: SectionKind, title: &str, items: Vec<JumpItem>) -> Section {
    Section {
        kind,
        title: title.into(),
        items,
    }
}

/// Pinned, Recent and Tasks: 1 + 3 + 1 items.
fn list() -> JumpList {
    JumpList {
        sections: vec![
            section(
                SectionKind::Pinned,
                "Pinned",
                vec![doc("Plan", false, true)],
            ),
            section(
                SectionKind::Known(Known::Recent),
                "Recent",
                vec![
                    doc("Notes", true, false),
                    folder("Work"),
                    doc("Todo", true, false),
                ],
            ),
            section(SectionKind::Tasks, "Tasks", vec![task("Open settings")]),
        ],
    }
}

fn answer(list: JumpList) -> Answer {
    Answer {
        ticket: 7,
        app_id: Some("Co.Notes".into()),
        list,
    }
}

fn dock_ctx(list: JumpList, owner: Option<&str>) -> Ctx {
    Ctx::Dock(AppCtx {
        app: notes(vec![win(3, "a", false)]),
        others: Vec::new(),
        window: None,
        jump: JumpCtx::new(Some(&answer(list)), owner.map(Into::into)),
    })
}

fn row_ids(rows: &[Row]) -> Vec<u32> {
    rows.iter()
        .filter_map(|r| match r {
            Row::Item { id, .. } => Some(*id),
            _ => None,
        })
        .collect()
}

#[test]
fn the_sections_come_first_each_under_a_header_and_the_existing_groups_follow_unchanged() {
    let app = notes(vec![win(3, "Inbox", false)]);
    let plain = labels(&dock_icon_menu(&app, 3, &[], &JumpList::default()));
    let with = labels(&dock_icon_menu(&app, 3, &[], &list()));
    assert!(with.ends_with(&plain), "{with:?}");
    let head = &with[..with.len() - plain.len()];
    assert_eq!(
        head,
        [
            "# Pinned",
            "Plan",
            "-",
            "# Recent",
            "Notes",
            "Work",
            "Todo",
            "-",
            "# Tasks",
            "Open settings",
            "-"
        ]
    );
    assert_eq!(plain[0], "Inbox", "the window rows start the old part");
}

#[test]
fn no_jump_list_leaves_the_menu_as_it_was() {
    let app = notes(vec![win(3, "Inbox", false)]);
    assert_eq!(
        dock_icon_menu(&app, 3, &[], &JumpList::default()),
        dock_icon_menu(
            &app,
            3,
            &[],
            &JumpList {
                sections: Vec::new()
            }
        )
    );
    assert!(groups(&JumpList::default()).is_empty());
}

#[test]
fn row_ids_are_the_place_in_the_flat_list_and_the_context_keeps_the_items_in_that_order() {
    let l = list();
    let rows: Vec<Row> = groups(&l).into_iter().flatten().collect();
    let ctx = JumpCtx::new(Some(&answer(l)), None);
    assert_eq!(
        row_ids(&rows),
        (0..5).map(|i| Cmd::Jump(i).id()).collect::<Vec<_>>()
    );
    let labels_in_ctx: Vec<&str> = ctx.items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(
        labels_in_ctx,
        ["Plan", "Notes", "Work", "Todo", "Open settings"]
    );
    assert_eq!(ctx.app_id.as_deref(), Some("Co.Notes"));
}

#[test]
fn the_whole_jump_part_is_cut_to_the_id_range() {
    let many = |n: usize| (0..n).map(|i| doc(&format!("f{i}"), true, false)).collect();
    let l = JumpList {
        sections: (0..4)
            .map(|i| section(SectionKind::Custom, &format!("S{i}"), many(20)))
            .collect(),
    };
    let rows: Vec<Row> = groups(&l).into_iter().flatten().collect();
    assert_eq!(
        rows.iter()
            .filter(|r| matches!(r, Row::Item { .. }))
            .count(),
        MAX_JUMP_ROWS
    );
    assert_eq!(
        JumpCtx::new(Some(&answer(l)), None).items.len(),
        MAX_JUMP_ROWS
    );
}

fn item_row<'a>(rows: &'a [Row], label: &str) -> &'a Row {
    rows.iter()
        .find(|r| matches!(r, Row::Item { label: l, .. } if l == label))
        .unwrap_or_else(|| panic!("no row {label}"))
}

#[test]
fn rows_carry_their_type_icon_context_level_and_delete_id() {
    let rows: Vec<Row> = groups(&list()).into_iter().flatten().collect();
    let context_labels = |r: &Row| match r {
        Row::Item {
            context: Some(c), ..
        } => labels(c),
        _ => Vec::new(),
    };
    // A removable document: the type icon, three context rows, Delete removes it.
    let Row::Item {
        image,
        delete_id,
        glyph,
        ..
    } = item_row(&rows, "Notes")
    else {
        unreachable!()
    };
    assert_eq!(image, &IconKey::for_type(".txt", 32));
    assert_eq!(*delete_id, Some(Cmd::JumpRemove(1).id()));
    assert_eq!(*glyph, None);
    assert_eq!(
        context_labels(item_row(&rows, "Notes")),
        ["Open", "Show in folder", "Remove from this list"]
    );
    // A pinned row: open and show only, and Delete does nothing.
    let pinned = item_row(&rows, "Plan");
    assert_eq!(context_labels(pinned), ["Open", "Show in folder"]);
    assert_eq!(pinned.delete(), None);
    // A folder: its glyph, no type icon.
    let Row::Item { image, glyph, .. } = item_row(&rows, "Work") else {
        unreachable!()
    };
    assert_eq!((image, *glyph), (&None, Some(Glyph::Folder)));
    // A task has no second level.
    assert!(item_row(&rows, "Open settings").context_rows().is_none());
}

#[test]
fn the_context_rows_have_ids_of_their_own_and_no_id_repeats_in_the_whole_tree() {
    let rows: Vec<Row> = groups(&list()).into_iter().flatten().collect();
    let mut all = Vec::new();
    for r in &rows {
        if let Row::Item { id, context, .. } = r {
            all.push(*id);
            all.extend(context.iter().flat_map(|c| row_ids(&c.rows)));
        }
    }
    let mut sorted = all.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), all.len(), "{all:x?}");
    assert!(all.iter().all(|i| Cmd::from_id(*i).is_some()));
}

fn pick(id: u32, ctx: &Ctx) -> Outcome {
    resolve(id, ctx, &Settings::default())
}

#[test]
fn a_row_and_its_open_row_open_the_item_with_the_owner() {
    let ctx = dock_ctx(list(), Some(r"C:\n\notes.exe"));
    let want = Outcome::JumpOpen {
        spec: OpenSpec::Document {
            parsing_name: r"C:\docs\Notes.txt".into(),
        },
        owner_exe: Some(r"C:\n\notes.exe".into()),
    };
    assert_eq!(pick(Cmd::Jump(1).id(), &ctx), want);
    assert_eq!(pick(Cmd::JumpOpen(1).id(), &ctx), want);
    assert!(matches!(
        pick(Cmd::Jump(4).id(), &ctx),
        Outcome::JumpOpen {
            spec: OpenSpec::Task { .. },
            ..
        }
    ));
}

#[test]
fn show_in_folder_needs_a_place_and_remove_needs_a_removable_item_and_an_app_id() {
    let ctx = dock_ctx(list(), None);
    assert_eq!(
        pick(Cmd::JumpLocation(0).id(), &ctx),
        Outcome::JumpLocation {
            parsing_name: r"C:\docs\Plan.txt".into()
        }
    );
    assert_eq!(
        pick(Cmd::JumpLocation(4).id(), &ctx),
        Outcome::None,
        "a task"
    );
    assert_eq!(
        pick(Cmd::JumpRemove(1).id(), &ctx),
        Outcome::JumpRemove {
            app_id: "Co.Notes".into(),
            parsing_name: r"C:\docs\Notes.txt".into()
        }
    );
    assert_eq!(pick(Cmd::JumpRemove(0).id(), &ctx), Outcome::None, "pinned");
    // No AppID (no candidate had a file): nothing to remove from.
    let no_id = Ctx::Dock(AppCtx {
        app: notes(Vec::new()),
        others: Vec::new(),
        window: None,
        jump: JumpCtx {
            app_id: None,
            ..JumpCtx::new(Some(&answer(list())), None)
        },
    });
    assert_eq!(pick(Cmd::JumpRemove(1).id(), &no_id), Outcome::None);
}

#[test]
fn a_jump_row_means_nothing_out_of_range_or_in_another_menu() {
    let ctx = dock_ctx(list(), None);
    assert_eq!(pick(Cmd::Jump(5).id(), &ctx), Outcome::None);
    assert_eq!(pick(Cmd::Jump(MAX_JUMP_ROWS - 1).id(), &ctx), Outcome::None);
    for other in [
        Ctx::DockEmpty,
        Ctx::Dbb,
        Ctx::Bin,
        Ctx::Stack(dbb_config::Stack::of_known(dbb_config::KnownFolder::Music)),
    ] {
        assert_eq!(pick(Cmd::Jump(1).id(), &other), Outcome::None);
        assert_eq!(pick(Cmd::JumpRemove(1).id(), &other), Outcome::None);
    }
    let app_menu_ctx = Ctx::App(AppCtx {
        app: notes(Vec::new()),
        others: Vec::new(),
        window: Some(1),
        jump: JumpCtx::default(),
    });
    assert_eq!(pick(Cmd::Jump(0).id(), &app_menu_ctx), Outcome::None);
}

fn dock_icon(jump: Option<Answer>) -> Pending {
    Pending::DockIcon {
        anchor: Anchor::Above(crate::bar::Rect {
            left: 0,
            top: 0,
            right: 1,
            bottom: 1,
        }),
        app: None,
        name: "Notes".into(),
        target: Some(Target::from_path(r"C:\n\notes.exe")),
        jump,
    }
}

#[test]
fn build_puts_the_answer_in_the_menu_and_the_context_and_honours_the_setting() {
    let s = Settings::default();
    let opened = build(dock_icon(Some(answer(list()))), &s, None, true).expect("builds");
    assert_eq!(labels(&opened.model)[0], "# Pinned");
    let Ctx::Dock(a) = &opened.ctx else {
        panic!("{:?}", opened.ctx)
    };
    assert_eq!(a.jump.items.len(), 5);
    assert_eq!(a.jump.owner_exe.as_deref(), Some(r"C:\n\notes.exe"));
    // `dock.jump_lists` off: whatever the answer holds is left out.
    let mut off = Settings::default();
    off.dock.jump_lists = false;
    let opened = build(dock_icon(Some(answer(list()))), &off, None, true).expect("builds");
    let Ctx::Dock(a) = &opened.ctx else {
        panic!("{:?}", opened.ctx)
    };
    assert!(a.jump.items.is_empty());
    assert!(!labels(&opened.model).iter().any(|l| l.starts_with('#')));
    // No answer (the budget ran out): the menu is as it was.
    let none = build(dock_icon(None), &s, None, true).expect("builds");
    assert_eq!(none.model, opened.model);
}

#[test]
fn the_request_lists_the_candidates_most_likely_first_and_carries_the_settings() {
    let mut app = notes(Vec::new());
    app.aumid = Some("Win.App".into());
    let source = |explorer, pin_aumid| Source {
        explorer,
        pin_aumid,
        folders: &[],
        tracking: false,
    };
    let r = request_from(&app, source(false, Some("Pin.App")), 42, 8);
    assert_eq!(r.ticket, 42);
    assert_eq!(r.ids, ["Pin.App", "Win.App", r"C:\n\notes.exe"]);
    assert_eq!((r.per_section, r.tracking), (8, false));
    assert_eq!(r.aumid.as_deref(), Some("Win.App"));
    assert_eq!(r.image.as_deref(), Some(r"C:\n\notes.exe"));
    // Explorer has one fixed AppID.
    let r = request_from(&app, source(true, Some("Pin.App")), 43, 8);
    assert_eq!(r.ids, [dbb_win::jumplist::appid::EXPLORER]);
}
