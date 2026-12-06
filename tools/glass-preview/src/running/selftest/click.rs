//! The click check of `--snapshot`: real input at the transparent frame and on the glass, judged
//! when the probe thread of `click_check` is done, at the default look and at appearance 1; then
//! the Escape probe.

use std::time::Instant;

use dbb_glass::Shape;
use dbb_win::clock::dwm_flush;
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};

use crate::{
    app::{quit, UserEvent},
    click_check,
    gfx::stage_px,
    running::{
        selftest::snapshot::{fail_snapshot, SnapPhase, ESCAPE_TIMEOUT},
        Running,
    },
    win,
};

/// The two looks the click check runs at: the default stage frame and the widest one (the
/// frame that was the problem: up to 139 px of transparent window).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ClickStage {
    Default,
    Tinted,
}

/// What the app did with the synthetic drag and wheel of the click check, noted by the input
/// handlers and judged when the probe thread is done. Positions are glass centres (the wheel
/// resizes around the centre, so the centre is what a drag moves).
#[derive(Default)]
pub(in crate::running) struct ClickAudit {
    label: String,
    drag_delta: (i32, i32),
    centre_before: (i32, i32),
    glass_before: [f32; 2],
    radius_before: f32,
    /// Glass size right after the wheel notch was handled.
    pub(in crate::running) glass_after_wheel: Option<[f32; 2]>,
    /// Glass centre when the left button was released after the drag.
    pub(in crate::running) centre_at_release: Option<(i32, i32)>,
}

impl Running {
    /// The probe points for the bubble as it is now.
    pub(super) fn click_plan(&self) -> Result<click_check::Plan, String> {
        let rect = win::raw_window_rect(&self.bubble.window).ok_or("no bubble window rect")?;
        let stage = stage_px(&self.settings) as i32;
        Ok(click_check::Plan::new(
            rect,
            stage,
            &Shape::from_params(&self.settings.glass),
        ))
    }

    /// Self-test: starts the probe thread of `click_check` at the current look: real clicks at
    /// the transparent frame must reach a window of another thread under the bubble, real
    /// input on the glass must reach the input window. The mouse moves for about a second.
    pub(super) fn begin_click_check(&mut self, label: &str) -> Result<(), String> {
        let plan = self.click_plan()?;
        if !self.check_hit_points(label) {
            fail_snapshot();
        }
        self.click_audit = Some(ClickAudit {
            label: label.to_string(),
            drag_delta: plan.drag_delta,
            centre_before: self.glass_centre(),
            glass_before: self.settings.glass.size_px,
            radius_before: self.settings.glass.corner_radius_px,
            ..Default::default()
        });
        outln!(
            "click check ({label}): stage {} px, window {:?}; {} frame points and the glass centre get real clicks (the mouse moves for a moment)",
            stage_px(&self.settings),
            plan.window,
            plan.stage_points.len()
        );
        let proxy = self.proxy.clone();
        click_check::spawn(plan, move |report| {
            let _ = proxy.send_event(UserEvent::ClickCheckDone(report));
        });
        Ok(())
    }

    /// Self-test: the probe thread is done. Judge what the app did with the drag and the wheel,
    /// put the bubble back, and go on: the tinted look next, then the proofs and Escape.
    pub(crate) fn on_click_check_done(
        &mut self,
        el: &ActiveEventLoop,
        report: click_check::Report,
    ) -> Result<(), String> {
        let (Some(audit), Some(stage)) = (
            self.click_audit.take(),
            self.snapshot.as_ref().map(|s| s.click_stage),
        ) else {
            return Ok(());
        };
        judge_click_check(&audit, &report);

        let proxy = self.proxy.clone();
        self.restore_glass(&audit, &proxy)?;

        match stage {
            ClickStage::Default => {
                // The widest stage frame: appearance 1 (139 px of transparent window).
                if let Some(snap) = self.snapshot.as_mut() {
                    snap.click_stage = ClickStage::Tinted;
                    snap.old_appearance = self.settings.glass.appearance;
                }
                self.settings.glass.appearance = 1.0;
                self.apply_settings(&proxy)?;
                dwm_flush();
                dwm_flush();
                if let Err(e) = self.begin_click_check("appearance 1") {
                    errln!("snapshot failed: {e}");
                    fail_snapshot();
                    quit(el, format_args!("self-test failed: {e}"));
                }
            }
            ClickStage::Tinted => {
                if let Some(snap) = self.snapshot.as_mut() {
                    self.settings.glass.appearance = snap.old_appearance;
                    snap.phase = SnapPhase::Done;
                }
                self.apply_settings(&proxy)?;
                dwm_flush();
                dwm_flush();
                if let Err(e) = self.finish_snapshot_frozen() {
                    errln!("snapshot failed: {e}");
                    fail_snapshot();
                }
                self.begin_escape_probe();
            }
        }
        Ok(())
    }

    /// Puts the glass back after a click check.
    fn restore_glass(
        &mut self,
        audit: &ClickAudit,
        proxy: &EventLoopProxy<UserEvent>,
    ) -> Result<(), String> {
        // Put the glass back: size and radius first (the window resizes around its centre),
        // then the centre.
        self.settings.glass.size_px = audit.glass_before;
        self.settings.glass.corner_radius_px = audit.radius_before;
        self.apply_settings(proxy)?;
        let [w, h] = self.window_size();
        self.place_bubble(
            (
                audit.centre_before.0 - (w / 2) as i32,
                audit.centre_before.1 - (h / 2) as i32,
            ),
            None,
        );
        Ok(())
    }

    /// Self-test, last step: click the glass for the focus and press Escape; the app must end by
    /// it (`input_event` reports and quits), or `snapshot_wake` fails the test at the deadline.
    fn begin_escape_probe(&mut self) {
        let Some(rect) = win::raw_window_rect(&self.bubble.window) else {
            fail_snapshot();
            return;
        };
        if let Some(snap) = self.snapshot.as_mut() {
            snap.phase = SnapPhase::Escape {
                deadline: Instant::now() + ESCAPE_TIMEOUT,
            };
        }
        click_check::spawn_escape(((rect.0 + rect.2) / 2, (rect.1 + rect.3) / 2));
    }
}

/// Judges what the app did with the clicks, the drag and the wheel; a failure fails the test.
fn judge_click_check(audit: &ClickAudit, report: &click_check::Report) {
    for p in &report.probes {
        outln!("  {} -> {}", p.what, if p.ok { "PASS" } else { "FAIL" });
    }
    let want = (
        audit.centre_before.0 + audit.drag_delta.0,
        audit.centre_before.1 + audit.drag_delta.1,
    );
    let drag_ok = audit.centre_at_release == Some(want);
    outln!(
        "  the drag moved the glass: centre {:?} -> {:?}, wanted {:?} -> {}",
        audit.centre_before,
        audit.centre_at_release,
        want,
        if drag_ok { "PASS" } else { "FAIL" }
    );
    let wheel_ok = audit
        .glass_after_wheel
        .is_some_and(|s| s[0] > audit.glass_before[0] && s[1] > audit.glass_before[1]);
    outln!(
        "  the wheel notch grew the glass: {:?} -> {:?} -> {}",
        audit.glass_before,
        audit.glass_after_wheel,
        if wheel_ok { "PASS" } else { "FAIL" }
    );
    let ok = report.ok() && drag_ok && wheel_ok;
    outln!(
        "click check ({}): {}",
        audit.label,
        if ok {
            "PASS (the frame lets clicks through to another program's window; the glass takes the click, the wheel and the drag)"
        } else {
            "FAIL"
        }
    );
    if !ok {
        fail_snapshot();
    }
}
