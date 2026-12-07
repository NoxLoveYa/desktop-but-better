//! The cull's path through the tracker, on windows that are registered for real with a mirror-kind window far from every
//! monitor (the windows are never shown, so `rebuild` lists nothing: lists are made by hand with `install`).

use std::sync::{atomic::Ordering, Arc};

use windows::Win32::Foundation::HWND;

use super::super::{
    tests::{destroy, move_to, parked, send},
    Command, ThumbTracker, TrackerShared,
};
use crate::backdrop::{
    anim::{Animation, Kind as AnimKind},
    fidelity::CullTrace,
    geometry::Region,
    mirror_window::create_hidden_window,
    options::MirrorOptions,
    thumbs::Posing,
    win_events::{Event, Kind},
    windows_set::{frame_bounds, window_rect, Behind, WinEntry},
};

const REGION: Region = Region {
    x: 20_000,
    y: 20_000,
    w: 100,
    h: 50,
};

/// A tracker on a real mirror window, with no real window near its region.
struct Scene {
    tracker: ThumbTracker,
    shared: Arc<TrackerShared>,
    mirror: HWND,
}

impl Scene {
    fn new(windows: &[isize]) -> Self {
        let mirror = create_hidden_window(REGION).expect("a mirror window");
        let shared = Arc::new(TrackerShared::new(REGION));
        // The windows exist before the tracker, as they do in life: it knows where they are.
        let mut tracker = ThumbTracker::new(
            mirror.0 as isize,
            vec![],
            REGION,
            shared.clone(),
            MirrorOptions::default(),
            60,
        );
        tracker.clock = None;
        tracker.rects = windows
            .iter()
            .filter_map(|&h| window_rect(h).map(|r| (h, r)))
            .collect();
        Self {
            tracker,
            shared,
            mirror,
        }
    }

    fn rebuilds(&self) -> u64 {
        self.shared.stats.rebuilds.load(Ordering::Relaxed)
    }

    /// The list: windows bottom to top, the ones in `culled` hidden by `covers`.
    fn list(&self, order: &[isize], culled: &[isize], covers: &[isize]) -> Behind {
        let entry = |hwnd: isize| WinEntry {
            hwnd,
            rect: window_rect(hwnd).expect("a rectangle"),
            culled: culled.contains(&hwnd),
        };
        let frame = |h: isize| frame_bounds(h).or_else(|| window_rect(h)).expect("a frame");
        Behind {
            entries: order.iter().map(|&h| entry(h)).collect(),
            order: order.to_vec(),
            cull: CullTrace {
                covers: covers.iter().map(|&h| (h, frame(h))).collect(),
            },
        }
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        self.tracker.handle(Event::Command(Command::Pause.code()));
        destroy(self.mirror.0 as isize);
    }
}

/// A window of the scene: never shown, 50 by 50, at the region's corner.
fn at_region() -> isize {
    parked(REGION.x + 10, REGION.y + 10)
}

#[test]
fn a_culled_window_stays_registered_and_is_shown_by_a_property_update() {
    let a = at_region();
    let mut s = Scene::new(&[a]);
    let entry = |culled| WinEntry {
        hwnd: a,
        rect: window_rect(a).expect("a rectangle"),
        culled,
    };
    let set = &mut s.tracker.set;
    assert_eq!(set.apply(&[entry(true)], &Posing::none()), 1);
    assert!(set.contains(a) && set.is_culled(a));
    assert!(
        set.info(a).is_none(),
        "nothing of it shows, nothing animates it"
    );
    assert_eq!(
        set.apply(&[entry(false)], &Posing::none()),
        0,
        "shown without a new registration"
    );
    assert!(!set.is_culled(a) && set.info(a).is_some());
    destroy(a);
}

#[test]
fn a_cover_that_starts_hiding_lists_what_it_hid_at_once() {
    let (a, w) = (at_region(), at_region());
    let mut s = Scene::new(&[a, w]);
    // `a` is registered but hidden under the cover `w`.
    let found = s.list(&[a, w], &[a], &[w]);
    s.tracker.install(found, 0);
    assert_eq!(s.tracker.set.windows().collect::<Vec<_>>(), vec![a, w]);
    assert!(s.tracker.set.is_culled(a) && !s.tracker.set.is_culled(w));
    // `w` hides: the animation keeps its thumbnail; the list no longer has it, and nothing hides `a`.
    let rect = window_rect(w).expect("a rectangle");
    s.tracker.animator.start(Animation {
        hwnd: w,
        kind: AnimKind::Hide,
        t0: 0,
        rect,
        dpi_scale: 1.0,
        under: vec![a],
        from: None,
        visible: None,
        button: None,
    });
    let before = s.rebuilds();
    let mut found = s.list(&[a], &[], &[]);
    found.order = vec![a, w];
    s.tracker.install(found, 0);
    assert!(!s.tracker.dirty, "the list is not held back");
    assert_eq!(s.rebuilds(), before + 1);
    assert!(!s.tracker.set.is_culled(a), "`a` shows from this list on");
    assert_eq!(
        s.tracker.set.windows().collect::<Vec<_>>(),
        vec![a, w],
        "no thumbnail was registered again"
    );
    destroy(a);
    destroy(w);
}

/// A hide of `w` that is running, with `under` the windows below it.
fn hiding(s: &mut Scene, w: isize, under: Vec<isize>) {
    s.tracker.animator.start(Animation {
        hwnd: w,
        kind: AnimKind::Hide,
        t0: 0,
        rect: window_rect(w).expect("a rectangle"),
        dpi_scale: 1.0,
        under,
        from: None,
        visible: None,
        button: None,
    });
}

fn registered(s: &Scene) -> u64 {
    s.shared.stats.registered.load(Ordering::Relaxed)
}

#[test]
fn a_culled_window_that_leaves_registers_nothing_above_it_again() {
    let (a, b, w) = (at_region(), at_region(), at_region());
    let mut s = Scene::new(&[a, b, w]);
    let found = s.list(&[a, b, w], &[a], &[w]);
    s.tracker.install(found, 0);
    hiding(&mut s, w, vec![b, a]);
    let before = registered(&s);
    // `a` is gone (closed while culled): `w`, leaving, keeps its thumbnail and so does `b`.
    let found = s.list(&[b, w], &[], &[]);
    assert!(s.tracker.install(found, 0));
    assert!(!s.tracker.dirty, "the list is not held back");
    assert_eq!(s.tracker.set.windows().collect::<Vec<_>>(), vec![b, w]);
    assert_eq!(registered(&s), before, "nothing was registered again");
    for h in [a, b, w] {
        destroy(h);
    }
}

#[test]
fn minimising_every_window_keeps_the_cover_that_fades_and_drops_the_culled_ones() {
    let (a, b, w) = (at_region(), at_region(), at_region());
    let mut s = Scene::new(&[a, b, w]);
    let found = s.list(&[a, b, w], &[a, b], &[w]);
    s.tracker.install(found, 0);
    hiding(&mut s, w, vec![b, a]);
    let before = registered(&s);
    // Nothing is listed any more; the fading `w` is merged back.
    let found = s.list(&[], &[], &[]);
    assert!(s.tracker.install(found, 0));
    assert_eq!(s.tracker.set.windows().collect::<Vec<_>>(), vec![w]);
    assert_eq!(registered(&s), before);
    for h in [a, b, w] {
        destroy(h);
    }
}

#[test]
fn a_reorder_under_a_fading_cover_is_held_back_but_shows_what_it_uncovers() {
    let (n, x, c) = (at_region(), at_region(), at_region());
    let mut s = Scene::new(&[n, x, c]);
    let found = s.list(&[n, x, c], &[n, x], &[c]);
    s.tracker.install(found, 0);
    assert!(s.tracker.set.is_culled(n) && s.tracker.set.is_culled(x));
    hiding(&mut s, c, vec![x, n]);
    let before = (s.rebuilds(), registered(&s));
    // `c` fades, `n` came to the top: the new order would register `c` again.
    let found = s.list(&[x, c, n], &[], &[]);
    assert!(!s.tracker.install(found, 0));
    assert!(s.tracker.dirty, "the list waits for the end of the fade");
    assert_eq!((s.rebuilds(), registered(&s)), before);
    assert_eq!(
        s.tracker.set.windows().collect::<Vec<_>>(),
        vec![n, x, c],
        "the old order stays"
    );
    assert!(
        !s.tracker.set.is_culled(n) && !s.tracker.set.is_culled(x),
        "both show at once, in their old slots"
    );
    for h in [n, x, c] {
        destroy(h);
    }
}

#[test]
fn a_culled_window_is_not_asked_for_its_size_until_it_is_shown() {
    let a = at_region();
    let mut s = Scene::new(&[a]);
    let entry = |culled| WinEntry {
        hwnd: a,
        rect: window_rect(a).expect("a rectangle"),
        culled,
    };
    let set = &mut s.tracker.set;
    set.apply(&[entry(true)], &Posing::none());
    // A window that was never shown has no picture: DWM gives the placeholder, which only a query finds.
    assert!(!set.is_placeholder(a), "not asked while culled");
    set.apply(&[entry(false)], &Posing::none());
    assert!(set.is_placeholder(a), "asked when it stops being culled");
    destroy(a);
}

#[test]
fn a_resync_forgets_a_move_size_loop_that_ended_unseen() {
    let a = at_region();
    let mut s = Scene::new(&[a]);
    s.tracker.sizing.insert(a);
    s.tracker.handle(Event::Resync);
    assert!(s.tracker.sizing.is_empty(), "no loop runs in its thread");
    destroy(a);
}

#[test]
fn a_cover_that_turns_out_to_have_a_placeholder_makes_a_list_again() {
    let (a, w) = (at_region(), at_region());
    let mut s = Scene::new(&[a, w]);
    // The first list counts `w` as a cover. The second is what the OS gives once `w` is a placeholder: it is no cover.
    let mut lists = vec![s.list(&[a, w], &[a], &[w]), s.list(&[a, w], &[], &[])].into_iter();
    let before = s.rebuilds();
    s.tracker
        .rebuild_with(&mut |_| lists.next().expect("no third list"));
    // A window that was never shown has no picture: DWM gives the placeholder, known once registered.
    assert!(s.tracker.set.is_placeholder(w), "the premise of the test");
    assert_eq!(s.rebuilds(), before + 2, "the list was made again");
    assert!(
        !s.tracker.cull.is_cover(w),
        "the new list does not count it"
    );
    assert!(!s.tracker.set.is_culled(a));
    destroy(a);
    destroy(w);
}

#[test]
fn the_location_event_of_a_cover_makes_a_new_list_and_that_of_another_window_only_moves() {
    let (a, w, d) = (at_region(), at_region(), at_region());
    let mut s = Scene::new(&[a, w, d]);
    let found = s.list(&[a, d, w], &[a], &[w]);
    s.tracker.install(found, 0);
    let (rebuilds, moves) = (s.rebuilds(), s.shared.stats.moves.load(Ordering::Relaxed));
    // `d` is listed and hides nothing: one thumbnail moves.
    move_to(d, REGION.x + 12, REGION.y + 10);
    send(&mut s.tracker, Kind::Location, d);
    assert_eq!(
        s.rebuilds(),
        rebuilds,
        "no new list for a window that hid nothing"
    );
    assert_eq!(s.shared.stats.moves.load(Ordering::Relaxed), moves + 1);
    // `w` hid `a` and moves: the new list is what shows `a`.
    move_to(w, REGION.x + 14, REGION.y + 10);
    send(&mut s.tracker, Kind::Location, w);
    assert_eq!(s.rebuilds(), rebuilds + 1, "a cover that moved");
    destroy(a);
    destroy(w);
    destroy(d);
}

#[test]
fn a_culled_window_that_moves_makes_a_new_list() {
    let (a, w) = (at_region(), at_region());
    let mut s = Scene::new(&[a, w]);
    let found = s.list(&[a, w], &[a], &[w]);
    s.tracker.install(found, 0);
    let before = s.rebuilds();
    move_to(a, REGION.x + 12, REGION.y + 10);
    send(&mut s.tracker, Kind::Location, a);
    assert_eq!(
        s.rebuilds(),
        before + 1,
        "it may have left its hiding place"
    );
    destroy(a);
    destroy(w);
}

#[test]
fn a_cover_that_was_not_registered_and_leaves_the_region_makes_a_new_list() {
    let (a, w) = (at_region(), at_region());
    let mut s = Scene::new(&[a, w]);
    // The registration of `w` failed: it hides `a`, and is in no set.
    s.tracker.cull = s.list(&[], &[], &[w]).cull;
    assert!(!s.tracker.set.contains(w));
    let before = s.rebuilds();
    move_to(w, REGION.x + 30_000, REGION.y + 30_000);
    send(&mut s.tracker, Kind::Location, w);
    assert_eq!(s.rebuilds(), before + 1, "`a` shows now");
    // Also when its old place is not known.
    s.tracker.cull = s.list(&[], &[], &[w]).cull;
    s.tracker.rects.remove(&w);
    move_to(w, REGION.x + 40_000, REGION.y + 40_000);
    send(&mut s.tracker, Kind::Location, w);
    assert_eq!(s.rebuilds(), before + 2);
    destroy(a);
    destroy(w);
}
