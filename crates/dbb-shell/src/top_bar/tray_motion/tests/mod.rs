use super::*;

use crate::top_bar::compose::{self, Inputs, Measure};
use crate::top_bar::tray_row::TrayRow;
use dbb_win::text::TextStyle;

const ORIGIN: f32 = 400.0;
const PITCH: f32 = 32.0;
const SIDE: f32 = 18.0;
const CY: f32 = 18.0;

fn key(n: u32) -> IconKey {
    IconKey::Id {
        hwnd: 0x100 + n as isize,
        uid: n,
    }
}

fn icon(n: u32, cx: f32) -> Slot {
    Slot {
        elem: Elem::Icon(key(n)),
        cx,
        cy: CY,
        side: SIDE,
    }
}

/// An open row of the icons `ids`, left to right; the last is next to the chevron (centre `ORIGIN`), as `compose` places them.
fn open(ids: &[u32]) -> Option<Layout> {
    let n = ids.len();
    Some(Layout {
        open: true,
        origin: ORIGIN,
        pad: 7.0,
        base: ORIGIN - 15.0,
        slots: ids
            .iter()
            .enumerate()
            .map(|(i, id)| icon(*id, ORIGIN - 40.0 - (n - 1 - i) as f32 * PITCH))
            .collect(),
    })
}

fn closed() -> Option<Layout> {
    Some(Layout {
        open: false,
        origin: ORIGIN,
        pad: 7.0,
        base: ORIGIN - 15.0,
        slots: Vec::new(),
    })
}

/// A motion whose row is `layout`, at rest.
fn at_rest(layout: Option<Layout>) -> Motion {
    let mut m = Motion::default();
    assert_eq!(m.retarget(layout, true), Retarget::Snapped);
    m
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

fn pose(m: &Motion, id: u32) -> Pose {
    m.drawn()
        .expect("a run is on")
        .items
        .iter()
        .find(|s| s.elem == Elem::Icon(key(id)))
        .unwrap_or_else(|| panic!("icon {id} is not drawn"))
        .pose
}

fn chevron(m: &Motion) -> f32 {
    m.drawn().expect("a run is on").chevron
}

#[test]
fn the_first_layout_and_everything_with_motion_off_is_drawn_at_once() {
    let mut m = Motion::default();
    assert_eq!(m.retarget(open(&[1, 2]), true), Retarget::Snapped);
    assert!(!m.is_running() && m.drawn().is_none());
    // Motion off (Windows' "Animation effects"): an icon comes, the row closes, the row opens: no run ever starts.
    for to in [open(&[1, 2, 3]), closed(), open(&[1, 3])] {
        assert_eq!(m.retarget(to, false), Retarget::Snapped);
        assert!(!m.is_running() && m.drawn().is_none());
    }
    // And a run that was on is ended by it, not left half way.
    let mut m = at_rest(open(&[1]));
    assert!(matches!(
        m.retarget(open(&[1, 2]), true),
        Retarget::Started(_)
    ));
    m.set_progress(0.4);
    assert_eq!(m.retarget(open(&[1, 2, 3]), false), Retarget::Snapped);
    assert!(!m.is_running());
}

#[test]
fn the_same_layout_changes_nothing_and_a_move_of_what_is_there_is_drawn_at_once() {
    let mut m = at_rest(open(&[1, 2]));
    assert_eq!(m.retarget(open(&[1, 2]), true), Retarget::Same);
    // The battery's text got wider: the same icons, a few pixels over.
    let mut shifted = open(&[1, 2]).unwrap();
    for s in &mut shifted.slots {
        s.cx -= 7.0;
    }
    assert_eq!(m.retarget(Some(shifted), true), Retarget::Snapped);
    assert!(!m.is_running());
    // The row going away (the last icon left the bar, or the setting went off) is not animated either.
    assert_eq!(m.retarget(None, true), Retarget::Snapped);
    assert_eq!(m.retarget(open(&[1]), true), Retarget::Snapped);
}

#[test]
fn an_icon_that_comes_fades_in_and_grows_while_its_neighbours_slide_over() {
    let mut m = at_rest(open(&[1, 2]));
    let (old1, old2) = (ORIGIN - 72.0, ORIGIN - 40.0);
    assert_eq!(
        m.retarget(open(&[1, 2, 3]), true),
        Retarget::Started(LIST_DURATION)
    );
    // The first frame still shows the row as it was, and the new icon is not there yet.
    let new = pose(&m, 3);
    assert_eq!(
        (new.alpha, new.scale, new.cx),
        (0.0, ENTER_SCALE, ORIGIN - 40.0)
    );
    assert_eq!((pose(&m, 1).cx, pose(&m, 2).cx), (old1, old2));
    // Then it fades in and grows in its slot while the others slide left, each step further than the one before.
    let (mut last_alpha, mut last_cx, mut last_scale) = (0.0, old2, ENTER_SCALE);
    for step in 1..=9 {
        m.set_progress(step as f32 / 10.0);
        let (n, two) = (pose(&m, 3), pose(&m, 2));
        assert!(n.alpha > last_alpha && n.alpha < 1.0, "fading in");
        assert!(n.scale > last_scale && n.scale < 1.0, "growing");
        assert!(two.cx < last_cx && two.cx > ORIGIN - 72.0, "sliding over");
        assert_eq!(n.cx, ORIGIN - 40.0, "it grows where it will stay");
        (last_alpha, last_scale, last_cx) = (n.alpha, n.scale, two.cx);
    }
    m.set_progress(1.0);
    assert!(!m.is_running() && m.drawn().is_none(), "the layout stands");
}

#[test]
fn an_icon_that_goes_shrinks_and_fades_first_then_the_gap_closes() {
    let mut m = at_rest(open(&[1, 2, 3]));
    // Icon 2 (the middle one) goes: 1 slides right into its place, 3 stays.
    assert_eq!(
        m.retarget(open(&[1, 3]), true),
        Retarget::Started(LIST_DURATION)
    );
    let old1 = ORIGIN - 104.0;
    m.set_progress(0.2);
    let ghost = pose(&m, 2);
    assert!(ghost.alpha < 1.0 && ghost.alpha > 0.0 && ghost.scale < 1.0);
    assert_eq!(ghost.cx, ORIGIN - 72.0, "it shrinks where it is");
    assert_eq!(pose(&m, 1).cx, old1, "the gap has not begun to close");
    m.set_progress(0.55);
    assert_eq!(pose(&m, 2).alpha, 0.0, "gone");
    assert!(pose(&m, 1).cx > old1, "the gap is closing");
    m.set_progress(1.0);
    assert!(!m.is_running());
    // The slots: the icons that stay keep the index they have in the list, the one that leaves takes one after them.
    let mut m = at_rest(open(&[1, 2, 3]));
    m.retarget(open(&[1, 3]), true);
    let slot = |id| {
        m.drawn()
            .unwrap()
            .items
            .iter()
            .find(|s| s.elem == Elem::Icon(key(id)))
            .unwrap()
            .slot
    };
    assert_eq!((slot(1), slot(3), slot(2)), (0, 1, 2));
}

#[test]
fn showing_the_row_slides_the_icons_out_from_behind_the_chevron_nearest_first() {
    let mut m = at_rest(closed());
    assert_eq!(
        m.retarget(open(&[1, 2, 3]), true),
        Retarget::Started(TOGGLE_DURATION)
    );
    // Everything starts behind the chevron, invisible, and the chevron points left.
    for id in [1, 2, 3] {
        let p = pose(&m, id);
        assert_eq!((p.cx, p.alpha, p.scale), (ORIGIN, 0.0, ENTER_SCALE));
    }
    assert_eq!(chevron(&m), 0.0);
    // The icon nearest the chevron (3) starts first, the farthest (1) last.
    m.set_progress(0.1);
    assert!(pose(&m, 3).alpha > 0.0 && pose(&m, 3).cx < ORIGIN);
    assert_eq!(pose(&m, 2).alpha, 0.0);
    m.set_progress(0.25);
    assert!(pose(&m, 3).alpha > pose(&m, 2).alpha && pose(&m, 2).alpha > pose(&m, 1).alpha);
    assert!(pose(&m, 2).cx < ORIGIN && pose(&m, 1).cx == ORIGIN);
    // The chevron turns on the way and is `›` at the end.
    m.set_progress(0.5);
    assert!(chevron(&m) > 0.0 && chevron(&m) < 1.0);
    m.set_progress(0.999);
    assert!(near(chevron(&m), 1.0));
    assert!(pose(&m, 1).alpha > 0.99);
    m.set_progress(1.0);
    assert!(!m.is_running());
}

#[test]
fn hiding_the_row_goes_backwards_farthest_first_into_the_chevron() {
    let mut m = at_rest(open(&[1, 2, 3]));
    assert_eq!(
        m.retarget(closed(), true),
        Retarget::Started(TOGGLE_DURATION)
    );
    assert_eq!(chevron(&m), 1.0);
    // The farthest icon (1) leaves first; the one next to the chevron (3) is still where it was.
    m.set_progress(0.1);
    assert!(pose(&m, 1).alpha < 1.0);
    assert_eq!(pose(&m, 3).alpha, 1.0);
    assert_eq!(pose(&m, 3).cx, ORIGIN - 40.0);
    m.set_progress(0.999);
    for id in [1, 2, 3] {
        let p = pose(&m, id);
        assert!(
            p.alpha < 0.01 && near(p.cx, ORIGIN),
            "icon {id} is behind the chevron"
        );
    }
    assert!(near(chevron(&m), 0.0));
    m.set_progress(1.0);
    assert!(!m.is_running());
}

#[test]
fn every_move_ends_with_the_run() {
    let rows = [open(&[1, 2]), open(&[1, 2, 3]), open(&[2, 3]), closed()];
    for from in &rows {
        for to in &rows {
            let (from, to) = (from.as_ref().unwrap(), to.as_ref().unwrap());
            let toggled = from.open != to.open;
            let run = plan(&Drawn::rest(from), toggled, to);
            for mv in &run.moves {
                assert!(mv.delay >= 0.0 && mv.span > 0.0 && mv.delay + mv.span <= 1.0 + 1e-5);
            }
            let end = run.at(1.0);
            assert!(near(end.chevron, if to.open { 1.0 } else { 0.0 }));
            for s in &end.items {
                match to.slots.iter().find(|t| t.elem == s.elem) {
                    Some(t) => assert!(near(s.pose.cx, t.cx) && near(s.pose.alpha, 1.0)),
                    None => assert!(near(s.pose.alpha, 0.0), "what is not in the layout is gone"),
                }
            }
        }
    }
}

#[test]
fn a_new_target_during_a_run_starts_from_what_is_drawn() {
    let mut m = at_rest(open(&[1, 2]));
    m.retarget(open(&[1, 2, 3]), true);
    m.set_progress(0.5);
    let before = m.drawn().unwrap().clone();
    assert!(matches!(
        m.retarget(open(&[1, 2, 3, 4]), true),
        Retarget::Started(_)
    ));
    for id in [1, 2, 3] {
        let (a, b) = (
            before
                .items
                .iter()
                .find(|s| s.elem == Elem::Icon(key(id)))
                .unwrap()
                .pose,
            pose(&m, id),
        );
        assert!(
            near(a.cx, b.cx) && near(a.alpha, b.alpha) && near(a.scale, b.scale),
            "icon {id} does not jump"
        );
    }
    assert_eq!(pose(&m, 4).alpha, 0.0);
    // The same for the row's own toggle: a second click on the chevron turns the run back from where it is.
    let mut m = at_rest(closed());
    m.retarget(open(&[1, 2]), true);
    m.set_progress(0.5);
    let turned = chevron(&m);
    assert!(matches!(m.retarget(closed(), true), Retarget::Started(_)));
    assert!(near(chevron(&m), turned));
    m.set_progress(1.0);
    assert!(!m.is_running());
}

#[test]
fn a_run_that_is_on_follows_a_layout_that_only_moves_what_is_there() {
    let mut m = at_rest(open(&[1, 2]));
    m.retarget(open(&[1, 2, 3]), true);
    m.set_progress(0.3);
    // The same icons, shifted: the run goes on toward the new places instead of snapping.
    let mut shifted = open(&[1, 2, 3]).unwrap();
    for s in &mut shifted.slots {
        s.cx -= 7.0;
    }
    assert!(matches!(
        m.retarget(Some(shifted), true),
        Retarget::Started(_)
    ));
    assert!(m.is_running());
}

#[test]
fn the_icons_are_out_of_the_pointers_reach_only_while_the_row_moves() {
    for item in [Item::TrayIcon(0), Item::TrayIcon(7), Item::TrayMore] {
        assert!(live(item, false));
        assert!(
            !live(item, true),
            "{item:?} is not clicked or hovered mid-slide"
        );
    }
    // The chevron stays where it is, so a second click turns the run back; the other items are not the row's.
    for item in [
        Item::Tray,
        Item::Logo,
        Item::AppName,
        Item::Clock,
        Item::Bell,
        Item::Volume,
        Item::Network,
        Item::Battery,
    ] {
        assert!(live(item, true) && live(item, false));
    }
}

#[test]
fn the_slots_of_leaving_icons_do_not_meet_those_of_the_icons_that_stay() {
    let ids: Vec<u32> = (1..=MAX_INLINE as u32).collect();
    let others: Vec<u32> = (101..101 + MAX_INLINE as u32).collect();
    let mut m = at_rest(open(&ids));
    m.retarget(open(&others), true);
    let mut slots: Vec<usize> = m.drawn().unwrap().items.iter().map(|s| s.slot).collect();
    assert_eq!(slots.len(), 2 * MAX_INLINE);
    slots.sort_unstable();
    slots.dedup();
    assert_eq!(slots.len(), 2 * MAX_INLINE, "no two share a picture slot");
    assert!(slots.iter().all(|s| *s < MAX_SLOTS));
}

struct Fake;

impl Measure for Fake {
    fn image(&self, text: &str, _: TextStyle) -> Option<[i32; 2]> {
        Some([text.chars().count() as i32 * 7 + 4, 16])
    }
}

fn view(n: u32) -> IconView {
    IconView {
        key: key(n),
        hwnd: 0x100 + n as isize,
        uid: n,
        version: 4,
        callback_msg: 0x400 + n,
        tip: String::new(),
        show_tip: false,
        image: None,
        pid: 0,
    }
}

fn inputs(tray: Option<TrayRow>) -> Inputs {
    Inputs {
        window_w: 900,
        strip_h: 37,
        dpi: 96,
        name: None,
        title: None,
        clock: "12:00".into(),
        bell: true,
        volume: None,
        display: false,
        microphone: None,
        network: None,
        bluetooth: None,
        keyboard: None,
        stats: None,
        battery: None,
        tray,
        media: None,
    }
}

#[test]
fn the_layout_of_a_frame_is_its_icons_in_list_order_next_to_the_chevron() {
    let icons: Vec<IconView> = (1..=3).map(view).collect();
    let row = |expanded| {
        let frame = compose::compose(&inputs(Some(TrayRow { expanded, icons: 3 })), &Fake);
        layout_of(&frame, &icons).expect("a row")
    };
    let open = row(true);
    assert!(open.open);
    let elems: Vec<Elem> = open.slots.iter().map(|s| s.elem.clone()).collect();
    assert_eq!(
        elems,
        (1..=3).map(|n| Elem::Icon(key(n))).collect::<Vec<_>>()
    );
    assert!(open.slots.windows(2).all(|w| w[0].cx < w[1].cx));
    assert!(open
        .slots
        .iter()
        .all(|s| s.cx < open.origin && s.side == 18.0));
    // Collapsed: the chevron alone.
    let shut = row(false);
    assert!(!shut.open && shut.slots.is_empty());
    assert_eq!(shut.origin, open.origin, "the chevron never moves");
    // No tray row, no layout.
    let frame = compose::compose(&inputs(None), &Fake);
    assert_eq!(layout_of(&frame, &icons), None);
}

mod neighbours;
