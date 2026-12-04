//! LB1 gate 3, visibility: an uncloaked mirror (`--hide under`) must leave no trace on the
//! screen: no trail while the stage is dragged behind it.
//!
//! Probe R sits in the mirror's reach ring (outside the glass window, so only the mirror
//! covers it); probe A is on the real screen two rows further out, at the same x. On a
//! vertical-bar stage both read the same palette colour in every compositor frame, whatever
//! the mirror does behind the glass. The watcher counts the frames in which they differ
//! during a drag. Run it with the mirror (`--source mirror-backdrop --hide under`) and once
//! as the baseline (`--source snapshot`: no window in the ring): the counts must match.
//! The glass is in pass-through, whose window ends before the ring.

use std::time::Duration;

use crate::{
    selftest::{
        support::{analysis::probe_mismatches, watch::Watcher},
        Report, TestEnv,
    },
    stage::Script,
};

const DRAG_DX: i32 = 8;

pub fn run(env: &TestEnv) -> Report {
    let mut rep = Report::new("LB1 gate 3: no visible trail in the margin");
    let Some(stage) = env.stage.as_ref() else {
        return rep.abort("no stage window");
    };
    let below = env.probes.a.1 > env.layout.glass.y;
    let w = env.layout.window;
    let ring_y = if below { w.bottom() + 2 } else { w.y - 3 };
    let ring = (env.probes.a.0, ring_y);
    let region = env.layout.region;
    let inside_ring = ring_y >= region.y && ring_y < region.bottom();
    rep.line(format!(
        "ring probe R {ring:?} ({} the mirror region), real-screen probe A {:?}, source {}",
        if inside_ring { "inside" } else { "OUTSIDE" },
        env.probes.a,
        env.source_name
    ));
    let probes = vec![env.probe_local(ring), env.probe_local(env.probes.a)];
    let watcher = match Watcher::start(env.monitor, probes) {
        Ok(w) => w,
        Err(e) => return rep.abort(format!("frame watcher: {e}")),
    };
    env.sleep(600);
    env.registry.check("running");
    let runs = env.args.runs.min(10);
    stage.run(Script::Drag {
        runs,
        steps: env.args.steps,
        dx: DRAG_DX,
        gap: Duration::from_millis(150),
    });
    env.sleep(400);
    let frames = watcher.finish();
    if frames.len() < 8 {
        return rep.abort(format!("only {} watcher frames", frames.len()));
    }
    let (bad, total) = probe_mismatches(&frames, 0, 1);
    rep.check(
        "R and A show the same colour in every frame of the drag",
        inside_ring && bad == 0,
        format!("{bad} of {total} watcher frames differ ({runs} runs of {} steps)", env.args.steps),
    );
    rep
}
