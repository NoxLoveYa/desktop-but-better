//! The stack menu, the bin menu and the empty dock's rows for them.

use super::super::pick::{apply_edit, Edit};
use super::super::special::{add_stack, stack_for_path, SORTS};
use super::*;
use dbb_config::{KnownFolder, Stack};

fn pick(id: u32, ctx: &Ctx, s: &Settings) -> Outcome {
    resolve(id, ctx, s)
}

fn anchor() -> Anchor {
    Anchor::Above(crate::bar::Rect {
        left: 0,
        top: 0,
        right: 1,
        bottom: 1,
    })
}

#[test]
fn the_stack_menu_opens_sorts_and_removes() {
    let m = stack_menu("Downloads", StackSort::Modified);
    assert_eq!(
        labels(&m),
        ["Open Downloads", "Sort by", "-", "Remove from dock"]
    );
    let sort = sub(&m, "Sort by");
    assert_eq!(labels(sort), ["Date added", "Date modified", "Name"]);
    let checked: Vec<_> = labels(sort)
        .into_iter()
        .filter(|l| is_checked(sort, l))
        .collect();
    assert_eq!(checked, ["Date modified"]);
    assert_eq!(
        SORTS.map(|(s, _)| s),
        [StackSort::Added, StackSort::Modified, StackSort::Name]
    );
    // A long name is clipped like a window title.
    let long = "x".repeat(200);
    let long_label = labels(&stack_menu(&long, StackSort::Added))[0].clone();
    assert_eq!(long_label.chars().count(), "Open ".len() + MAX_TITLE_CHARS);
}

#[test]
fn the_stack_menu_picks() {
    let mut s = Settings::default();
    s.dock.stacks = vec![
        Stack::of_known(KnownFolder::Downloads),
        Stack::of_known(KnownFolder::Music),
    ];
    let m = stack_menu("Music", StackSort::Added);
    let music = Stack::of_known(KnownFolder::Music);
    let ctx = Ctx::Stack(music.clone());
    assert_eq!(
        pick(id_of(&m, "Open Music"), &ctx, &s),
        Outcome::OpenStack(music.clone())
    );
    let sort = sub(&m, "Sort by");
    assert_eq!(
        pick(id_of(sort, "Name"), &ctx, &s),
        Outcome::Edit(Edit::StackSort(music.clone(), StackSort::Name))
    );
    assert_eq!(
        pick(id_of(&m, "Remove from dock"), &ctx, &s),
        Outcome::Edit(Edit::RemoveStack(music))
    );
    // The list changed after the menu opened: a stack that is gone does nothing.
    s.dock.stacks.truncate(1);
    for row in ["Open Music", "Remove from dock"] {
        assert_eq!(pick(id_of(&m, row), &ctx, &s), Outcome::None, "{row}");
    }
    assert_eq!(pick(id_of(sort, "Name"), &ctx, &s), Outcome::None);
    // Only the stack menu has these rows.
    for other in [Ctx::DockEmpty, Ctx::Bin, Ctx::Dbb] {
        assert_eq!(pick(id_of(&m, "Open Music"), &other, &s), Outcome::None);
        assert_eq!(pick(Cmd::StackRemove.id(), &other, &s), Outcome::None);
    }
}

#[test]
fn stack_edits_change_only_dock_stacks_and_ignore_a_stack_that_is_gone() {
    let (downloads, music) = (
        Stack::of_known(KnownFolder::Downloads),
        Stack::of_known(KnownFolder::Music),
    );
    let mut s = Settings::default();
    s.dock.stacks = vec![downloads.clone(), music.clone()];
    let before = s.clone();
    apply_edit(&Edit::StackSort(music.clone(), StackSort::Name), &mut s);
    assert_eq!(s.dock.stacks[1].sort, StackSort::Name);
    assert_eq!(s.dock.stacks[0], before.dock.stacks[0]);
    assert_eq!(dbb_config::changed_keys(&before, &s), ["dock.stacks"]);
    apply_edit(&Edit::RemoveStack(downloads.clone()), &mut s);
    assert_eq!(s.dock.stacks.len(), 1);
    assert_eq!(s.dock.stacks[0].known, Some(KnownFolder::Music));
    // The menu of Downloads is still open, and the stacks moved under it: nothing else is touched.
    let after = s.clone();
    apply_edit(&Edit::RemoveStack(downloads), &mut s);
    apply_edit(
        &Edit::StackSort(Stack::of_known(KnownFolder::Videos), StackSort::Added),
        &mut s,
    );
    assert_eq!(s, after);
}

#[test]
fn removing_a_stack_removes_the_first_match_only() {
    let mut s = Settings::default();
    s.dock.stacks = vec![
        Stack::of_known(KnownFolder::Downloads),
        Stack::of_known(KnownFolder::Music),
        Stack::of_known(KnownFolder::Downloads),
    ];
    apply_edit(
        &Edit::RemoveStack(Stack::of_known(KnownFolder::Downloads)),
        &mut s,
    );
    // Two equal stacks are two icons: the other Downloads stays, in its place.
    assert_eq!(
        s.dock.stacks,
        [
            Stack::of_known(KnownFolder::Music),
            Stack::of_known(KnownFolder::Downloads)
        ]
    );
}

#[test]
fn a_stack_is_named_by_its_folder_not_by_its_place_in_the_list() {
    let path = |p: &str| Stack {
        known: None,
        path: Some(p.into()),
        sort: StackSort::default(),
        name: None,
    };
    let mut s = Settings::default();
    s.dock.stacks = vec![
        Stack::of_known(KnownFolder::Downloads),
        path(r"D:\Work\Specs"),
        Stack::of_known(KnownFolder::Music),
    ];
    // The Specs menu was opened at index 1; the first stack is removed meanwhile, so Specs is at 0 and Music at 1.
    apply_edit(
        &Edit::RemoveStack(Stack::of_known(KnownFolder::Downloads)),
        &mut s,
    );
    // A removal made from the menu of Specs reaches Specs (the same path in another spelling), not Music at index 1.
    apply_edit(&Edit::RemoveStack(path(r"d:/work/specs/")), &mut s);
    assert_eq!(s.dock.stacks, [Stack::of_known(KnownFolder::Music)]);
}

#[test]
fn empty_is_disabled_when_the_bin_has_nothing() {
    for items in [0, -1] {
        let m = bin_menu(items);
        assert_eq!(labels(&m), ["Open", "-", "Empty Recycle Bin"]);
        assert!(!is_enabled(&m, "Empty Recycle Bin"), "{items} items");
        assert!(is_enabled(&m, "Open"));
    }
    for items in [1, 3, i64::MAX] {
        assert!(is_enabled(&bin_menu(items), "Empty Recycle Bin"), "{items}");
    }
}

#[test]
fn the_bin_menu_picks() {
    let s = Settings::default();
    let m = bin_menu(2);
    assert_eq!(pick(id_of(&m, "Open"), &Ctx::Bin, &s), Outcome::OpenBin);
    assert_eq!(
        pick(id_of(&m, "Empty Recycle Bin"), &Ctx::Bin, &s),
        Outcome::EmptyBin
    );
    for other in [
        Ctx::DockEmpty,
        Ctx::Stack(Stack::of_known(KnownFolder::Music)),
        Ctx::Dbb,
    ] {
        assert_eq!(pick(Cmd::BinEmpty.id(), &other, &s), Outcome::None);
        assert_eq!(pick(Cmd::BinOpen.id(), &other, &s), Outcome::None);
    }
}

#[test]
fn the_empty_docks_rows_toggle_the_bin_and_add_a_folder() {
    let mut s = Settings::default();
    let m = dock_empty_menu(&s);
    assert!(is_checked(&m, "Recycle Bin"), "on by default");
    assert_eq!(
        pick(id_of(&m, "Recycle Bin"), &Ctx::DockEmpty, &s),
        Outcome::Edit(Edit::RecycleBin(false))
    );
    s.dock.recycle_bin = false;
    assert!(!is_checked(&dock_empty_menu(&s), "Recycle Bin"));
    assert_eq!(
        pick(Cmd::RecycleBin.id(), &Ctx::DockEmpty, &s),
        Outcome::Edit(Edit::RecycleBin(true))
    );
    assert_eq!(
        pick(id_of(&m, "Add folder to dock…"), &Ctx::DockEmpty, &s),
        Outcome::AddFolder
    );
    assert_eq!(pick(Cmd::AddFolder.id(), &Ctx::Bin, &s), Outcome::None);
    let before = Settings::default();
    let mut t = before.clone();
    apply_edit(&Edit::RecycleBin(false), &mut t);
    assert_eq!(dbb_config::changed_keys(&before, &t), ["dock.recycle_bin"]);
}

fn known() -> Vec<(KnownFolder, String)> {
    vec![
        (KnownFolder::Downloads, r"C:\Users\me\Downloads".into()),
        (KnownFolder::Music, r"C:\Users\me\Music".into()),
    ]
}

#[test]
fn a_picked_folder_that_is_a_known_folder_is_stored_as_known() {
    let k = known();
    assert_eq!(
        stack_for_path(r"c:/users/ME/downloads\", &k),
        Stack::of_known(KnownFolder::Downloads)
    );
    let other = stack_for_path(r"D:\Work\Docs", &k);
    assert_eq!(other.known, None);
    assert_eq!(other.path.as_deref(), Some(r"D:\Work\Docs"));
    assert_eq!(other.sort, StackSort::default());
}

#[test]
fn a_folder_the_dock_has_already_is_not_added_twice() {
    let k = known();
    let mut stacks = vec![Stack::of_known(KnownFolder::Downloads)];
    // The same known folder, named by its path.
    assert!(!add_stack(
        &mut stacks,
        stack_for_path(r"C:\Users\me\Downloads", &k),
        &k
    ));
    // A path entry that is the known folder too.
    let by_path = Stack {
        known: None,
        path: Some(r"C:\Users\me\Downloads".into()),
        sort: StackSort::default(),
        name: None,
    };
    assert!(!add_stack(&mut stacks, by_path, &k));
    assert!(add_stack(&mut stacks, stack_for_path(r"D:\Work", &k), &k));
    assert!(!add_stack(&mut stacks, stack_for_path(r"d:\work\", &k), &k));
    assert_eq!(stacks.len(), 2);
}

#[test]
fn build_gives_the_stack_and_bin_menus_with_their_context() {
    let s = Settings::default();
    let stack = build(
        Pending::Stack {
            anchor: anchor(),
            index: 0,
            name: "Downloads".into(),
        },
        &s,
        None,
        true,
    )
    .expect("builds");
    assert_eq!(stack.ctx, Ctx::Stack(s.dock.stacks[0].clone()));
    assert_eq!(stack.model, stack_menu("Downloads", s.dock.stacks[0].sort));
    // A stack that is not in the settings any more has no menu.
    assert!(build(
        Pending::Stack {
            anchor: anchor(),
            index: 9,
            name: "x".into()
        },
        &s,
        None,
        true
    )
    .is_none());
    let bin = build(
        Pending::Bin {
            anchor: anchor(),
            items: 0,
        },
        &s,
        None,
        true,
    )
    .expect("builds");
    assert_eq!(bin.ctx, Ctx::Bin);
    assert_eq!(bin.model, bin_menu(0));
    assert_eq!(bin.hands_over(), None);
}

#[test]
fn the_item_menu_opens_copies_and_recycles_the_item_it_was_made_for() {
    use std::path::PathBuf;
    let s = Settings::default();
    let m = item_menu();
    assert_eq!(
        labels(&m),
        [
            "Open",
            "Open with\u{2026}",
            "Show in Explorer",
            "-",
            "Copy",
            "Move to Recycle Bin"
        ]
    );
    let path = PathBuf::from(r"C:\Users\me\Downloads\a.png");
    let ctx = Ctx::StackItem(path.clone());
    assert_eq!(
        pick(id_of(&m, "Open"), &ctx, &s),
        Outcome::ItemOpen(path.clone())
    );
    assert_eq!(
        pick(id_of(&m, "Open with\u{2026}"), &ctx, &s),
        Outcome::ItemOpenWith(path.clone())
    );
    assert_eq!(
        pick(id_of(&m, "Show in Explorer"), &ctx, &s),
        Outcome::ItemShow(path.clone())
    );
    assert_eq!(
        pick(id_of(&m, "Copy"), &ctx, &s),
        Outcome::ItemCopy(path.clone())
    );
    assert_eq!(
        pick(id_of(&m, "Move to Recycle Bin"), &ctx, &s),
        Outcome::ItemTrash(path.clone())
    );
    // Only the item menu has these rows.
    for other in [
        Ctx::Bin,
        Ctx::Stack(Stack::of_known(KnownFolder::Music)),
        Ctx::DockEmpty,
        Ctx::Dbb,
    ] {
        assert_eq!(pick(Cmd::ItemCopy.id(), &other, &s), Outcome::None);
        assert_eq!(pick(Cmd::ItemTrash.id(), &other, &s), Outcome::None);
    }
    // The pending request builds that menu with the item's path as its context.
    let opened = build(
        Pending::StackItem {
            anchor: anchor(),
            path: path.clone(),
        },
        &s,
        None,
        true,
    )
    .expect("builds");
    assert_eq!(opened.ctx, ctx);
    assert_eq!(opened.model, m);
}
