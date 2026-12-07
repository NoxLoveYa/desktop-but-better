//! Measurement (ignored test): what the drag of a window costs the tracker while the union cull has left a window out.
//!
//! Own windows on the secondary monitor, as in the parent module: `A` repaints under the opaque `B` and `C` that cover the
//! region together (so `A` is culled), `D` is an opaque window beside the region whose shadow reaches it (so it is in the
//! list and hides nothing there). A real [`ThumbTracker`] on a mirror-kind window is driven with the location events a
//! drag makes (one `SetWindowPos` of 1 px and one event each); `stats.rebuilds` and `stats.busy_ns` say what it cost.
//!
//! `cargo test -p dbb-win --lib capture::spike::cull::drag -- --ignored --nocapture`

use std::sync::{atomic::Ordering, Arc};

use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::DestroyWindow};

use super::{move_to, per_monitor_aware, pump, window, Spec};
use crate::{
    backdrop::{
        geometry::Region,
        mirror_window::create_hidden_window,
        options::MirrorOptions,
        tracker::{ThumbTracker, TrackerShared},
        win_events::{Event, Kind},
    },
    clock::qpc_100ns,
    monitor::secondary_monitor,
};

/// Steps of a drag.
const STEPS: i32 = 100;

/// What the tracker counted over one drag.
struct Drag {
    rebuilds: u64,
    moves: u64,
    busy_ms: f64,
}

fn send(tracker: &mut ThumbTracker, kind: Kind, hwnd: isize) {
    tracker.handle(Event::Window {
        kind,
        hwnd,
        at: qpc_100ns(),
    });
}

/// The counters of `shared` before and after `drag`.
fn counted(shared: &TrackerShared, drag: impl FnOnce()) -> Drag {
    let s = &shared.stats;
    let read = || {
        (
            s.rebuilds.load(Ordering::Relaxed),
            s.moves.load(Ordering::Relaxed),
            s.busy_ns.load(Ordering::Relaxed),
        )
    };
    let before = read();
    drag();
    let after = read();
    Drag {
        rebuilds: after.0 - before.0,
        moves: after.1 - before.1,
        busy_ms: (after.2 - before.2) as f64 / 1e6,
    }
}

/// `STEPS` steps of a drag of `h`: it goes to `at(step)` and the tracker hears its location event.
fn drag(tracker: &mut ThumbTracker, h: HWND, at: impl Fn(i32) -> (i32, i32)) {
    for i in 0..STEPS {
        let (x, y) = at(i);
        move_to(h, x, y);
        send(tracker, Kind::Location, h.0 as isize);
    }
}

impl Drag {
    fn print(&self, what: &str) {
        println!(
            "[drag] {what}, {STEPS} steps: {} new lists, {} thumbnail moves, {:.2} ms busy",
            self.rebuilds, self.moves, self.busy_ms
        );
    }
}

#[test]
#[ignore = "opens windows on the secondary monitor; run by hand"]
fn a_drag_of_a_window_that_hides_nothing_makes_no_new_list() {
    per_monitor_aware();
    let Some(mon) = secondary_monitor() else {
        println!("[drag] no secondary monitor: nothing measured");
        return;
    };
    let popup = |x, y, w, h, colour, animated| {
        window(Spec {
            x: mon.x + x,
            y: mon.y + y,
            w,
            h,
            colour,
            animated,
            framed: false,
        })
    };
    let a = popup(50, 150, 700, 400, 0x30_8040, true);
    let b = popup(100, 200, 300, 300, 0x20_20C0, false);
    let c = popup(380, 200, 300, 300, 0xC0_4020, false);
    // Beside the region (x 300 to 500): its frame ends at 299, its shadow reaches into the region.
    let d = popup(250, 250, 49, 49, 0x40_C0C0, false);
    let region = Region {
        x: mon.x + 300,
        y: mon.y + 300,
        w: 200,
        h: 100,
    };
    let dest = create_hidden_window(region).expect("mirror window");
    pump(300);
    let ours: Vec<isize> = [a, b, c, d].iter().map(|h| h.0 as isize).collect();
    let options = MirrorOptions {
        window_filter: Some(Arc::new(move |h| ours.contains(&h))),
        ..MirrorOptions::default()
    };
    let shared = Arc::new(TrackerShared::new(region));
    let mut tracker = ThumbTracker::new(
        dest.0 as isize,
        vec![],
        region,
        shared.clone(),
        options,
        240,
    );
    let shown = shared.last_list.lock().unwrap().len();
    let registered = shared.stats.thumbs.load(Ordering::Relaxed);
    println!("[drag] {registered} thumbnails of A, B, C, D, {shown} shown (3: A is culled, registered but hidden)");
    assert_eq!((registered, shown), (4, 3), "A is culled");
    // D moves down the region's side, one pixel a step.
    let result = counted(&shared, || {
        drag(&mut tracker, d, |i| (mon.x + 250, mon.y + 250 + i + 1))
    });
    result.print("D (in the list, hides nothing), by program");
    assert_eq!(result.rebuilds, 0, "D hides nothing: no new list");
    // B hides A: each step may uncover it.
    let result = counted(&shared, || {
        drag(&mut tracker, b, |i| {
            (mon.x + 100, mon.y + 200 + (i + 1) % 2)
        })
    });
    result.print("B (hides A), by program");
    assert_eq!(result.rebuilds, STEPS as u64, "each step may uncover A");
    // The same in a move or size loop: one list at the start, none per step, one at the end.
    let result = counted(&shared, || {
        send(&mut tracker, Kind::MoveSizeStart, b.0 as isize);
        drag(&mut tracker, b, |i| {
            (mon.x + 100, mon.y + 200 + (i + 1) % 2)
        });
        send(&mut tracker, Kind::MoveSizeEnd, b.0 as isize);
    });
    result.print("B (hides A), in a move loop");
    assert_eq!(result.rebuilds, 2, "one list at the start, one at the end");
    drop(tracker);
    // SAFETY: our own windows, destroyed on the thread that made them.
    unsafe {
        for h in [a, b, c, d, dest] {
            let _ = DestroyWindow(h);
        }
    }
}
