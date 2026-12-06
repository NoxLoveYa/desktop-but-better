//! `--drop-test`: simulated drops of the bubble, the per-frame bookkeeping around each one and the
//! summary.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use dbb_win::clock::qpc_100ns;
use winit::{event_loop::ActiveEventLoop, window::Window};

use crate::{
    app::quit,
    capture::FrameWatcher,
    cli::DropStyle,
    report::{ms, yes_no},
    running::{
        selftest::{
            drop_analysis::{analyse_gap, count_magenta, magenta_bbox, Gap},
            snapshot::fail_snapshot,
        },
        Drag, FrameRec, Running,
    },
    win,
};

/// Simulated drops: the bubble is moved a few steps (the real `Moved` handling runs: read the
/// rect, redraw), held still or released at once, and dropped through the same `end_drag` the
/// mouse release calls. The bubble is drawn solid magenta around its glass (the probe), so
/// two independent witnesses can see it:
///
/// * the **cache**: the whole snapshot is read back after every drop and must hold no more
///   magenta than the desktop did before the test (a bubble pixel in the cache would show);
/// * a **frame watcher**: a capture session that reads probe pixels of every frame the
///   compositor produces. A frame without magenta at the bubble's corners is a frame in which
///   the bubble was not on screen. That is what the owner sees as a flicker, measured without
///   trusting the app's own bookkeeping.
///
/// Per presented bubble frame the test also logs the backdrop generation the texture held, whether
/// the blur passes were in the frame, and whether the bubble was cloaked or hidden.
pub(in crate::running) struct DropTest {
    runs: usize,
    style: DropStyle,
    run: usize,
    phase: DropPhase,
    due: Instant,
    started: Instant,
    watcher: Option<FrameWatcher>,
    probes: Arc<Mutex<Vec<(i32, i32)>>>,
    rng: u64,
    /// Magenta pixels in the whole snapshot before the test drew anything (the desktop's own).
    baseline_magenta: usize,
    /// Pixels in the snapshot (the monitor).
    cache_px: usize,
    from: (i32, i32),
    to: (i32, i32),
    // The run in progress.
    t_drop: Option<(Instant, i64)>,
    hides_before: u64,
    gen_before: u64,
    log_from: usize,
    results: Vec<DropRun>,
}

enum DropPhase {
    WaitShown,
    Moving(u32),
    Holding,
    Settling,
    Done,
}

struct DropRun {
    held: bool,
    hides: u64,
    frames: usize,
    gens: Vec<u64>,
    blur_all: bool,
    shown_always: bool,
    /// Backdrop generation the drop installed.
    new_gen: u64,
    /// Frames drawn after the install that still held an older backdrop.
    stale: usize,
    /// Install until the first frame drawn after it.
    first_frame_ms: Option<f64>,
    magenta: usize,
    gap: Option<Gap>,
}

const DROP_SETTLE: Duration = Duration::from_millis(250);
const DROP_HOLD: Duration = Duration::from_millis(60);
const DROP_HOLD_SHORT: Duration = Duration::from_millis(2);
const DROP_MOVE_STEPS: u32 = 6;
const DROP_MOVE_EVERY: Duration = Duration::from_millis(8);
const DROP_TEST_TIMEOUT: Duration = Duration::from_secs(180);

impl DropTest {
    pub(in crate::running) fn new(runs: usize, style: DropStyle) -> Self {
        Self {
            runs,
            style,
            run: 0,
            phase: DropPhase::WaitShown,
            due: Instant::now(),
            started: Instant::now(),
            watcher: None,
            probes: Arc::new(Mutex::new(Vec::new())),
            rng: 0x2545_f491_4f6c_dd1d,
            baseline_magenta: 0,
            cache_px: 0,
            from: (0, 0),
            to: (0, 0),
            t_drop: None,
            hides_before: 0,
            gen_before: 0,
            log_from: 0,
            results: Vec::new(),
        }
    }

    /// Even runs hold the bubble still for 60 ms before the drop (the frame watcher judges
    /// those); odd runs release 2 ms after the last move (the cache judges those, the way a
    /// drop right after a fast drag looks).
    fn held(&self) -> bool {
        self.run.is_multiple_of(2)
    }

    fn next_rand(&mut self, range: i32) -> i32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng % (2 * range as u64 + 1)) as i32 - range
    }
}

impl Running {
    pub(in crate::running) fn drop_test_wake(&mut self, el: &ActiveEventLoop) -> Option<Instant> {
        let (due, started, done) = {
            let t = self.drop_test.as_ref()?;
            (t.due, t.started, matches!(t.phase, DropPhase::Done))
        };
        if done {
            return None;
        }
        let now = Instant::now();
        if now.duration_since(started) > DROP_TEST_TIMEOUT {
            errln!("drop test failed: timed out");
            fail_snapshot();
            quit(el, "drop test timed out");
            return None;
        }
        if now < due {
            return Some(due);
        }
        let mut t = self.drop_test.take()?;
        let next = match self.drop_test_step(&mut t, el) {
            Ok(next) => next,
            Err(e) => {
                errln!("drop test failed: {e}");
                fail_snapshot();
                t.phase = DropPhase::Done;
                quit(el, format_args!("drop test failed: {e}"));
                None
            }
        };
        self.drop_test = Some(t);
        next
    }

    fn drop_test_probes(&self, t: &DropTest) {
        let Some(m) = self.monitor_now() else {
            return;
        };
        let (x, y) = self.window_pos();
        let [w, h] = self.window_size();
        let (x, y, w, h) = (x - m.x, y - m.y, w as i32, h as i32);
        *t.probes.lock().unwrap_or_else(|p| p.into_inner()) = vec![
            (x + 6, y + 6),
            (x + w - 7, y + 6),
            (x + 6, y + h - 7),
            (x + w - 7, y + h - 7),
        ];
    }

    fn start_drop_run(&mut self, t: &mut DropTest) -> Result<(), String> {
        let m = self.monitor_now().ok_or("no monitor")?;
        let [w, h] = self.window_size();
        let (cx, cy) = (m.x + (m.w / 2) as i32, m.y + (m.h / 2) as i32);
        let (dx, dy) = (t.next_rand(320), t.next_rand(200));
        t.from = self
            .bubble
            .window
            .outer_position()
            .map(|p| (p.x, p.y))
            .unwrap_or((0, 0));
        t.to = (cx + dx - (w / 2) as i32, cy + dy - (h / 2) as i32);
        t.phase = DropPhase::Moving(0);
        t.due = Instant::now();
        Ok(())
    }

    fn drop_test_step(
        &mut self,
        t: &mut DropTest,
        el: &ActiveEventLoop,
    ) -> Result<Option<Instant>, String> {
        let now = Instant::now();
        match t.phase {
            DropPhase::WaitShown => {
                if !self.shown || self.snap.monitor().is_none() {
                    t.due = now + Duration::from_millis(50);
                    return Ok(Some(t.due));
                }
                outln!("{}", self.affinity_line("drop test, start"));
                // The startup grab was taken before the bubble was ever on screen.
                let (clean, _) = self.snap.read_all().ok_or("no snapshot to read")?;
                t.baseline_magenta = count_magenta(&clean);
                t.cache_px = clean.len() / 4;
                outln!(
                    "drop test: style {:?}, {} drops; cache magenta before the test: {} px ({:.4} %)",
                    t.style,
                    t.runs,
                    t.baseline_magenta,
                    100.0 * t.baseline_magenta as f64 / t.cache_px.max(1) as f64
                );
                self.show_probe(true);
                let monitor = self.monitor_now().ok_or("no monitor")?;
                self.drop_test_probes(t);
                match FrameWatcher::start(monitor, t.probes.clone()) {
                    Ok(w) => t.watcher = Some(w),
                    Err(e) => outln!("drop test: frame watcher unavailable ({e}); no gap numbers"),
                }
                self.start_drop_run(t)?;
                Ok(Some(t.due))
            }
            DropPhase::Moving(step) if step < DROP_MOVE_STEPS => {
                let f = f64::from(step + 1) / f64::from(DROP_MOVE_STEPS);
                let lerp = |a: i32, b: i32| (f64::from(a) + f64::from(b - a) * f).round() as i32;
                self.bubble.drag = Some(Drag {
                    grab: (0, 0),
                    moved: true,
                });
                self.place_bubble((lerp(t.from.0, t.to.0), lerp(t.from.1, t.to.1)), None);
                t.phase = DropPhase::Moving(step + 1);
                t.due = now + DROP_MOVE_EVERY;
                Ok(Some(t.due))
            }
            DropPhase::Moving(_) => {
                self.drop_test_probes(t);
                t.phase = DropPhase::Holding;
                t.due = now + if t.held() { DROP_HOLD } else { DROP_HOLD_SHORT };
                Ok(Some(t.due))
            }
            DropPhase::Holding => {
                t.t_drop = Some((now, qpc_100ns()));
                t.hides_before = win::HIDE_CALLS.load(std::sync::atomic::Ordering::SeqCst);
                t.gen_before = self.backdrop_gen;
                t.log_from = self.frame_log.as_ref().map_or(0, Vec::len);
                // Exactly what a mouse release does.
                let drag = self.bubble.drag.take();
                self.end_drag(drag.is_some_and(|d| d.moved));
                t.phase = DropPhase::Settling;
                t.due = now + DROP_SETTLE;
                Ok(Some(t.due))
            }
            DropPhase::Settling => {
                self.collect_drop_run(t)?;
                t.run += 1;
                if t.run < t.runs {
                    self.start_drop_run(t)?;
                    Ok(Some(t.due))
                } else {
                    t.phase = DropPhase::Done;
                    self.finish_drop_test(t);
                    quit(el, "drop test finished");
                    Ok(None)
                }
            }
            DropPhase::Done => Ok(None),
        }
    }

    fn collect_drop_run(&mut self, t: &mut DropTest) -> Result<(), String> {
        let (t0, q0) = t.t_drop.ok_or("no drop time")?;
        let log = self.frame_log.as_ref().ok_or("no frame log")?;
        let frames = &log[t.log_from.min(log.len())..];
        let new_gen = self.backdrop_gen;
        let after: Vec<&FrameRec> = frames
            .iter()
            .filter(|f| f.at >= self.last_install)
            .collect();
        let stale = after.iter().filter(|f| f.gen != new_gen).count();
        let first_frame_ms = after
            .first()
            .map(|f| ms(f.at.duration_since(self.last_install)));

        let hides = win::HIDE_CALLS.load(std::sync::atomic::Ordering::SeqCst) - t.hides_before;
        let (all, (cache_w, _)) = self.snap.read_all().ok_or("no snapshot to read")?;
        let magenta = count_magenta(&all);
        if magenta > t.baseline_magenta {
            self.report_cache_magenta(t, &all, cache_w, magenta)?;
        }
        let gap = t
            .watcher
            .as_ref()
            .filter(|_| t.held())
            .map(|w| analyse_gap(&w.frames(), q0 - 300_000, q0 + 3_000_000));
        let run = DropRun {
            held: t.held(),
            hides,
            frames: frames.len(),
            gens: frames.iter().map(|f| f.gen).collect(),
            blur_all: frames.iter().all(|f| f.blur),
            shown_always: frames.iter().all(|f| !f.cloaked && f.visible),
            new_gen,
            stale,
            first_frame_ms,
            magenta,
            gap,
        };
        let pct = 100.0 * magenta as f64 / (all.len() / 4).max(1) as f64;
        print_run(t, &run, pct);
        print_run_frames(t, &run, t0, frames);
        t.results.push(run);
        Ok(())
    }

    /// Where the magenta in the cache is: inside the bubble's rect it would be bubble pixels.
    fn report_cache_magenta(
        &self,
        t: &DropTest,
        all: &[u8],
        cache_w: u32,
        magenta: usize,
    ) -> Result<(), String> {
        let m = self.monitor_now().ok_or("no monitor")?;
        let rect = win::window_rect(&self.bubble.window)
            .map(|r| (r.0 - m.x, r.1 - m.y, r.2 - m.x, r.3 - m.y));
        outln!(
            "    magenta in the cache: {} px (desktop's own before: {}), bounding box {:?}, bubble window rect {:?}",
            magenta,
            t.baseline_magenta,
            magenta_bbox(all, cache_w),
            rect
        );
        Ok(())
    }

    fn finish_drop_test(&mut self, t: &DropTest) {
        let r = &t.results;
        let n = r.len();
        outln!(
            "---- drop test summary: style {:?}, {n} drops ----",
            t.style
        );
        outln!("{}", self.affinity_line("drop test, end"));
        let wda = |w: &Window| win::display_affinity(w).starts_with("WDA_NONE");
        let affinity_ok = wda(&self.bubble.window) && wda(&self.panel.window);
        let hides: u64 = r.iter().map(|x| x.hides).sum();
        let frames: usize = r.iter().map(|x| x.frames).sum();
        let blur_ok = r.iter().all(|x| x.blur_all);
        let shown_ok = r.iter().all(|x| x.shown_always);
        let stale: usize = r.iter().map(|x| x.stale).sum();
        let no_frame = r.iter().filter(|x| x.first_frame_ms.is_none()).count();
        let worst_magenta = r.iter().map(|x| x.magenta).max().unwrap_or(0);
        let cache_ok = worst_magenta <= t.baseline_magenta;
        let first: Vec<f64> = r.iter().filter_map(|x| x.first_frame_ms).collect();
        let gaps: Vec<Gap> = r.iter().filter_map(|x| x.gap).collect();
        outln!("hide/cloak calls during the drops: {hides} (a flicker-free drop needs 0)");
        outln!(
            "bubble frames presented around the drops: {frames}; blur passes in every one: {}; never cloaked or hidden: {}",
            yes_no(blur_ok),
            yes_no(shown_ok)
        );
        outln!(
            "frames drawn after the new backdrop was installed that still held an older one: {stale}; drops with no frame drawn after the install: {no_frame}"
        );
        if !first.is_empty() {
            outln!(
                "install -> first presented frame: min {:.1} / avg {:.1} / max {:.1} ms",
                first.iter().copied().fold(f64::MAX, f64::min),
                first.iter().sum::<f64>() / first.len() as f64,
                first.iter().copied().fold(0.0, f64::max)
            );
        }
        let pct = |n: usize| 100.0 * n as f64 / t.cache_px.max(1) as f64;
        outln!(
            "cache magenta after each drop: worst {:.4} % of the monitor, desktop's own before the test {:.4} % -> {}",
            pct(worst_magenta),
            pct(t.baseline_magenta),
            if cache_ok { "PASS (no bubble pixel in the cache)" } else { "FAIL (bubble pixels in the cache)" }
        );
        let gap_ok = print_gaps(t, &gaps);
        let mut ok = affinity_ok && blur_ok && cache_ok && stale == 0 && no_frame == 0 && gap_ok;
        if t.style == DropStyle::Around {
            // The other styles cloak on purpose (that is what is being measured).
            ok &= hides == 0 && shown_ok;
        }
        self.report_verdict(ok, affinity_ok);
    }

    /// The last lines of the drop test: affinity, the verdict and the wgpu error count.
    fn report_verdict(&mut self, ok: bool, affinity_ok: bool) {
        outln!(
            "affinity: {}",
            if affinity_ok {
                "PASS (WDA_NONE on both windows)"
            } else {
                "FAIL"
            }
        );
        outln!("drop test: {}", if ok { "PASS" } else { "FAIL" });
        if !ok {
            fail_snapshot();
        }
        let errors = self.gfx.gpu.error_count();
        outln!("wgpu validation errors: {errors}");
        if errors > 0 {
            fail_snapshot();
        }
    }
}

/// The one-line result of a drop run.
fn print_run(t: &DropTest, run: &DropRun, pct: f64) {
    outln!(
        "run {:02} {}: hide/cloak calls {}, frames {} gens {:?} (installed {}), blur in all {}, never cloaked/hidden {}, stale after install {}, install->frame {}, cache magenta {:.4} %{}",
        t.run + 1,
        if run.held { "hold   " } else { "release" },
        run.hides,
        run.frames,
        run.gens,
        run.new_gen,
        yes_no(run.blur_all),
        yes_no(run.shown_always),
        run.stale,
        run.first_frame_ms
            .map_or("none".to_string(), |v| format!("{v:.1} ms")),
        pct,
        match run.gap {
            Some(g) => format!(
                ", watcher: {} frame(s) without the bubble, gap {:.1} ms{}",
                g.missing,
                g.ms,
                if g.returned { "" } else { " (never came back!)" }
            ),
            None => String::new(),
        }
    );
}

fn print_run_frames(t: &DropTest, run: &DropRun, t0: Instant, frames: &[FrameRec]) {
    // The full per-frame table for the first two runs, and for any run that looks wrong.
    let suspicious = !run.blur_all
        || !run.shown_always
        || run.stale > 0
        || run.magenta > t.baseline_magenta
        || (t.style == DropStyle::Around
            && (run.hides > 0 || run.gap.is_some_and(|g| g.missing > 0)));
    if t.run < 2 || suspicious {
        for f in frames {
            let rel = if f.at >= t0 {
                ms(f.at.duration_since(t0))
            } else {
                -ms(t0.duration_since(f.at))
            };
            outln!(
                "    {:+7.1} ms after the drop: frame #{} backdrop_gen={} blur={} cloaked={} visible={} hide_calls_so_far={}",
                rel,
                f.n,
                f.gen,
                yes_no(f.blur),
                yes_no(f.cloaked),
                yes_no(f.visible),
                f.hides
            );
        }
    }
}

/// The visible-gap line of the summary; `false` when the gaps fail the test.
fn print_gaps(t: &DropTest, gaps: &[Gap]) -> bool {
    let mut gap_ok = true;
    if gaps.is_empty() {
        outln!("visible gap: no frame watcher data");
    } else {
        let with_gap: Vec<&Gap> = gaps.iter().filter(|g| g.missing > 0).collect();
        let worst = gaps.iter().map(|g| g.ms).fold(0.0, f64::max);
        let missing: usize = gaps.iter().map(|g| g.missing).sum();
        let avg = if with_gap.is_empty() {
            0.0
        } else {
            with_gap.iter().map(|g| g.ms).sum::<f64>() / with_gap.len() as f64
        };
        outln!(
            "visible gap (frame watcher, {} hold runs): {} run(s) with the bubble missing from the screen, {missing} frame(s) in total; gap avg {:.1} / max {:.1} ms",
            gaps.len(),
            with_gap.len(),
            avg,
            worst
        );
        if gaps.iter().any(|g| !g.returned) {
            gap_ok = false;
        }
        if t.style == DropStyle::Around && !with_gap.is_empty() {
            gap_ok = false;
        }
    }
    gap_ok
}
