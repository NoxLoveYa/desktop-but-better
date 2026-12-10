use super::super::apps::*;
use super::*;

fn devices() -> Vec<Device> {
    DEFAULTS.iter().map(|(n, k, d)| device(n, *k, *d)).collect()
}

fn names() -> Names {
    Names::new(|s| Some(format!("resolved {s}")))
}

fn groups(rows: &[AppRow]) -> Vec<(&str, &str)> {
    rows.iter()
        .map(|r| (r.key.group.as_str(), r.key.device_id.as_str()))
        .collect()
}

#[test]
fn rows_on_the_current_output_come_first_then_active_then_by_name_and_the_system_sounds_last() {
    let mixer = [
        row("system", "Speakers", 0.4, false),
        row("zoom", "Headset", 0.5, true),
        row("steam", "Speakers", 0.5, false),
        row("discord", "Speakers", 0.5, true),
        row("Chrome", "Speakers", 0.5, true),
    ];
    let rows = rows_of(&mixer, Some("id-Speakers"), &devices(), &mut names());
    assert_eq!(
        groups(&rows),
        [
            ("Chrome", "id-Speakers"),
            ("discord", "id-Speakers"),
            ("steam", "id-Speakers"),
            ("zoom", "id-Headset"),
            ("system", "id-Speakers"),
        ],
        "the current output's active rows by name, its inactive ones, the other output's, the system sounds"
    );
}

#[test]
fn only_the_system_sounds_of_the_current_output_are_listed() {
    let mixer = [
        row("system", "Headset", 0.4, false),
        row("system", "Speakers", 0.4, false),
        row("system", "Monitor", 0.4, false),
    ];
    let rows = rows_of(&mixer, Some("id-Speakers"), &devices(), &mut names());
    assert_eq!(groups(&rows), [("system", "id-Speakers")]);
    assert_eq!(
        (rows[0].name.as_str(), rows[0].system, rows[0].icon.clone()),
        ("System sounds", true, None)
    );
    // No current output: no system sounds row at all.
    assert!(rows_of(&mixer, None, &devices(), &mut names()).is_empty());
}

#[test]
fn a_row_on_another_output_is_tagged_with_its_short_name() {
    let d = devices();
    assert_eq!(
        tag_of("id-Headset", Some("id-Speakers"), &d).as_deref(),
        Some("on Headset")
    );
    assert_eq!(tag_of("id-Speakers", Some("id-Speakers"), &d), None);
    assert_eq!(
        tag_of("id-Gone", Some("id-Speakers"), &d),
        None,
        "an output the list does not know"
    );
    let mixer = [
        row("discord", "Headset", 0.9, true),
        row("spotify", "Speakers", 0.7, true),
    ];
    let rows = rows_of(&mixer, Some("id-Speakers"), &d, &mut names());
    let tags: Vec<_> = rows.iter().map(|r| r.on.as_deref()).collect();
    assert_eq!(tags, [None, Some("on Headset")]);
    // With the headset as the current output the tags turn round.
    let rows = rows_of(&mixer, Some("id-Headset"), &d, &mut names());
    let tags: Vec<_> = rows.iter().map(|r| r.on.as_deref()).collect();
    assert_eq!(tags, [None, Some("on Speakers")]);
}

#[test]
fn the_tag_uses_the_description_not_the_adapter() {
    let d = Device {
        id: "id-h".into(),
        name: "Headphones (Arctis Nova 7)".into(),
        desc: "Headset".into(),
        adapter: Some("Arctis Nova 7".into()),
        ..Device::default()
    };
    assert_eq!(short_name(&d), "Headset");
}

#[test]
fn a_name_is_the_session_name_a_loaded_resource_string_or_the_apps() {
    let mut n = names();
    let mut r = row("spotify", "Speakers", 0.5, true);
    assert_eq!(
        n.of(&r),
        "Spotify",
        "the image's name, as the dock gives it"
    );
    r.display_name = Some("  Game Title ".into());
    assert_eq!(n.of(&r), "Game Title");
    r.display_name = Some("@%SystemRoot%\\x.dll,-12".into());
    assert_eq!(n.of(&r), "resolved @%SystemRoot%\\x.dll,-12");
    // A resource string that gives nothing counts as none.
    let mut none = Names::new(|_| None);
    assert_eq!(none.of(&r), "Spotify");
    r.display_name = Some("   ".into());
    assert_eq!(n.of(&r), "Spotify");
    r.image = None;
    r.aumid = Some("Vendor.Product_abc!App".into());
    assert_eq!(n.of(&r), "Product");
    r.aumid = None;
    assert_eq!(n.of(&r), "App", "nothing to name it from");
}

#[test]
fn a_resource_string_is_loaded_once() {
    use std::cell::Cell;
    thread_local!(static LOADS: Cell<u32> = const { Cell::new(0) });
    let mut n = Names::new(|_| {
        LOADS.with(|l| l.set(l.get() + 1));
        Some("Name".into())
    });
    let mut r = row("x", "Speakers", 0.5, true);
    r.display_name = Some("@a.dll,-1".into());
    n.of(&r);
    n.of(&r);
    assert_eq!(LOADS.with(Cell::get), 1);
}

#[test]
fn the_icon_is_drawn_from_the_aumid_and_the_image() {
    let mut r = row("spotify", "Speakers", 0.5, true);
    r.aumid = Some("Spotify.App".into());
    let rows = rows_of(&[r], Some("id-Speakers"), &devices(), &mut names());
    let t = rows[0].icon.clone().unwrap();
    assert_eq!(t.aumid.as_deref(), Some("Spotify.App"));
    assert_eq!(t.path.as_deref(), Some(r"c:\apps\spotify.exe"));
    let mut r = row("x", "Speakers", 0.5, true);
    r.image = Some("  ".into());
    let rows = rows_of(&[r], Some("id-Speakers"), &devices(), &mut names());
    assert_eq!(rows[0].icon, None);
}

fn k(group: &str) -> RowKey {
    key(group, "Speakers")
}

#[test]
fn the_first_order_is_the_fresh_one() {
    let new = [k("b"), k("a"), k("system")];
    assert_eq!(merge(&[], &new, false), new);
}

#[test]
fn rows_keep_their_places_and_a_new_app_goes_last_before_the_system_sounds() {
    let old = [k("a"), k("b"), k("system")];
    // The fresh order has them the other way round and a new app in the middle.
    let new = [k("system"), k("c"), k("b"), k("a")];
    assert_eq!(
        merge(&old, &new, false),
        [k("a"), k("b"), k("c"), k("system")]
    );
    // Without system sounds the new one is simply last.
    assert_eq!(merge(&[k("a")], &[k("b"), k("a")], false), [k("a"), k("b")]);
    // A new system sounds row (the output changed) is last, whatever else is new.
    let moved = key("system", "Headset");
    let merged = merge(&[k("a"), k("system")], &[k("a"), moved.clone()], false);
    assert_eq!(merged, [k("a"), moved]);
}

#[test]
fn a_new_system_sounds_row_takes_the_place_of_the_old_one() {
    let moved = key("system", "Headset");
    let old = [k("a"), k("system"), k("b")];
    // The pointer holds the order: the old row would stay, and the new one must not be a second one.
    let held = merge(&old, &[k("a"), k("b"), moved.clone()], true);
    assert_eq!(held, [k("a"), moved.clone(), k("b")]);
    assert_eq!(held.iter().filter(|x| x.group == "system").count(), 1);
    // The pointer is out: the old one closes up and the new one is last.
    assert_eq!(
        merge(&old, &[k("a"), k("b"), moved.clone()], false),
        [k("a"), k("b"), moved]
    );
}

#[test]
fn a_row_that_ended_stays_while_the_pointer_is_on_the_section_and_closes_up_after() {
    let old = [k("a"), k("b"), k("c")];
    let new = [k("a"), k("c")];
    assert_eq!(
        merge(&old, &new, true),
        old,
        "the pointer is there: nothing moves under it"
    );
    assert_eq!(
        merge(&old, &new, false),
        new,
        "the pointer is out: the rows close up"
    );
    // Still no row moves when a new one comes while the pointer holds the order.
    assert_eq!(
        merge(&old, &[k("a"), k("d")], true),
        [k("a"), k("b"), k("c"), k("d")]
    );
}

#[test]
fn a_frozen_row_that_ended_is_marked_gone_and_comes_back_fresh() {
    let fresh = rows_of(
        &[
            row("a", "Speakers", 0.5, true),
            row("b", "Speakers", 0.6, true),
        ],
        Some("id-Speakers"),
        &devices(),
        &mut names(),
    );
    let shown = freeze(&[k("a"), k("b")], &fresh, &[]);
    assert!(shown.iter().all(|r| !r.gone));
    let only_a: Vec<AppRow> = fresh[..1].to_vec();
    let kept = freeze(&[k("a"), k("b")], &only_a, &shown);
    assert_eq!(groups(&kept), [("a", "id-Speakers"), ("b", "id-Speakers")]);
    assert!(!kept[0].gone && kept[1].gone);
    assert_eq!(kept[1].percent(), 60, "what it showed last");
    // A row with neither a fresh nor a shown copy is dropped.
    assert!(freeze(&[k("zzz")], &fresh, &shown).is_empty());
    // It came back.
    assert!(!freeze(&[k("a"), k("b")], &fresh, &kept)[1].gone);
}

#[test]
fn when_apps_overflow_the_system_sounds_keeps_its_row() {
    let mixer: Vec<Row> = ["a", "b", "c", "d"]
        .iter()
        .map(|g| row(g, "Speakers", 0.5, true))
        .chain([row("system", "Speakers", 0.4, false)])
        .collect();
    let rows = rows_of(&mixer, Some("id-Speakers"), &devices(), &mut names());
    assert_eq!(rows.len(), 5);
    let few = shown(&rows, 3);
    assert_eq!(
        few.iter().map(|r| r.key.group.as_str()).collect::<Vec<_>>(),
        ["a", "b", "system"]
    );
    assert_eq!(shown(&rows, 5).len(), 5);
    assert_eq!(shown(&rows, 9).len(), 5);
    let no_system = &rows[..4];
    assert_eq!(shown(no_system, 2).len(), 2);
    assert!(shown(&rows, 0).is_empty());
}
