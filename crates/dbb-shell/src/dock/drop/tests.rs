use super::*;
use crate::dock::items::{self, Item, Slot};
use crate::dock::layout::{self, Params};
use dbb_config::{Dock, Stack};

/// The slots of a dock with Start, `pins` pinned apps, a divider and one running app, the trailing group of `stacks`
/// stacks and the bin (`items::with_trailing`), at rest at 96 dpi: the slots, the params and the kinds.
fn dock(pins: usize, stacks: usize, bin: bool) -> (Vec<Slot>, Params, Slots) {
    let item = |i: usize| Slot::Item(Item::stack(i, None, format!("s{i}")));
    let mut slots = vec![Slot::Item(Item::start())];
    slots.extend((0..pins).map(item));
    slots.push(Slot::Divider);
    slots.push(item(99));
    let stacks: Vec<Stack> = (0..stacks)
        .map(|_| Stack::of_known(dbb_config::KnownFolder::Downloads))
        .collect();
    let slots = items::with_trailing(slots, &stacks, bin);
    let params = Params::new(&Dock::default(), 96);
    let kinds: Vec<_> = slots.iter().map(Slot::kind).collect();
    let rest = layout::rest(&params, &kinds);
    (slots, params, rest)
}

fn glass_at(left: i32, rest: &Slots) -> Rect {
    Rect {
        left,
        top: 1300,
        right: left + rest.total.round() as i32,
        bottom: 1379,
    }
}

fn bin_index(slots: &[Slot]) -> Option<usize> {
    slots
        .iter()
        .position(|s| s.item().is_some_and(|i| i.key == items::BIN_KEY))
}

#[test]
fn the_bin_zone_is_its_slot_widened_by_half_a_gap_and_as_tall_as_the_glass() {
    let (slots, p, rest) = dock(2, 1, true);
    let bin = bin_index(&slots).unwrap();
    assert_eq!(bin, slots.len() - 1, "the bin is the last slot");
    let glass = glass_at(400, &rest);
    let z = bin_zone(glass, &rest, p.gap, bin).unwrap();
    assert_eq!((z.top, z.bottom), (1300, 1379));
    let (left, width) = (rest.left[bin], rest.width[bin]);
    assert!(z.left <= glass.left + left.floor() as i32);
    assert!(z.right >= glass.left + (left + width).ceil() as i32);
    // Not wider than the slot and the two half gaps, rounded outward.
    assert!(z.right - z.left <= (width + p.gap).ceil() as i32 + 2);
    // The stack before it is not the bin's: the zones meet halfway across the gap.
    let before = bin - 1;
    let stack_right = glass.left + (rest.left[before] + rest.width[before]).ceil() as i32;
    assert!(
        z.left >= stack_right,
        "no overlap with the stack icon: {z:?} {stack_right}"
    );
}

#[test]
fn the_zone_answers_bin_inside_and_nothing_outside_on_every_edge() {
    let (slots, p, rest) = dock(1, 2, true);
    let bin = bin_index(&slots).unwrap();
    let glass = glass_at(-1200, &rest);
    let zones = input_zones(Some(glass), &rest, p.gap, Some(bin));
    let z = bin_zone(glass, &rest, p.gap, bin).unwrap();
    let (mid_x, mid_y) = ((z.left + z.right) / 2, (z.top + z.bottom) / 2);
    assert_eq!(zones.at(mid_x, mid_y), Some(ZoneKind::Bin));
    assert_eq!(
        zones.at(z.left, z.top),
        Some(ZoneKind::Bin),
        "left and top edges belong to it"
    );
    assert_eq!(zones.at(z.right, mid_y), None, "the right edge does not");
    assert_eq!(zones.at(mid_x, z.bottom), None, "nor the bottom edge");
    assert_eq!(zones.at(z.left - 1, mid_y), None);
    assert_eq!(
        zones.at(mid_x, z.top - 1),
        None,
        "above the glass is not the dock"
    );
    // A dock on a monitor left of the primary one has negative coordinates: they work as any.
    assert!(z.right < 0);
}

#[test]
fn the_zone_follows_the_dock_to_another_place_and_size() {
    let (slots, p, rest) = dock(1, 1, true);
    let bin = bin_index(&slots).unwrap();
    let (a, b) = (glass_at(100, &rest), glass_at(2660, &rest));
    let (za, zb) = (
        bin_zone(a, &rest, p.gap, bin).unwrap(),
        bin_zone(b, &rest, p.gap, bin).unwrap(),
    );
    assert_eq!(zb.left - za.left, 2560, "the other monitor");
    // With a pinned app more the glass is wider, centred again by the caller: the slot is further right of the glass edge.
    let (more_slots, _, more) = dock(2, 1, true);
    let more_bin = bin_index(&more_slots).unwrap();
    assert!(more.left[more_bin] > rest.left[bin]);
}

#[test]
fn a_dock_without_the_bin_or_not_placed_has_no_zone() {
    let (slots, p, rest) = dock(1, 1, false);
    assert_eq!(bin_index(&slots), None);
    let glass = glass_at(0, &rest);
    assert!(input_zones(Some(glass), &rest, p.gap, None)
        .zones
        .is_empty());
    let (slots, p, rest) = dock(1, 1, true);
    let bin = bin_index(&slots);
    assert!(
        input_zones(None, &rest, p.gap, bin).zones.is_empty(),
        "before the first layout"
    );
    assert!(
        bin_zone(glass_at(0, &rest), &rest, p.gap, 99).is_none(),
        "a slot that is not there"
    );
}

#[test]
fn the_bin_is_alone_in_its_group_when_there_are_no_stacks() {
    let (slots, p, rest) = dock(1, 0, true);
    let bin = bin_index(&slots).unwrap();
    assert!(
        matches!(slots[bin - 1], Slot::Divider),
        "the divider of the trailing group"
    );
    let z = input_zones(Some(glass_at(0, &rest)), &rest, p.gap, Some(bin));
    assert_eq!(z.zones.len(), 1);
}

#[test]
fn the_trigger_reveals_over_its_whole_band_and_only_while_it_is_shown() {
    let band = Rect {
        left: 900,
        top: 1432,
        right: 1700,
        bottom: 1440,
    };
    let zones = trigger_zones(Some(band));
    assert_eq!(zones.at(900, 1432), Some(ZoneKind::Reveal));
    assert_eq!(zones.at(1699, 1439), Some(ZoneKind::Reveal));
    assert_eq!(zones.at(1700, 1439), None);
    assert_eq!(zones.at(1000, 1431), None);
    assert!(
        trigger_zones(None).zones.is_empty(),
        "a hidden trigger answers nothing"
    );
    let empty = Rect {
        left: 5,
        top: 5,
        right: 5,
        bottom: 9,
    };
    assert!(trigger_zones(Some(empty)).zones.is_empty());
}

#[test]
fn the_queue_keeps_the_order_and_the_window_of_each_event_and_empties_when_taken() {
    let _ = take();
    let (input, trigger) = (notify(11), notify(22));
    input(DropEvent::Enter);
    trigger(DropEvent::Enter);
    input(DropEvent::Over {
        x: 1,
        y: 2,
        kind: Some(ZoneKind::Bin),
    });
    trigger(DropEvent::Leave);
    let got = take();
    assert_eq!(
        got.iter().map(|t| t.window).collect::<Vec<_>>(),
        [11, 22, 11, 22]
    );
    assert_eq!(got[0].event, DropEvent::Enter);
    assert_eq!(got[3].event, DropEvent::Leave);
    assert!(take().is_empty());
}
