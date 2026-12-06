//! The proofs of `--snapshot` that look at the app's own state: hit points, scheme, stage size
//! and the layers demo plans.

use dbb_win::window::{hwnd_value, window_from_point};

use crate::{
    gfx::{stage_px, window_size},
    report::yes_no,
    running::Running,
};

impl Running {
    /// The window rect inside the backdrop that holds the glass itself.
    pub(super) fn glass_rect(&self) -> (u32, u32, u32, u32) {
        let g = self.settings.glass_size();
        let stage = stage_px(&self.settings);
        (stage, stage, g[0], g[1])
    }

    /// Self-test: the system's own hit test (`WindowFromPoint`, no input is sent) must give the
    /// input window on the glass and must give neither it nor the bubble on the transparent
    /// frame, including the cut-off corners of the glass's bounding box. Prints one line;
    /// `true` when it holds. The click check proves the same with real clicks.
    pub(super) fn check_hit_points(&self, label: &str) -> bool {
        let plan = match self.click_plan() {
            Ok(p) => p,
            Err(e) => {
                outln!("hit points ({label}): FAIL ({e})");
                return false;
            }
        };
        let input = hwnd_value(self.input.window());
        let bubble = hwnd_value(&*self.bubble.window);
        let glass_ok = window_from_point(plan.glass_point.0, plan.glass_point.1) == input;
        let frame_hits = plan
            .stage_points
            .iter()
            .filter(|(x, y)| {
                let hit = window_from_point(*x, *y);
                hit == input || hit == bubble
            })
            .count();
        let ok = glass_ok && frame_hits == 0;
        outln!(
            "hit points ({label}): the glass point gives the input window: {}; {frame_hits}/{} frame points give the input window or the bubble -> {}",
            yes_no(glass_ok),
            plan.stage_points.len(),
            if ok {
                "PASS (only the glass shape can be hit)"
            } else {
                "FAIL"
            }
        );
        ok
    }

    /// Self-test: after the settle, the scheme is what the backdrop (auto) or the mode asks
    /// for, and no fade is left running.
    pub(super) fn check_scheme(&self) -> bool {
        let value = self.scheme.value();
        let want = self.scheme.wanted(self.settings.scheme_mode);
        let ok = want == Some(value) && !self.scheme.animating();
        outln!(
            "scheme check: mode {}, backdrop luma {}, scheme {value:.2}, fade running {} -> {}",
            self.settings.scheme_mode.name(),
            self.scheme
                .luma()
                .map_or("none".to_string(), |l| format!("{l:.3}")),
            yes_no(self.scheme.animating()),
            if ok { "PASS" } else { "FAIL" }
        );
        ok
    }

    /// Self-test: at appearance 1 the window must grow to glass + margin + blur reach on
    /// every side, the scene and the capture must follow, a frame must render, and the hit
    /// test must still follow the glass. Then back to the old appearance.
    pub(super) fn check_stage_follows_appearance(&mut self) -> bool {
        let proxy = self.proxy.clone();
        let old = self.settings.glass.appearance;
        let mut ok = true;
        for appearance in [1.0, old] {
            self.settings.glass.appearance = appearance;
            if let Err(e) = self.apply_settings(&proxy) {
                outln!("stage check: FAIL (apply_settings: {e})");
                return false;
            }
            let want = window_size(&self.settings);
            let r = self.settings.effective_glass().resolve();
            let stage = stage_px(&self.settings);
            let covers = stage >= r.margin + r.blur_reach_px();
            let window = self.window_size();
            let scene = self.bubble.scene.size;
            let capture = self.backdrop.as_ref().map(|b| b.size);
            let rendered = self.render_bubble();
            let good =
                window == want && scene == want && capture == Some(want) && covers && rendered;
            outln!(
                "stage check (appearance {appearance}): sigma {:.1} px, margin {} + reach {} -> stage {stage} px; window {}x{} (want {}x{}), scene {:?}, capture {:?}, frame rendered {} -> {}",
                r.sigma_px,
                r.margin,
                r.blur_reach_px(),
                window[0],
                window[1],
                want[0],
                want[1],
                scene,
                capture,
                yes_no(rendered),
                if good { "PASS" } else { "FAIL" }
            );
            ok &= good;
            ok &= self.check_hit_points(&format!("appearance {appearance}"));
        }
        ok
    }

    /// Self-test of the layers demo (only when `layers_demo` is on): each toggle gives the
    /// plan `docs/glass-layers.md` predicts (passes: button above icons 6, button under icons
    /// 6, icons under the panel 7, no button 3), a drawn frame leaves nothing to do for the
    /// next `prepare` (event-driven), and the settings are put back. The pass counts assume the
    /// blur is on and the panel blurs.
    pub(super) fn check_demo(&mut self) -> bool {
        if !self.settings.layers_demo {
            outln!("demo check: skipped (layers_demo is off)");
            return true;
        }
        if !self.settings.effective_glass().resolve().blurs() {
            outln!("demo check: skipped (the blur is off, the pass counts differ)");
            return true;
        }
        let proxy = self.proxy.clone();
        let saved = (
            self.settings.demo_glass_button,
            self.settings.demo_button_under_icons,
            self.settings.demo_icons_under_panel,
        );
        // (button, under icons, icons under panel) -> passes, dependent glass.
        let cases = [
            ((true, false, false), (6, 1)),
            ((true, true, false), (6, 1)),
            ((true, false, true), (7, 2)),
            ((false, false, false), (3, 0)),
        ];
        let mut ok = true;
        for ((button, under, icons_under), (passes, dependent)) in cases {
            self.settings.demo_glass_button = button;
            self.settings.demo_button_under_icons = under;
            self.settings.demo_icons_under_panel = icons_under;
            if let Err(e) = self.apply_settings(&proxy) {
                outln!("demo check: FAIL (apply_settings: {e})");
                return false;
            }
            // The first frame builds the plan; the second is timed (a frame is only timed when
            // no readback is in flight, hence the waits).
            let mut rendered = self.render_bubble();
            self.gfx.gpu.wait();
            rendered &= self.render_bubble();
            self.gfx.gpu.wait();
            self.print_demo_timing();
            let facts = self.bubble.scene.demo_facts(&self.settings);
            // A second prepare right after the frame: nothing changed, so nothing to draw.
            let idle = matches!(
                self.bubble.scene.prepare(&self.gfx, &self.settings),
                Ok(false)
            );
            let good = rendered
                && idle
                && facts.is_some_and(|f| f.passes == passes && f.dependent_glass == dependent);
            outln!(
                "demo check (button {}, under icons {}, icons under panel {}): plan {}, want {passes} passes / {dependent} dependent glass; frame rendered {}, next prepare idle {} -> {}",
                yes_no(button),
                yes_no(under),
                yes_no(icons_under),
                facts.map_or("none".to_string(), |f| format!(
                    "{} passes / {} dependent glass, work region {}",
                    f.passes,
                    f.dependent_glass,
                    f.work_region
                        .map_or("none".to_string(), |[w, h]| format!("{w}x{h}"))
                )),
                yes_no(rendered),
                yes_no(idle),
                if good { "PASS" } else { "FAIL" }
            );
            ok &= good;
        }
        (
            self.settings.demo_glass_button,
            self.settings.demo_button_under_icons,
            self.settings.demo_icons_under_panel,
        ) = saved;
        if let Err(e) = self.apply_settings(&proxy) {
            outln!("demo check: FAIL (apply_settings: {e})");
            return false;
        }
        self.render_bubble();
        ok
    }

    /// The GPU pass times and the CPU time of the demo frame just drawn.
    fn print_demo_timing(&self) {
        let times = self.gfx.timer.latest();
        let gpu_us: f64 = times.iter().map(|(_, t)| t).sum();
        let parts: Vec<String> = times.iter().map(|(n, t)| format!("{n} {t:.1}")).collect();
        outln!(
            "demo timing: {} = {gpu_us:.1} us GPU, CPU {:.2} ms per frame",
            parts.join(" + "),
            self.timing.cpu_ms
        );
    }
}
