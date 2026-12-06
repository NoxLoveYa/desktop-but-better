//! The end of `--snapshot`: the backdrop-purity proofs (frozen and live flow) and the PNGs and
//! numbers they write.

use std::{
    path::{Path, PathBuf},
    time::Instant,
};

use dbb_win::window::HideMethod;
use winit::window::Window;

use crate::{
    gfx,
    pixels::{diff_stats, layer_coverage, magenta_fraction, save_png, unpremultiply},
    report::{abs, ms},
    running::{selftest::snapshot::fail_snapshot, Backdrop, Running},
    win,
};

impl Running {
    /// Default-mode proof, see `Snapshot`.
    pub(super) fn finish_snapshot_frozen(&mut self) -> Result<(), String> {
        let path = self.snapshot.as_ref().ok_or("no snapshot")?.path.clone();
        let first = self.snapshot_baseline()?; // the startup grab, taken before the bubble was ever shown
        let [w, h] = first.size;
        let whole = (0, 0, w, h);

        self.frozen_hit_checks();
        self.frozen_control_grab(&first, whole)?;
        self.frozen_refresh_methods(whole)?;
        self.frozen_drag_cost()?;
        self.frozen_final(&path, &first)
    }

    /// Steps 1 to 1c of the default-mode proof: affinity, hit points, scheme.
    fn frozen_hit_checks(&mut self) {
        // 1. No display affinity anywhere.
        outln!("{}", self.affinity_line("snapshot test, bubble visible"));
        let none = |w: &Window| win::display_affinity(w).starts_with("WDA_NONE");
        let affinity_ok = none(&self.bubble.window) && none(&self.panel.window);
        outln!(
            "affinity check: {}",
            if affinity_ok {
                "PASS (WDA_NONE on both windows)"
            } else {
                "FAIL"
            }
        );
        if !affinity_ok {
            fail_snapshot();
        }

        // 1b. Only the glass shape can be hit (the click check before this proved it with real
        //     clicks; this is the system's hit test at the same points, after the refreshes).
        if !self.check_hit_points("default look") {
            fail_snapshot();
        }
        // 1c. The scheme settled on what the backdrop (or the mode) asks for.
        if !self.check_scheme() {
            fail_snapshot();
        }
    }

    /// Steps 2 and 3 of the default-mode proof: the startup grab and the control grab.
    fn frozen_control_grab(
        &mut self,
        first: &Backdrop,
        whole: (u32, u32, u32, u32),
    ) -> Result<(), String> {
        let [w, _] = first.size;
        let pct = |f: f64| f * 100.0;
        // 2. The startup grab was taken before the bubble was ever shown.
        outln!(
            "startup grab (bubble never shown): {:.4} % magenta (expected 0)",
            pct(magenta_fraction(&first.bgra, w, whole))
        );

        // 3. Control: with the probe on screen and the bubble NOT hidden, a grab must be
        //    full of magenta, or nothing below proves anything.
        self.show_probe(true);
        let monitor = self.monitor_now().ok_or("no monitor")?;
        self.snap.grab(monitor)?;
        let region = self.region_on(&monitor);
        let control = self
            .snap
            .read(region, Vec::new())
            .ok_or("control read failed")?;
        let seen = magenta_fraction(&control, region.w, (0, 0, region.w, region.h));
        // The glass replaces the probe inside its shape; the rest of the window (about half) is magenta.
        let control_ok = seen > 0.4;
        outln!(
            "control grab (probe on screen, bubble not hidden), window {}x{}: {:.2} % of the window is magenta (the part outside the glass shape) -> {}",
            region.w,
            region.h,
            pct(seen),
            if control_ok {
                "the bubble is on screen and the test can see it"
            } else {
                "FAIL: the test cannot see the bubble"
            }
        );
        if !control_ok {
            fail_snapshot();
        }
        Ok(())
    }

    /// Step 4 of the default-mode proof: the refresh path with each hide method.
    fn frozen_refresh_methods(&mut self, whole: (u32, u32, u32, u32)) -> Result<(), String> {
        let pct = |f: f64| f * 100.0;
        // 4. The refresh path with each hide method: the grabbed backdrop must hold no magenta.
        let default_method = self.hide_method;
        let mut default_clean = true;
        for method in [HideMethod::Cloak, HideMethod::Hide] {
            self.hide_method = method;
            let mut hidden = Vec::new();
            let mut worst = 0.0f64;
            for _ in 0..self.refresh_runs {
                let Some(duration) = self.refresh_backdrop("self-test") else {
                    return Err("refresh_backdrop did not run".into());
                };
                hidden.push(ms(duration));
                let b = self.backdrop.as_ref().ok_or("no backdrop after refresh")?;
                worst = worst.max(magenta_fraction(&b.bgra, b.size[0], whole));
            }
            let clean = worst < 0.001;
            if method == default_method && !clean {
                default_clean = false;
            }
            let min = hidden.iter().copied().fold(f64::MAX, f64::min);
            let max = hidden.iter().copied().fold(0.0, f64::max);
            let avg = hidden.iter().sum::<f64>() / hidden.len() as f64;
            outln!(
                "refresh with {} ({} DwmFlush), {} runs: bubble hidden min {min:.1} / avg {avg:.1} / max {max:.1} ms; worst magenta in the grabbed backdrop {:.4} % -> {}",
                method.name(),
                self.flushes,
                self.refresh_runs,
                pct(worst),
                if clean {
                    "bubble absent"
                } else {
                    "BUBBLE PRESENT in the grabbed backdrop"
                }
            );
        }
        self.hide_method = default_method;
        if default_clean {
            outln!(
                "refresh check: PASS (default method '{}' gives a bubble-free backdrop)",
                default_method.name()
            );
        } else {
            outln!(
                "refresh check: FAIL (default method '{}' left the bubble in the backdrop)",
                default_method.name()
            );
            fail_snapshot();
        }
        Ok(())
    }

    /// Steps 5 and 5b of the default-mode proof: the cost of a drag move, the stage.
    fn frozen_drag_cost(&mut self) -> Result<(), String> {
        // 5. What a drag costs per move: the rect read out of the snapshot.
        let monitor = self.monitor_now().ok_or("no monitor")?;
        let region = self.region_on(&monitor);
        let reads = 50u32;
        let started = Instant::now();
        let mut spare = Vec::new();
        for _ in 0..reads {
            spare = self
                .snap
                .read(region, spare)
                .ok_or("snapshot read failed")?;
        }
        outln!(
            "snapshot region read (the cost of one drag move, window {}x{}): {:.3} ms average over {reads} reads",
            region.w,
            region.h,
            ms(started.elapsed()) / f64::from(reads)
        );

        // 5b. The stage follows the blur: at the tinted end the window grows to hold the blur
        //     reach, the capture grows with it, and the hit test still follows the glass.
        if !self.check_stage_follows_appearance() {
            fail_snapshot();
        }
        Ok(())
    }

    /// Step 6 of the default-mode proof: back to the real look, the last checks and the files.
    fn frozen_final(&mut self, path: &Path, first: &Backdrop) -> Result<(), String> {
        let [w, _] = first.size;
        // 6. Back to the real look: probe off, one more refresh, render the bubble over it.
        self.show_probe(false);
        self.refresh_backdrop("self-test, final");
        // 6a. The input window lies over the glass during every grab and must draw nothing: the
        //     final grab (bubble cloaked, input window on screen) equals the startup grab (no
        //     window of ours on screen) where the glass is.
        if let Some(fin) = self.backdrop.as_ref().filter(|b| b.size == first.size) {
            let d = diff_stats(&first.bgra, &fin.bgra, w, self.glass_rect());
            let ok = d.changed_fraction < 0.005;
            outln!(
                "input window check: {} of {} px under the glass differ from the startup grab by > 8 levels ({:.4} %) -> {}",
                d.changed,
                d.total,
                d.changed_fraction * 100.0,
                if ok { "PASS (the input window draws nothing)" } else { "FAIL (or the desktop changed under the glass)" }
            );
            if !ok {
                fail_snapshot();
            }
        }
        // 6b. The layers demo (when on; the probe above always takes the plain path): each
        //     toggle gives its predicted plan, and a drawn frame leaves nothing to do.
        if !self.check_demo() {
            fail_snapshot();
        }
        outln!("{}", self.affinity_line("snapshot test, after refreshes"));
        let fin = self.backdrop.as_ref().ok_or("no final backdrop")?;
        let fin = Backdrop {
            bgra: fin.bgra.clone(),
            size: fin.size,
        };
        self.write_snapshot_files(path, first, &fin)
    }

    /// `--live` proof: the live mirror frame, taken with the bubble on screen, equals the
    /// baseline (the first backdrop, before the bubble was shown): the bubble is not in its own
    /// backdrop, though no window has a display affinity.
    pub(super) fn finish_snapshot_live(&mut self) -> Result<(), String> {
        let path = self.snapshot.as_ref().ok_or("no snapshot")?.path.clone();
        let baseline = self.snapshot_baseline()?;
        let fin = self.backdrop.as_ref().ok_or("no final capture")?;
        let fin = Backdrop {
            bgra: fin.bgra.clone(),
            size: fin.size,
        };
        let [w, h] = fin.size;
        if baseline.size != fin.size {
            return Err("baseline and final capture differ in size".into());
        }
        outln!("{}", self.affinity_line("snapshot test, live"));
        let inside = diff_stats(&baseline.bgra, &fin.bgra, w, self.glass_rect());
        let whole = diff_stats(&baseline.bgra, &fin.bgra, w, (0, 0, w, h));
        let absent = inside.changed_fraction < 0.002;
        outln!(
            "mirror check: baseline (before the bubble was shown) vs live mirror frame (bubble shown): inside glass rect {} of {} px differ by > 8 levels ({:.4} %), max diff {}; whole window {:.4} %",
            inside.changed, inside.total, inside.changed_fraction * 100.0, inside.max, whole.changed_fraction * 100.0
        );
        outln!(
            "mirror check: {}",
            if absent {
                "PASS (bubble absent from the mirror)"
            } else {
                "FAIL (bubble present in the mirror, or the desktop changed under the glass)"
            }
        );
        if !absent {
            fail_snapshot();
        }
        if let Some(live) = &self.live {
            let s = live.stats();
            outln!(
                "live mirror: frame age at install {:.2} ms; frames {} from the OS / {} published / {} drawn / {} stale / {} unchanged / {} skipped",
                ms(s.last_age),
                s.os_frames,
                s.published,
                s.drawn,
                s.stale,
                s.clean,
                s.skipped
            );
        }
        // The checkbox path: unchecking stops the mirror and goes back to the snapshot
        // backdrop; checking starts it again. No display affinity at any point.
        let none = |w: &Window| win::display_affinity(w).starts_with("WDA_NONE");
        let proxy = self.proxy.clone();
        self.set_live(false, &proxy)?;
        outln!("{}", self.affinity_line("live backdrop unchecked"));
        let off_ok = none(&self.bubble.window) && none(&self.panel.window) && self.live.is_none();
        outln!(
            "live toggle off: {}",
            if off_ok {
                "PASS (WDA_NONE, mirror stopped, snapshot backdrop in use)"
            } else {
                "FAIL"
            }
        );
        self.set_live(true, &proxy)?;
        outln!("{}", self.affinity_line("live backdrop checked again"));
        let on_ok = none(&self.bubble.window) && none(&self.panel.window) && self.live.is_some();
        outln!(
            "live toggle on: {}",
            if on_ok {
                "PASS (WDA_NONE, mirror running)"
            } else {
                "FAIL"
            }
        );
        self.set_live(false, &proxy)?;
        outln!(
            "{}",
            self.affinity_line("live backdrop unchecked at the end")
        );
        if !off_ok || !on_ok {
            fail_snapshot();
        }
        self.write_snapshot_files(&path, &baseline, &fin)
    }

    /// Renders the bubble offscreen over `fin` and writes the composite plus the raw
    /// backdrops and the layer.
    fn write_snapshot_files(
        &mut self,
        path: &Path,
        baseline: &Backdrop,
        fin: &Backdrop,
    ) -> Result<(), String> {
        let [w, h] = fin.size;
        self.sync_bubble_size();
        self.bubble.scene.upload(&self.gfx, &fin.bgra);
        self.bubble.scene.sync(&self.gfx, &self.settings);
        let layer = gfx::render_offscreen(&self.gfx, &mut self.bubble.scene, &self.settings)?;
        let composite = gfx::composite_over(&layer, &fin.bgra);
        let (t, p, o) = layer_coverage(&layer);
        outln!(
            "snapshot: window {w}x{h}, glass {}x{}, corner radius {}",
            self.settings.glass_size()[0],
            self.settings.glass_size()[1],
            self.settings.glass.corner_radius_px
        );
        outln!(
            "snapshot: glass layer: {t} transparent, {p} partial, {o} opaque pixels (window {})",
            w * h
        );

        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let side = |suffix: &str| -> PathBuf {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("snapshot");
            path.with_file_name(format!("{stem}-{suffix}.png"))
        };
        save_png(path, &composite, w, h)?;
        save_png(
            &side("captured"),
            &gfx::bgra_to_rgba_opaque(&fin.bgra),
            w,
            h,
        )?;
        save_png(
            &side("baseline"),
            &gfx::bgra_to_rgba_opaque(&baseline.bgra),
            w,
            h,
        )?;
        save_png(&side("layer"), &unpremultiply(&layer), w, h)?;
        for p in [
            path.to_path_buf(),
            side("captured"),
            side("baseline"),
            side("layer"),
        ] {
            outln!("snapshot: wrote {}", abs(&p).display());
        }
        let times = self.gfx.timer.latest();
        if !times.is_empty() {
            let parts: Vec<String> = times
                .iter()
                .map(|(n, t)| format!("{n} {t:.1} us"))
                .collect();
            outln!("gpu: {}", parts.join(", "));
        }
        outln!(
            "render: last frame CPU {:.2} ms (encode, submit, present), {} frames drawn",
            self.timing.cpu_ms,
            self.timing.renders
        );
        let errors = self.gfx.gpu.error_count();
        outln!("wgpu validation errors: {errors}");
        if errors > 0 {
            fail_snapshot();
        }
        Ok(())
    }
}
