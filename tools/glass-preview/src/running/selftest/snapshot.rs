//! `--snapshot`: the state machine of the self-test (settle, click check, proofs, Escape), its
//! timeouts and the baseline and probe helpers.

use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use dbb_win::clock::dwm_flush;
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};

use crate::{
    app::{quit, UserEvent},
    running::{selftest::click::ClickStage, Backdrop, Running},
    settings::Card,
};

/// Default mode: the baseline is the first backdrop, grabbed before the bubble was ever on
/// screen. The bubble is shown and rendered twice, then the refresh path (hide, grab, show) is
/// run several times with each hide method; every refreshed backdrop must equal the baseline
/// (bubble absent), a control grab with the bubble visible must not (the test can see it),
/// and the display affinity of both windows must be `WDA_NONE`.
///
/// `--live`: the older flow. Baseline with the bubble hidden, show it, restart the live
/// capture, and require the same.
pub(in crate::running) struct Snapshot {
    pub(super) path: PathBuf,
    live_flow: bool,
    pub(in crate::running) phase: SnapPhase,
    pub(in crate::running) baseline: Option<Backdrop>,
    renders_after_show: u32,
    started: Instant,
    /// Which look the click check is running at (default flow).
    pub(super) click_stage: ClickStage,
    /// The Appearance value to put back after the tinted click check.
    pub(super) old_appearance: f32,
}

#[derive(PartialEq, Eq)]
pub(in crate::running) enum SnapPhase {
    /// Shown, waiting for two rendered frames and the DWM to settle.
    Rendering {
        settle_until: Option<Instant>,
    },
    /// Live flow: capture restarted, waiting for its first frame.
    Final,
    /// Default flow: the click check (probe thread with real input) is running.
    Clicks,
    /// Default flow, last step: Escape is pressed over the glass; the app must quit by it.
    Escape {
        deadline: Instant,
    },
    Done,
}

const SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(60);
/// How long Escape may take to end the app in the self-test.
pub(super) const ESCAPE_TIMEOUT: Duration = Duration::from_secs(3);
pub(crate) static SNAPSHOT_FAILED: AtomicBool = AtomicBool::new(false);

impl Snapshot {
    pub(in crate::running) fn new(path: PathBuf, live_flow: bool) -> Self {
        Self {
            path,
            live_flow,
            phase: SnapPhase::Rendering { settle_until: None },
            baseline: None,
            renders_after_show: 0,
            started: Instant::now(),
            click_stage: ClickStage::Default,
            old_appearance: 0.5,
        }
    }
}

pub(in crate::running) fn fail_snapshot() {
    SNAPSHOT_FAILED.store(true, Ordering::SeqCst);
}

impl Running {
    /// Live flow: a rect arrived. In the final phase this is the proof frame.
    pub(in crate::running) fn snapshot_on_live_capture(
        &mut self,
        el: &ActiveEventLoop,
    ) -> Result<(), String> {
        let Some(snap) = self.snapshot.as_mut() else {
            return Ok(());
        };
        if snap.live_flow && snap.phase == SnapPhase::Final {
            let result = self.finish_snapshot_live();
            if let Some(snap) = self.snapshot.as_mut() {
                snap.phase = SnapPhase::Done;
            }
            result?;
            quit(el, "self-test finished (live flow)");
        }
        Ok(())
    }

    pub(in crate::running) fn snapshot_on_render(&mut self) {
        if let Some(snap) = self.snapshot.as_mut() {
            if let SnapPhase::Rendering { settle_until } = &mut snap.phase {
                snap.renders_after_show += 1;
                if snap.renders_after_show >= 2 && settle_until.is_none() {
                    *settle_until = Some(Instant::now() + Duration::from_millis(600));
                } else if snap.renders_after_show < 2 {
                    // An idle bubble draws once; the self-test wants two real frames.
                    self.bubble.window.request_redraw();
                }
            }
        }
    }

    /// Deadline handling for the self-test: run the proof once the bubble has been on screen
    /// for a moment, and give up after the timeout.
    pub(in crate::running) fn snapshot_wake(
        &mut self,
        el: &ActiveEventLoop,
        proxy: &EventLoopProxy<UserEvent>,
    ) -> Option<Instant> {
        let snap = self.snapshot.as_mut()?;
        let now = Instant::now();
        let deadline = snap.started + SNAPSHOT_TIMEOUT;
        if snap.phase != SnapPhase::Done && now > deadline {
            errln!("snapshot failed: timed out (no backdrop or no rendered frames)");
            fail_snapshot();
            quit(el, "self-test timed out");
            return None;
        }
        match snap.phase {
            SnapPhase::Rendering {
                settle_until: Some(t),
            } if t <= now => {
                if snap.live_flow {
                    // A fresh live session delivers a new first frame, with the bubble visible.
                    snap.phase = SnapPhase::Final;
                    if let Err(e) = self.start_live(proxy) {
                        errln!("snapshot failed: {e}");
                        fail_snapshot();
                        quit(el, format_args!("self-test failed: {e}"));
                    }
                } else {
                    // Default flow: first the click check at the default look (the app
                    // continues in `on_click_check_done`), then the proofs, then Escape.
                    snap.phase = SnapPhase::Clicks;
                    if let Err(e) = self.begin_click_check("default look") {
                        errln!("snapshot failed: {e}");
                        fail_snapshot();
                        quit(el, format_args!("self-test failed: {e}"));
                    }
                }
                Some(deadline)
            }
            SnapPhase::Rendering {
                settle_until: Some(t),
            } => Some(t.min(deadline)),
            SnapPhase::Escape { deadline: esc } => {
                if now >= esc {
                    outln!("escape check: FAIL (Escape pressed over the glass did not quit the app within {} s)", ESCAPE_TIMEOUT.as_secs());
                    fail_snapshot();
                    snap.phase = SnapPhase::Done;
                    quit(el, "self-test: Escape did not quit the app");
                    None
                } else {
                    Some(esc.min(deadline))
                }
            }
            SnapPhase::Done => None,
            _ => Some(deadline),
        }
    }

    pub(super) fn snapshot_baseline(&self) -> Result<Backdrop, String> {
        let b = self
            .snapshot
            .as_ref()
            .and_then(|s| s.baseline.as_ref())
            .ok_or("no baseline backdrop")?;
        Ok(Backdrop {
            bgra: b.bgra.clone(),
            size: b.size,
        })
    }

    /// Draws the bubble as a solid magenta window and puts a frame of it on the screen, so
    /// that a grab containing the bubble is full of magenta. The look of the desktop does not
    /// matter, which makes the check immune to a moving desktop (video, game, animations).
    pub(super) fn show_probe(&mut self, on: bool) {
        self.settings.card = if on { Card::Probe } else { Card::Off };
        self.applied.card = self.settings.card;
        self.restore_backdrop();
        self.bubble.scene.sync(&self.gfx, &self.settings);
        self.render_bubble();
        // Let DWM compose the new frame before anyone grabs the screen.
        dwm_flush();
        dwm_flush();
    }
}
