use super::cover::placed_view;
use super::*;
use crate::dock::autohide::Machine;
use crate::dock::items::Special;
use crate::dock::layout;
use dbb_config::{KnownFolder, Stack};
use dbb_win::ole::ZoneKind;

/// The shared items of a dock with the Start button, two pinned apps, `stacks` stacks and the bin when `bin`.
fn with_group(stacks: usize, bin: bool) -> Shared {
    let mut sh = shared(&["c:\\a.exe", "c:\\b.exe"]);
    sh.settings.start_button = true;
    sh.settings.stacks = (0..stacks)
        .map(|_| Stack::of_known(KnownFolder::Downloads))
        .collect();
    sh.settings.recycle_bin = bin;
    sh.rebuild();
    sh
}

/// A placed view (`strip_left`: its monitor's left edge) that took the items of `sh`.
fn placed_with(sh: &Shared, strip_left: i32) -> View {
    let mut v = placed_view(strip_left);
    v.settings = Dock {
        space: DockSpace::Autohide,
        ..sh.settings.clone()
    };
    assert!(v.sync_items(sh));
    v.geom = Some(geometry(&v.settings, 96, &v.kinds, 2542.0));
    v
}

/// The centre of slot `i` of `v` at rest, screen pixels.
fn centre_of(v: &View, i: usize) -> (i32, i32) {
    let (g, glass) = (v.geom.unwrap(), v.rest_glass().unwrap());
    let rest = layout::rest(&g.params, &v.kinds);
    (
        glass.left + rest.centre(i).round() as i32,
        (glass.top + glass.bottom) / 2,
    )
}

#[test]
fn the_stacks_and_the_bin_follow_the_apps_after_a_divider_of_their_own() {
    let sh = with_group(2, true);
    let k = keys(&sh);
    assert_eq!(&k[k.len() - 3..], ["dbb:stack:0", "dbb:stack:1", "dbb:bin"]);
    let first = sh.slots.len() - 3;
    assert!(matches!(sh.slots[first - 1], Slot::Divider));
    // The settings turn each part off.
    assert_eq!(keys(&with_group(0, true)).last().unwrap(), "dbb:bin");
    assert!(!keys(&with_group(1, false)).contains(&"dbb:bin".to_string()));
    assert_eq!(
        keys(&with_group(0, false)).len(),
        3,
        "start and two pins only"
    );
    // The pinned part is untouched by the group (the reorder and the drag count the pins before it).
    let v = placed_with(&sh, 0);
    assert_eq!(v.pinned_count(), 2);
    assert_eq!(v.pinned_keys(), keys(&with_group(0, false))[1..]);
}

#[test]
fn the_bin_zone_is_over_the_bin_slot_at_rest_and_nowhere_else() {
    let sh = with_group(1, true);
    let v = placed_with(&sh, 0);
    let bin = v.bin_slot().expect("the bin");
    assert_eq!(bin, v.slots.len() - 1);
    let zones = v.drop_zones();
    let (x, y) = centre_of(&v, bin);
    assert_eq!(zones.at(x, y), Some(ZoneKind::Bin));
    // Not Start, not a pinned icon, not the stack next to it.
    for other in [0, 1, bin - 1] {
        let (x, y) = centre_of(&v, other);
        assert_eq!(zones.at(x, y), None, "slot {other}");
    }
    // Above the glass is the raised icons' place, not the zone.
    let glass = v.rest_glass().unwrap();
    assert_eq!(zones.at(x, glass.top - 1), None);
}

#[test]
fn the_zone_follows_the_dock_to_its_monitor_and_its_layout() {
    let sh = with_group(1, true);
    let (here, there) = (placed_with(&sh, 0), placed_with(&sh, 2560));
    let (a, b) = (
        centre_of(&here, here.bin_slot().unwrap()),
        centre_of(&there, there.bin_slot().unwrap()),
    );
    assert_eq!(b.0 - a.0, 2560);
    assert_eq!(there.drop_zones().at(b.0, b.1), Some(ZoneKind::Bin));
    assert_eq!(
        there.drop_zones().at(a.0, a.1),
        None,
        "the other monitor's dock is not here"
    );
    // Another stack in front of the bin: the glass is wider (and centred again), the bin slot is elsewhere, the zone follows.
    let wider = placed_with(&with_group(3, true), 0);
    let c = centre_of(&wider, wider.bin_slot().unwrap());
    assert_eq!(wider.drop_zones().at(c.0, c.1), Some(ZoneKind::Bin));
    assert_ne!(c.0, a.0);
}

#[test]
fn a_dock_without_the_bin_or_not_placed_answers_nothing() {
    let sh = with_group(1, false);
    let v = placed_with(&sh, 0);
    assert_eq!(v.bin_slot(), None);
    assert!(v.drop_zones().zones.is_empty());
    let mut unplaced = placed_with(&with_group(1, true), 0);
    unplaced.strip = None;
    assert!(
        unplaced.drop_zones().zones.is_empty(),
        "before the first layout"
    );
}

#[test]
fn a_drag_over_the_dock_is_the_cursor_for_the_autohide_rule_and_ends_with_the_drag() {
    let mut v = placed_with(&with_group(1, true), 0);
    v.ah = Some(Machine::new(true));
    assert!(!v.is_over());
    // The drag enters the dock's input window (2 in the tests): the hidden dock comes up as for a cursor.
    assert!(v.set_drag(2, true));
    assert!(v.is_over());
    let over = v.is_over();
    let out = v.ah.as_mut().unwrap().over(over);
    assert_eq!(out.slide, Some(autohide::SHOWN));
    v.ah.as_mut().unwrap().done();
    // It leaves (or the drop ended): the leave time starts, as for a cursor that went.
    assert!(v.set_drag(2, false));
    assert!(!v.is_over());
    let over = v.is_over();
    let out = v.ah.as_mut().unwrap().over(over);
    assert_eq!(out.timer, autohide::Timer::Arm);
}

#[test]
fn a_drag_leaving_does_not_let_go_while_the_cursor_or_the_trigger_still_holds_the_dock() {
    let mut v = placed_with(&with_group(1, true), 0);
    v.set_drag(2, true);
    v.state.inside = true;
    v.set_drag(2, false);
    assert!(v.is_over(), "the cursor is on the dock");
    v.state.inside = false;
    v.trigger_over = true;
    assert!(v.is_over(), "the cursor is on the trigger");
    v.trigger_over = false;
    assert!(!v.is_over());
}

#[test]
fn a_drag_over_another_dock_or_a_window_that_is_none_of_ours_changes_nothing() {
    let mut v = placed_with(&with_group(1, true), 0);
    assert!(!v.set_drag(99, true));
    assert!(!v.is_over());
    // No trigger window in the tests: its slot cannot be set either.
    assert!(v.trigger.is_none());
    assert_eq!(v.drag_over, [false, false]);
}

#[test]
fn only_stacks_and_the_bin_have_their_own_pictures() {
    let sh = with_group(1, true);
    let item = |i: usize| sh.slots[i].item().unwrap();
    let (start, pin) = (0, 1);
    assert!(
        sh.special_image(item(start), 56).is_none(),
        "the Start glyph is drawn by the dock"
    );
    assert!(
        sh.special_image(item(pin), 56).is_none(),
        "an app comes from its target"
    );
    let stack = sh.slots.len() - 2;
    assert_eq!(item(stack).special, Special::Stack(0));
    assert!(
        matches!(sh.special_image(item(stack), 56), Some(None)),
        "the folder's picture is asked of the cache and is not ready yet"
    );
    // The bin without a state yet (no worker in the tests): its own slot, no picture, nothing guessed.
    assert!(matches!(
        sh.special_image(item(sh.slots.len() - 1), 56),
        Some(None)
    ));
}
