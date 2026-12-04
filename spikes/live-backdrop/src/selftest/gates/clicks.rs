//! LB1 gate 3, input: a scripted click (`SendInput`) in the margins of the glass reaches the
//! stage window below.
//!
//! Four points at the probe column, from the bar outwards (below a top bar, above a dock):
//!
//! 1. inside the glass shape: the glass takes the click (expected NOT to reach the stage;
//!    reported, not judged);
//! 2. in the glass window's draw margin, outside the shape;
//! 3. in the mirror's reach ring, outside the glass window (only a mirror covers it);
//! 4. outside every window of ours (control: the stage must get it).
//!
//! For each point the test records which window `WindowFromPoint` finds and whether the
//! stage's click counter moved. Points 2 to 4 must reach the stage. The cursor is put back.

use std::thread;
use std::time::Duration;

use crate::{
    harness::os::{click_at, cursor_pos, set_cursor_pos, window_at},
    selftest::{Report, TestEnv},
    stage,
};

/// Clicks sent at each point.
const CLICKS_PER_POINT: u32 = 5;

pub fn run(env: &TestEnv) -> Report {
    let mut rep = Report::new("LB1 gate 3: click-through to the stage");
    let Some(stage_win) = env.stage.as_ref().map(|s| s.hwnd()) else {
        return rep.abort("no stage window");
    };
    env.sleep(600);
    env.registry.check("running");

    let g = env.layout.glass;
    let w = env.layout.window;
    let x = env.probes.b.0;
    let below = env.probes.a.1 > g.y;
    let edge = |glass_edge: i32, out: i32| if below { glass_edge + out } else { glass_edge - out };
    let g_edge = if below { g.bottom() } else { g.y };
    let w_edge = if below { w.bottom() } else { w.y };
    let r_edge = if below {
        env.layout.region.bottom()
    } else {
        env.layout.region.y
    };
    // Outermost first: a click that something swallows must not disturb the next one.
    // Rows 2 px inside each zone, so a click that lands one pixel off still counts for it.
    let points = [
        ("outside every window of ours (control)", env.probes.a.1, true, true),
        (
            "mirror reach ring, outside the glass window",
            edge(w_edge, if below { 2 } else { 3 }),
            true,
            true,
        ),
        (
            "glass window margin, outside the shape",
            edge(g_edge, if below { 2 } else { 3 }),
            true,
            true,
        ),
        ("inside the glass shape", env.probes.b.1, false, false),
    ];
    rep.line(format!(
        "probe column x {x}; glass edge y {g_edge}, glass window edge y {w_edge}, mirror region edge y {r_edge}; stage hwnd 0x{stage_win:X}"
    ));

    let saved = cursor_pos();
    for (label, y, must_reach, judged) in points {
        // One `SendInput` call moves the cursor and clicks: a hand on the real mouse (the owner
        // may be using it while the spike is tested) cannot take it off the point in between.
        let hit = window_at(x, y).unwrap_or(0);
        let before = stage::clicks();
        // Five clicks: a hand on the real mouse, or a program that holds the mouse capture,
        // can swallow some of them; the point passes when any reaches the stage.
        let mut sent = true;
        for _ in 0..CLICKS_PER_POINT {
            sent &= click_at(x, y);
            thread::sleep(Duration::from_millis(60));
        }
        let reached_n = stage::clicks() - before;
        let reached = reached_n > 0;
        let placed = true;
        let now = cursor_pos();
        let who = if hit == stage_win {
            " (the stage)"
        } else if Some(hit) == env.registry.find("input") {
            " (the glass input window)"
        } else if Some(hit) == env.registry.find("glass") {
            " (the glass window itself)"
        } else if Some(hit) == env.registry.find("mirror") {
            " (the mirror)"
        } else {
            ""
        };
        let line = format!(
            "{label} (y {y}): WindowFromPoint 0x{hit:X}{who}, {CLICKS_PER_POINT} clicks sent {sent} (cursor afterwards {now:?}), {reached_n} reached the stage",
        );
        if judged {
            // Both must agree: the system hit test (`WindowFromPoint` skips layered
            // transparent windows like the real hit test) and the click itself.
            let hit_ok = (hit == stage_win) == must_reach;
            let click_ok = placed && sent && reached == must_reach;
            rep.check(label, hit_ok && click_ok, line);
        } else {
            rep.line(format!("  [info] {line}"));
        }
    }
    if let Some((cx, cy)) = saved {
        set_cursor_pos(cx, cy);
    }
    rep
}
