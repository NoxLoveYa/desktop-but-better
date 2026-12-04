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

use super::{Report, TestEnv};
use crate::{
    stage,
    sys::win::{click_left, cursor_pos, set_cursor_pos, window_at},
};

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
    let points = [
        ("outside every window of ours (control)", env.probes.a.1, true, true),
        (
            "mirror reach ring, outside the glass window",
            edge(w_edge, if below { 1 } else { 2 }),
            true,
            true,
        ),
        (
            "glass window margin, outside the shape",
            edge(g_edge, if below { 1 } else { 2 }),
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
        set_cursor_pos(x, y);
        thread::sleep(Duration::from_millis(60));
        let hit = window_at(x, y);
        let before = stage::clicks();
        let sent = click_left();
        thread::sleep(Duration::from_millis(120));
        let reached = stage::clicks() > before;
        let line = format!(
            "{label} (y {y}): WindowFromPoint 0x{hit:X}{}, click sent {sent}, reached the stage {reached}",
            if hit == stage_win { " (the stage)" } else { "" }
        );
        if judged {
            rep.check(label, sent && reached == must_reach, line);
        } else {
            rep.line(format!("  [info] {line}"));
        }
    }
    if let Some((cx, cy)) = saved {
        set_cursor_pos(cx, cy);
    }
    rep
}
