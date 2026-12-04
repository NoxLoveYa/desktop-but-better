//! Spike S1a-2: can the DWM glass sprite (Windows.UI.Composition) and the wgpu overlay (a
//! DirectComposition visual) change size together, every frame, with no visible mismatch? A
//! dock-like glass rect (79 px tall) swings between 460 and 600 px wide in 300 ms and back,
//! like magnification. A WGC monitor capture reads one row of the bar in **every composed
//! frame** and compares the sprite's edge with the overlay's hairline.
//!
//! The pure parts (the curve, the row analysis, the summary) have unit tests.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use dbb_glass::{Fill, GlassItem, GlassParams, ItemId, ItemKind, Quad, RectF};
use dbb_win::{
    backdrop::{
        anim::clock::AnimClock,
        capture::{item_for_monitor, CaptureSession, D3d, LocalRect, Reader, SessionOptions},
    },
    clock::qpc_100ns,
    monitor::MonitorInfo,
};
use windows::{
    core::{h, Interface},
    Foundation::TimeSpan,
    UI::Composition::{
        AnimationIterationBehavior, CompositionAnimation, CompositionObject, ExpressionAnimation,
    },
    Win32::{
        Foundation::FILETIME,
        System::Threading::{
            GetCurrentProcess, GetCurrentProcessId, GetCurrentThread, GetCurrentThreadId, GetProcessTimes,
            SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_HIGHEST, THREAD_PRIORITY_NORMAL,
        },
        UI::WindowsAndMessaging::{
            DispatchMessageW, GetMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE, WM_APP,
        },
    },
};

use crate::{
    host::{Bar, Glass, Options, Order},
    measure,
    stage::{self, Stage},
};

// ---------------------------------------------------------------------------------------
// Geometry and the curve (pure)
// ---------------------------------------------------------------------------------------

/// Bar window size, px.
pub const WIN_W: i32 = 720;
pub const WIN_H: i32 = 120;
/// The glass: height, top, centre x; narrowest and widest width.
pub const GLASS_H: f32 = 79.0;
pub const GLASS_Y: f32 = 20.0;
pub const CX: f32 = 360.0;
pub const W_MIN: f32 = 460.0;
pub const W_MAX: f32 = 600.0;
/// One grow plus one shrink.
pub const PERIOD_MS: f32 = 600.0;
/// Overlay hairlines: width, and the clear gap between a line and the sprite edge.
const LINE_W: f32 = 2.0;
const GAP: f32 = 8.0;
/// Grey of the stage behind the bar (uniform, the light half).
const BG: f32 = stage::LIGHT as f32;
/// Tint over the host backdrop: straight RGBA. Inside the sprite on the grey stage this reads
/// about (98, 122, 182): blue minus red is far from the stage's 0 and from the red hairlines.
const TINT: [f32; 4] = [0.078, 0.235, 0.627, 0.6];

/// Glass width at `ms` since the animation began: smoothstep from `W_MIN` to `W_MAX` in half a
/// period, and back. Not rounded: magnification widths are fractional.
pub fn width_at(ms: f32) -> f32 {
    let half = PERIOD_MS / 2.0;
    let p = (ms.rem_euclid(PERIOD_MS)) / half;
    let tri = if p < 1.0 { p } else { 2.0 - p };
    let s = tri * tri * (3.0 - 2.0 * tri);
    W_MIN + (W_MAX - W_MIN) * s
}

/// Left and right edge of the glass of width `w`.
pub fn edges_of(w: f32) -> (f32, f32) {
    (CX - w / 2.0, CX + w / 2.0)
}

// ---------------------------------------------------------------------------------------
// Row analysis (pure)
// ---------------------------------------------------------------------------------------

/// Edges found in one row, in pixel-edge coordinates of the row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edges {
    pub sprite_l: f32,
    pub sprite_r: f32,
    /// Centroid of the left and right hairline; `None` when no line is visible.
    pub line_l: Option<f32>,
    pub line_r: Option<f32>,
}

impl Edges {
    /// Left and right gap error in px: the measured distance between sprite edge and line
    /// centre, minus the designed one. Positive: the overlay is wider than the sprite.
    pub fn mismatch(&self) -> (Option<f32>, Option<f32>) {
        let want = GAP + LINE_W / 2.0;
        (
            self.line_l.map(|l| (self.sprite_l - l) - want),
            self.line_r.map(|r| (r - self.sprite_r) - want),
        )
    }
}

/// Reads the sprite edges (from blue minus red, which is 0 on the stage and on the red lines)
/// and the line centroids (from the darkening of green outside the sprite) out of a BGRA row.
pub fn analyse_row(bgra: &[u8]) -> Option<Edges> {
    let px = bgra.as_chunks::<4>().0;
    let n = px.len();
    if n < 64 {
        return None;
    }
    let d = |p: &[u8; 4]| p[0] as f32 - p[2] as f32; // B - R
    let mid = n / 2;
    let d_in = (d(&px[mid - 1]) + d(&px[mid]) + d(&px[mid + 1])) / 3.0;
    if d_in < 25.0 {
        return None;
    }
    let g_in = (px[mid][1] as f32 + px[mid - 1][1] as f32) / 2.0;
    let cov: Vec<f32> = px.iter().map(|p| (d(p) / d_in).clamp(0.0, 1.0)).collect();
    let half = n / 2;
    let sprite_l = half as f32 - cov[..half].iter().sum::<f32>();
    let sprite_r = half as f32 + cov[half..].iter().sum::<f32>();
    let line = |range: std::ops::Range<usize>| -> Option<f32> {
        let (mut sa, mut sax) = (0.0f32, 0.0f32);
        for x in range {
            // Darkening of green that the sprite's own coverage does not explain.
            let dark = (BG - px[x][1] as f32) - cov[x] * (BG - g_in);
            let a = (dark / BG).clamp(0.0, 1.0);
            sa += a;
            sax += a * (x as f32 + 0.5);
        }
        (sa > 0.5).then(|| sax / sa)
    };
    Some(Edges { sprite_l, sprite_r, line_l: line(0..half), line_r: line(half..n) })
}

// ---------------------------------------------------------------------------------------
// Summary (pure)
// ---------------------------------------------------------------------------------------

/// One captured frame.
#[derive(Clone, Copy, Debug)]
pub struct Rec {
    /// `SystemRelativeTime`, 100 ns.
    pub t: i64,
    pub edges: Option<Edges>,
    /// Where the mid-grey of the blurred stage step sits in the row (px), `--mg-backdrop` only.
    pub cross: Option<f32>,
}

/// The 50 % crossing of the stage's dark | light step in the middle 300 px of a BGRA row.
pub fn step_crossing(bgra: &[u8]) -> Option<f32> {
    let n = bgra.len() / 4;
    let (a, b) = (n / 2 - 150, n / 2 + 150);
    let grey: Vec<f32> = bgra[a * 4..b * 4].as_chunks::<4>().0.iter().map(|p| measure::grey(p)).collect();
    measure::crossing(&grey, stage::DARK as f32, stage::LIGHT as f32).map(|x| x + a as f32)
}

#[derive(Debug, Default)]
pub struct Summary {
    pub frames: usize,
    pub analysed: usize,
    /// Consecutive analysed pairs in which the sprite / the overlay moved by more than 0.05 px.
    pub sprite_moved: usize,
    pub overlay_moved: usize,
    pub moving_frames: usize,
    /// Frames whose left or right gap error (minus the baseline) is at least 0.5 / 1 px.
    pub off_half: usize,
    pub off_one: usize,
    pub max_abs: f32,
    /// Histogram of the gap error (both sides), rounded to whole px.
    pub hist: BTreeMap<i32, usize>,
    /// Frame intervals longer than 1.5 frames of the display.
    pub long_gaps: usize,
    pub max_gap_ms: f32,
    /// Median of (width error / width speed), ms: positive = the overlay is ahead of the sprite.
    pub lead_ms: Option<f32>,
    pub mean_err: f32,
    /// The first frames with an error of 0.5 px or more: (index among the moving frames, worst error).
    pub offenders: Vec<(usize, f32)>,
}

/// Mean gap error of the frames, per side: the static offset of this measurement (anti-aliasing,
/// the line's centroid), to subtract from the moving frames.
pub fn baseline(recs: &[Rec]) -> (f32, f32) {
    let (mut l, mut r, mut n) = (0.0, 0.0, 0.0);
    for e in recs.iter().filter_map(|r| r.edges) {
        if let (Some(a), Some(b)) = e.mismatch() {
            l += a;
            r += b;
            n += 1.0;
        }
    }
    if n == 0.0 {
        (0.0, 0.0)
    } else {
        (l / n, r / n)
    }
}

pub fn summarize(recs: &[Rec], base: (f32, f32), frame_ms: f32) -> Summary {
    let mut s = Summary { frames: recs.len(), ..Default::default() };
    let mut leads = Vec::new();
    let mut errs = 0.0f32;
    let mut err_n = 0usize;
    for (i, rec) in recs.iter().enumerate() {
        if i > 0 {
            let gap = (rec.t - recs[i - 1].t) as f32 / 10_000.0;
            s.max_gap_ms = s.max_gap_ms.max(gap);
            if gap > 1.5 * frame_ms {
                s.long_gaps += 1;
            }
        }
        let Some(e) = rec.edges else { continue };
        s.analysed += 1;
        let (ml, mr) = e.mismatch();
        let mut worst = 0.0f32;
        for (m, b) in [(ml, base.0), (mr, base.1)] {
            match m {
                Some(m) => {
                    let err = m - b;
                    worst = worst.max(err.abs());
                    *s.hist.entry(err.round() as i32).or_default() += 1;
                    errs += err;
                    err_n += 1;
                }
                // A hairline that is not there: counts as a gross error.
                None => worst = worst.max(GAP + LINE_W),
            }
        }
        s.max_abs = s.max_abs.max(worst);
        if worst >= 0.5 {
            s.off_half += 1;
            if s.offenders.len() < 12 {
                s.offenders.push((i, worst));
            }
        }
        if worst >= 1.0 {
            s.off_one += 1;
        }
        if let Some(prev) = i.checked_sub(1).and_then(|j| recs[j].edges) {
            let (dl, dr) = (e.sprite_l - prev.sprite_l, e.sprite_r - prev.sprite_r);
            let moved_sprite = dl.abs() > 0.05 || dr.abs() > 0.05;
            let moved_overlay = match (e.line_l, prev.line_l, e.line_r, prev.line_r) {
                (Some(a), Some(b), Some(c), Some(d)) => (a - b).abs() > 0.05 || (c - d).abs() > 0.05,
                _ => true,
            };
            s.sprite_moved += moved_sprite as usize;
            s.overlay_moved += moved_overlay as usize;
            s.moving_frames += (moved_sprite || moved_overlay) as usize;
            let dt = (rec.t - recs[i - 1].t) as f32 / 10_000.0;
            let speed = ((e.sprite_r - e.sprite_l) - (prev.sprite_r - prev.sprite_l)) / dt.max(0.1);
            if speed.abs() > 0.15 {
                if let (Some(a), Some(b)) = (ml, mr) {
                    leads.push(((a - base.0) + (b - base.1)) / speed);
                }
            }
        }
    }
    if err_n > 0 {
        s.mean_err = errs / err_n as f32;
    }
    leads.sort_by(|a, b| a.partial_cmp(b).unwrap());
    s.lead_ms = leads.get(leads.len() / 2).copied();
    s
}

fn print_summary(label: &str, s: &Summary) {
    println!(
        "[{label}] captured {} frames, analysed {}; sprite moved on {}, overlay moved on {} of {} moving; long frame gaps (>1.5 frames) {}, longest {:.1} ms",
        s.frames, s.analysed, s.sprite_moved, s.overlay_moved, s.moving_frames, s.long_gaps, s.max_gap_ms
    );
    let pct = |n: usize| 100.0 * n as f32 / s.analysed.max(1) as f32;
    println!(
        "[{label}] MISMATCH (|edge error| vs the static baseline): >= 0.5 px on {} frames ({:.1} %), >= 1 px on {} frames ({:.1} %), max {:.2} px, mean {:+.2} px",
        s.off_half,
        pct(s.off_half),
        s.off_one,
        pct(s.off_one),
        s.max_abs,
        s.mean_err
    );
    println!(
        "[{label}] error histogram (px: edges): {:?}; overlay leads the sprite by {} ms (median)",
        s.hist,
        s.lead_ms.map_or("n/a".into(), |l| format!("{l:+.2}"))
    );
    if !s.offenders.is_empty() {
        println!("[{label}] first off frames (index of {}, worst error px): {:.2?}", s.frames, s.offenders);
    }
}

// ---------------------------------------------------------------------------------------
// The rig
// ---------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Approach {
    /// (1) Both set in the same UI-thread tick, then both committed.
    Tick,
    /// (2) Sprite on a WinComp expression/keyframe animation, overlay redrawn for the same time.
    Anim,
}

#[derive(Clone, Copy, Debug)]
pub struct Cfg {
    pub approach: Approach,
    pub secs: f32,
    /// Draw and present the overlay before the WinComp update (default), or after.
    pub present_first: bool,
    /// `Compositor::RequestCommitAsync` after the WinComp update, `DComp::Commit` after the present.
    pub explicit_commit: bool,
    /// Add the real overlay-only glass item to the scene (cost run; hides the hairlines' gap).
    pub glass_overlay: bool,
    /// Overlay time offset for [`Approach::Anim`], ms.
    pub lead_ms: f32,
    /// Run the GPU / CPU cost phases.
    pub cost: bool,
    /// Busy threads started for the measured run (a stress test of the tick's timing).
    pub load: u32,
    /// UI thread priority while animating: 0 normal, 1 above normal, 2 highest.
    pub prio: u32,
    /// Check the backdrop under the glass instead of the overlay: no tint, no hairlines, the bar
    /// centred on the stage's sharp split.
    pub backdrop: bool,
    /// Control: the sprite does not resize.
    pub still: bool,
    /// Approach 4: sprites fixed at the widest size, only the clip animates.
    pub clip: bool,
    /// Post delay of the frame clock's tick, in frames of the display (the clock's own default is 0.5).
    pub delay: f64,
    /// Busy-wait at the start of every tick, us: stands for layout and drawing work before the updates.
    pub work_us: f32,
}

const CMD_TICK: usize = 1;
const WM_COMMAND_FOR_HOOK: u32 = WM_APP + 7;

struct Items {
    line_l: ItemId,
    line_r: ItemId,
    glass: Option<ItemId>,
}

pub struct Rig {
    pub bar: Bar,
    /// Keeps the stage window alive.
    _stage: Stage,
    clock: AnimClock,
    items: Items,
    cfg: Cfg,
    mon: MonitorInfo,
    bar_pos: (i32, i32),
    /// Screen x of the stage's light/dark split.
    split_x: i32,
    /// Animation epoch, QPC 100 ns.
    t0: i64,
    animating: bool,
    anim_installed: bool,
    pub tick_us: Vec<f32>,
    pub present_us: Vec<f32>,
    pub comp_us: Vec<f32>,
}

fn line_quad(x: f32) -> Quad {
    Quad {
        rect: RectF { x, y: GLASS_Y, w: LINE_W, h: GLASS_H },
        corner_radius_px: 0.0,
        fill: Fill::Solid([1.0, 0.0, 0.0, 1.0]),
        image: None,
        opacity: 1.0,
    }
}

fn glass_item(w: f32) -> GlassItem {
    GlassItem {
        centre: [CX as i32, (GLASS_Y + GLASS_H / 2.0) as i32],
        params: GlassParams {
            size_px: [w.round(), GLASS_H],
            corner_radius_px: 28.0,
            overlay: true,
            ..Default::default()
        },
    }
}

fn us_since(t: Instant) -> f32 {
    t.elapsed().as_secs_f32() * 1.0e6
}

impl Rig {
    fn new(cfg: Cfg, mon: MonitorInfo, stage_rect: [i32; 4], split_x: i32) -> Result<Self, String> {
        let stage = Stage::new(stage_rect[0], stage_rect[1], stage_rect[2], stage_rect[3])?;
        let bar_pos = if cfg.backdrop { (split_x - WIN_W / 2, mon.y + 500) } else { (split_x + 120, mon.y + 500) };
        let opts = Options {
            glass: Glass::Plain,
            tint: (!cfg.backdrop).then_some(TINT),
            order: Order::WinCompFirst,
            layered: false,
            commit: true,
            rect: [bar_pos.0, bar_pos.1, WIN_W, WIN_H],
            margin: 18,
            radius: 28.0,
        };
        let mut bar = Bar::create(opts)?;
        let ids = std::mem::take(&mut bar.content.quad_ids);
        for id in ids {
            bar.content.scene.remove(id);
        }
        let (l, r) = edges_of(W_MIN);
        let line_l = bar.content.scene.insert(10, ItemKind::Quad(line_quad(l - GAP - LINE_W)));
        let line_r = bar.content.scene.insert(11, ItemKind::Quad(line_quad(r + GAP)));
        let glass = cfg.glass_overlay.then(|| bar.content.scene.insert(5, ItemKind::Glass(glass_item(W_MIN))));
        let clock = AnimClock::start(
            // SAFETY: a plain call.
            unsafe { GetCurrentThreadId() },
            CMD_TICK,
            0,
            // The clock delays its tick by half of the frame time it is given: scale it to the
            // asked delay (`--mg-delay`, in frames; at least 0.1 ms of frame so the timer exists).
            (1000.0 / mon.refresh_hz.max(30) as f64) * (cfg.delay / 0.5).max(0.001),
        )
        .map_err(|e| format!("AnimClock: {e}"))?;
        let mut rig = Self {
            bar,
            _stage: stage,
            clock,
            items: Items { line_l, line_r, glass },
            cfg,
            mon,
            bar_pos,
            split_x,
            t0: 0,
            animating: false,
            anim_installed: false,
            tick_us: Vec::new(),
            present_us: Vec::new(),
            comp_us: Vec::new(),
        };
        if cfg.clip {
            // The sprites at the widest size, once; the clip does the rest.
            let (l, _) = edges_of(W_MAX);
            rig.bar.comp.as_ref().ok_or("no comp")?.set_glass_rect(l, GLASS_Y, W_MAX, GLASS_H)?;
        }
        rig.set_static(520.0)?;
        Ok(rig)
    }

    /// Both sides at width `w`, now.
    fn set_static(&mut self, w: f32) -> Result<(), String> {
        self.set_overlay(w);
        self.bar.content.draw()?;
        self.apply_comp(w)?;
        let comp = self.bar.comp.as_ref().ok_or("no comp")?;
        comp.commit()?;
        // SAFETY: a plain call on the live device.
        unsafe { self.bar.dcomp.device.Commit() }.map_err(|e| format!("Commit: {e}"))
    }

    /// The WinComp side at width `w`: resize and move the sprites, or only the clip (approach 4).
    fn apply_comp(&self, w: f32) -> Result<(), String> {
        let comp = self.bar.comp.as_ref().ok_or("no comp")?;
        let (l, _) = edges_of(w);
        if self.cfg.clip {
            let (fixed_l, _) = edges_of(W_MAX);
            comp.set_clip_rect(l - fixed_l, w, GLASS_H)
        } else {
            comp.set_glass_rect(l, GLASS_Y, w, GLASS_H)
        }
    }

    fn set_overlay(&mut self, w: f32) {
        let (l, r) = edges_of(w);
        let scene = &mut self.bar.content.scene;
        scene.set_quad(self.items.line_l, &line_quad(l - GAP - LINE_W));
        scene.set_quad(self.items.line_r, &line_quad(r + GAP));
        if let Some(g) = self.items.glass {
            scene.set_glass(g, &glass_item(w));
        }
    }

    /// Replaces the per-frame sprite updates by expression animations over one looping scalar
    /// (approach 2). The overlay still has to be redrawn per frame.
    fn install_animation(&mut self) -> Result<(), String> {
        let e = |what: &'static str| move |err: windows::core::Error| format!("{what}: {err}");
        let comp = self.bar.comp.as_ref().ok_or("no comp")?;
        let c = &comp.compositor;
        let props = c.CreatePropertySet().map_err(e("CreatePropertySet"))?;
        props.InsertScalar(h!("W"), W_MIN).map_err(e("InsertScalar"))?;
        let kf = c.CreateScalarKeyFrameAnimation().map_err(e("CreateScalarKeyFrameAnimation"))?;
        const STEPS: u32 = 300;
        for k in 0..=STEPS {
            let p = k as f32 / STEPS as f32;
            kf.InsertKeyFrame(p, width_at(p * PERIOD_MS)).map_err(e("InsertKeyFrame"))?;
        }
        kf.SetDuration(TimeSpan { Duration: (PERIOD_MS * 10_000.0) as i64 }).map_err(e("SetDuration"))?;
        kf.SetIterationBehavior(AnimationIterationBehavior::Forever).map_err(e("SetIterationBehavior"))?;
        let kf: CompositionAnimation = kf.cast().map_err(e("kf cast"))?;
        let props_obj: CompositionObject = props.cast().map_err(e("props cast"))?;
        props_obj.StartAnimation(h!("W"), &kf).map_err(e("StartAnimation(W)"))?;
        let expr = |text: &windows::core::HSTRING| -> Result<ExpressionAnimation, String> {
            let x = c.CreateExpressionAnimationWithExpression(text).map_err(e("CreateExpressionAnimation"))?;
            x.SetReferenceParameter(h!("P"), &props_obj).map_err(e("SetReferenceParameter"))?;
            Ok(x)
        };
        let size = expr(&format!("Vector2(P.W, {GLASS_H})").into())?;
        let offset = expr(&format!("Vector3({CX} - P.W * 0.5, {GLASS_Y}, 0)").into())?;
        let size: CompositionAnimation = size.cast().map_err(e("size cast"))?;
        let offset: CompositionAnimation = offset.cast().map_err(e("offset cast"))?;
        for s in [&comp.glass, &comp.tint] {
            let o: CompositionObject = s.cast().map_err(e("sprite cast"))?;
            o.StartAnimation(h!("Size"), &size).map_err(e("StartAnimation(Size)"))?;
            o.StartAnimation(h!("Offset"), &offset).map_err(e("StartAnimation(Offset)"))?;
        }
        let g: CompositionObject = comp.geometry.cast().map_err(e("geometry cast"))?;
        g.StartAnimation(h!("Size"), &size).map_err(e("StartAnimation(geometry Size)"))?;
        comp.commit()?;
        self.anim_installed = true;
        // The animation runs from about now.
        self.t0 = qpc_100ns();
        Ok(())
    }

    fn remove_animation(&mut self) -> Result<(), String> {
        let comp = self.bar.comp.as_ref().ok_or("no comp")?;
        for s in [&comp.glass, &comp.tint] {
            let o: CompositionObject = s.cast().map_err(|e| format!("cast: {e}"))?;
            let _ = o.StopAnimation(h!("Size"));
            let _ = o.StopAnimation(h!("Offset"));
        }
        let g: CompositionObject = comp.geometry.cast().map_err(|e| format!("cast: {e}"))?;
        let _ = g.StopAnimation(h!("Size"));
        self.anim_installed = false;
        Ok(())
    }

    /// One animation tick on the UI thread.
    fn on_tick(&mut self, tick_at: i64) -> Result<(), String> {
        let began = Instant::now();
        let ms = (tick_at - self.t0) as f32 / 10_000.0;
        // Counted from the compositor's tick, not from this thread's wake-up.
        let spin_until = tick_at + (self.cfg.work_us * 10.0) as i64;
        while qpc_100ns() < spin_until {
            std::hint::spin_loop();
        }
        match self.cfg.approach {
            Approach::Tick => {
                // `still`: the sprite stays at 520 px and only the hairlines jitter to force frames
                // (the control of `--mg-backdrop`: what the measurement shows when nothing resizes).
                let w = if self.cfg.still { 520.0 } else { width_at(ms) };
                // `lead_ms` skews the overlay on purpose: the control that proves the rig sees a
                // mismatch (4.17 ms = one frame at 240 Hz).
                let overlay_w = if self.cfg.still {
                    520.0 + (self.tick_us.len() % 2) as f32
                } else {
                    width_at(ms + self.cfg.lead_ms)
                };
                self.set_overlay(overlay_w);
                let (mut present_us, mut comp_us) = (0.0, 0.0);
                let mut do_present = |me: &mut Self| -> Result<(), String> {
                    let t = Instant::now();
                    me.bar.content.draw()?;
                    if me.cfg.explicit_commit {
                        // SAFETY: a plain call on the live device.
                        unsafe { me.bar.dcomp.device.Commit() }.map_err(|e| format!("Commit: {e}"))?;
                    }
                    present_us = us_since(t);
                    Ok(())
                };
                let mut do_comp = |me: &mut Self| -> Result<(), String> {
                    let t = Instant::now();
                    me.apply_comp(w)?;
                    if me.cfg.explicit_commit {
                        me.bar.comp.as_ref().ok_or("no comp")?.commit()?;
                    }
                    comp_us = us_since(t);
                    Ok(())
                };
                if self.cfg.present_first {
                    do_present(self)?;
                    do_comp(self)?;
                } else {
                    do_comp(self)?;
                    do_present(self)?;
                }
                self.present_us.push(present_us);
                self.comp_us.push(comp_us);
            }
            Approach::Anim => {
                // The sprite moves by itself; only the overlay is redrawn, for the time the
                // animation is at when this frame is composed.
                let w = width_at(ms + self.cfg.lead_ms);
                self.set_overlay(w);
                let t = Instant::now();
                self.bar.content.draw()?;
                if self.cfg.explicit_commit {
                    // SAFETY: a plain call on the live device.
                    unsafe { self.bar.dcomp.device.Commit() }.map_err(|e| format!("Commit: {e}"))?;
                }
                self.present_us.push(us_since(t));
            }
        }
        self.tick_us.push(us_since(began));
        Ok(())
    }

    /// Runs the message loop for `secs`; ticks animate when `animate`.
    fn run_for(&mut self, secs: f32, animate: bool) -> Result<(), String> {
        self.animating = animate;
        let until = Instant::now() + Duration::from_secs_f32(secs);
        if animate {
            if self.cfg.approach == Approach::Anim && !self.anim_installed {
                self.install_animation()?;
            }
            if self.cfg.approach == Approach::Tick {
                self.t0 = qpc_100ns();
            }
            self.clock.set_running(true);
            let level = match self.cfg.prio {
                0 => THREAD_PRIORITY_NORMAL,
                1 => THREAD_PRIORITY_ABOVE_NORMAL,
                _ => THREAD_PRIORITY_HIGHEST,
            };
            // SAFETY: the pseudo handle of the current thread is always valid.
            let _ = unsafe { SetThreadPriority(GetCurrentThread(), level) };
        }
        let shared = self.clock.shared();
        let mut msg = MSG::default();
        let mut failure = None;
        while Instant::now() < until {
            if animate {
                // SAFETY: the standard message loop on the thread that owns the windows.
                unsafe {
                    if !GetMessageW(&mut msg, None, 0, 0).as_bool() {
                        break;
                    }
                    if msg.hwnd.0.is_null() && msg.message == WM_COMMAND_FOR_HOOK && msg.wParam.0 == CMD_TICK {
                        let at = shared.tick_at.load(std::sync::atomic::Ordering::SeqCst);
                        if let Err(e) = self.on_tick(at) {
                            failure = Some(e);
                        }
                        shared.pending.store(false, std::sync::atomic::Ordering::SeqCst);
                        if failure.is_some() {
                            break;
                        }
                        continue;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            } else {
                // SAFETY: as above.
                unsafe {
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                thread::sleep(Duration::from_millis(20));
            }
        }
        if animate {
            self.clock.set_running(false);
            // SAFETY: as above.
            let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_NORMAL) };
            // A tick may still be queued: drop it.
            // SAFETY: as above.
            unsafe {
                while PeekMessageW(&mut msg, None, WM_COMMAND_FOR_HOOK, WM_COMMAND_FOR_HOOK, PM_REMOVE).as_bool() {}
            }
            shared.pending.store(false, std::sync::atomic::Ordering::SeqCst);
        }
        self.animating = false;
        failure.map_or(Ok(()), Err)
    }

    /// The measured run: a static stretch (baseline), the animation, a static stretch.
    fn measure(&mut self, label: &str) -> Result<Summary, String> {
        let d3d = D3d::new().map_err(|e| format!("D3d: {e}"))?;
        let item = item_for_monitor(self.mon.handle).map_err(|e| format!("capture item: {e}"))?;
        let recs: Arc<Mutex<Vec<Rec>>> = Arc::new(Mutex::new(Vec::with_capacity(8192)));
        let sink = recs.clone();
        let rect = LocalRect {
            x: self.bar_pos.0 - self.mon.x,
            y: self.bar_pos.1 - self.mon.y + (GLASS_Y + GLASS_H / 2.0) as i32,
            w: WIN_W as u32,
            h: 1,
        };
        let backdrop_mode = self.cfg.backdrop;
        let mut reader = Reader::default();
        let mut buf: Option<Vec<u8>> = Some(Vec::new());
        let session = CaptureSession::start(
            d3d,
            item,
            SessionOptions { min_update_100ns: Some(1), buffers: 8, every_frame: true, dirty_report: false },
            move |d3d, view| {
                buf = reader.read(d3d, &view.texture, view.size, rect, buf.take().unwrap_or_default());
                let edges = buf.as_deref().and_then(analyse_row);
                let cross = if backdrop_mode { buf.as_deref().and_then(step_crossing) } else { None };
                sink.lock().unwrap_or_else(|p| p.into_inner()).push(Rec { t: view.time, edges, cross });
            },
        )
        .map_err(|e| format!("capture: {e}"))?;
        // Static, so the baseline has frames: the capture delivers frames only when the screen
        // changes, so nudge it with a redraw of the same width while we wait.
        self.set_static(520.0)?;
        self.run_for(0.4, false)?;
        let anim_from = qpc_100ns();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let hogs: Vec<_> = (0..self.cfg.load)
            .map(|_| {
                let stop = stop.clone();
                thread::spawn(move || {
                    let mut x = 1u64;
                    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                        x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(1));
                    }
                })
            })
            .collect();
        self.run_for(self.cfg.secs, true)?;
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        for h in hogs {
            let _ = h.join();
        }
        let anim_to = qpc_100ns();
        // Back to the static rect so the tail is a baseline too.
        if self.cfg.approach == Approach::Anim {
            self.remove_animation()?;
        }
        self.set_static(520.0)?;
        self.run_for(0.4, false)?;
        drop(session);
        let all = recs.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let frame_ms = 1000.0 / self.mon.refresh_hz.max(30) as f32;
        let (head, rest): (Vec<Rec>, Vec<Rec>) = all.iter().copied().partition(|r| r.t < anim_from - 1_000_000);
        let moving: Vec<Rec> = rest.iter().copied().filter(|r| r.t >= anim_from + 2_000_000 && r.t <= anim_to).collect();
        if backdrop_mode {
            // What moves under a resizing sprite: the blurred step must stay where the stage's split is.
            let split = (self.split_x - self.bar_pos.0) as f32;
            let xs: Vec<f32> = moving.iter().filter_map(|r| r.cross).collect();
            let still: Vec<f32> = head.iter().filter_map(|r| r.cross).collect();
            let med = |v: &[f32]| {
                let mut s = v.to_vec();
                s.sort_by(|a, b| a.partial_cmp(b).unwrap());
                s.get(s.len() / 2).copied().unwrap_or(f32::NAN)
            };
            let m = med(&xs);
            let dev = |d: f32| xs.iter().filter(|x| (**x - m).abs() > d).count();
            let (lo, hi) = xs.iter().fold((f32::MAX, f32::MIN), |(l, h), x| (l.min(*x), h.max(*x)));
            println!(
                "[{label}] backdrop under the resizing glass: split at x {split:.1} in the window; step crossing in {} moving frames: median {m:.2}, min {lo:.2}, max {hi:.2}; frames more than 0.5 px / 1 px / 2 px from the median: {} / {} / {} (static frames seen: {}, median {:.2})",
                xs.len(),
                dev(0.5),
                dev(1.0),
                dev(2.0),
                still.len(),
                med(&still)
            );
            return Ok(Summary::default());
        }
        let base = baseline(&head);
        println!(
            "[{label}] baseline (static, {} frames): left {:+.2} px, right {:+.2} px",
            head.len(),
            base.0,
            base.1
        );
        let s = summarize(&moving, base, frame_ms);
        print_summary(label, &s);
        Ok(s)
    }
}

// ---------------------------------------------------------------------------------------
// Cost
// ---------------------------------------------------------------------------------------

fn ft(f: FILETIME) -> f64 {
    ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 1.0e7
}

fn cpu_seconds() -> f64 {
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: plain call with live out pointers.
    let _ = unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) };
    ft(k) + ft(u)
}

fn find_pid(exe: &str) -> u32 {
    crate::find_pid(exe).unwrap_or(0)
}

fn stats(v: &[f32]) -> String {
    if v.is_empty() {
        return "n/a".into();
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mean = s.iter().sum::<f32>() / s.len() as f32;
    format!("mean {mean:.0} us, p50 {:.0}, p95 {:.0}, max {:.0} (n {})", s[s.len() / 2], s[(s.len() as f32 * 0.95) as usize], s[s.len() - 1], s.len())
}

impl Rig {
    /// Idle / animating A/B with `typeperf` on `dwm.exe` and this process.
    fn cost(&mut self, rounds: u32) -> Result<(), String> {
        let pids = [find_pid("dwm.exe"), unsafe { GetCurrentProcessId() }];
        let mut runs: [Vec<[measure::GpuUse; 2]>; 2] = [Vec::new(), Vec::new()];
        let mut cpu = [0.0f64; 2];
        let mut wall = [0.0f64; 2];
        for _ in 0..rounds {
            for (slot, animate) in [(0usize, false), (1, true)] {
                self.set_static(520.0)?;
                self.run_for(0.5, false)?;
                if animate {
                    self.tick_us.clear();
                    self.present_us.clear();
                    self.comp_us.clear();
                    if self.cfg.approach == Approach::Anim && self.anim_installed {
                        self.remove_animation()?;
                    }
                }
                let sampler = thread::spawn(move || measure::gpu_use(&pids, 5));
                thread::sleep(Duration::from_millis(1300));
                let (c0, w0) = (cpu_seconds(), Instant::now());
                self.run_for(4.0, animate)?;
                let (c1, w1) = (cpu_seconds(), w0.elapsed().as_secs_f64());
                cpu[slot] += c1 - c0;
                wall[slot] += w1;
                if let Ok(Ok(u)) = sampler.join() {
                    if u.len() == 2 {
                        println!(
                            "[cost {}] dwm.exe 3D {:.2} %, this process 3D {:.2} % (all engines {:.2} %)",
                            if animate { "animating" } else { "idle     " },
                            u[0].engine_3d,
                            u[1].engine_3d,
                            u[1].all
                        );
                        runs[slot].push([u[0], u[1]]);
                    }
                }
            }
        }
        let mean = |v: &Vec<[measure::GpuUse; 2]>, i: usize, f: fn(&measure::GpuUse) -> f32| {
            v.iter().map(|u| f(&u[i])).sum::<f32>() / v.len().max(1) as f32
        };
        let d3 = |u: &measure::GpuUse| u.engine_3d;
        println!(
            "[cost] means over {rounds} rounds: dwm.exe idle {:.2} % -> animating {:.2} % ({:+.2} points); this process 3D idle {:.2} % -> animating {:.2} %",
            mean(&runs[0], 0, d3),
            mean(&runs[1], 0, d3),
            mean(&runs[1], 0, d3) - mean(&runs[0], 0, d3),
            mean(&runs[0], 1, d3),
            mean(&runs[1], 1, d3)
        );
        println!(
            "[cost] this process CPU: idle {:.2} % of one core, animating {:.2} % of one core",
            100.0 * cpu[0] / wall[0].max(1e-9),
            100.0 * cpu[1] / wall[1].max(1e-9)
        );
        println!("[cost] UI-thread tick handler: {}", stats(&self.tick_us));
        println!("[cost]   of which draw + present (+ DComp commit): {}", stats(&self.present_us));
        println!("[cost]   of which WinComp update (+ commit): {}", stats(&self.comp_us));
        Ok(())
    }
}

/// Entry point of `--magnify`.
pub fn run(cfg: Cfg, mon: MonitorInfo, stage_rect: [i32; 4], split_x: i32, shot: Option<&str>) -> Result<(), String> {
    println!("magnify: {cfg:?}");
    let mut rig = Rig::new(cfg, mon, stage_rect, split_x)?;
    // Let DWM compose the first frames, then settle.
    rig.run_for(1.5, false)?;
    let mut s = rig.measure("magnify")?;
    if cfg.approach == Approach::Anim {
        // Calibrate the overlay's time offset once: the animation's real start is not known.
        if let Some(lead) = s.lead_ms {
            let better = rig.cfg.lead_ms - lead;
            println!("[magnify] calibration: lead {lead:+.2} ms, so overlay offset {:+.2} ms -> {better:+.2} ms", rig.cfg.lead_ms);
            rig.cfg.lead_ms = better;
            s = rig.measure("magnify (calibrated)")?;
        }
    }
    let _ = (&s, shot);
    if cfg.cost {
        rig.cost(2)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A BGRA row: stage grey, a blue-tinted sprite on `[l, r)` and red lines.
    fn row(l: f32, r: f32, line_l: f32, line_r: f32) -> Vec<u8> {
        let inside = [182u8, 122, 98]; // B, G, R
        let mut out = Vec::new();
        for x in 0..720 {
            let cov = |a: f32, b: f32| (b.min(x as f32 + 1.0) - a.max(x as f32)).clamp(0.0, 1.0);
            let c = cov(l, r);
            let mut px = [0.0f32; 3];
            for (i, p) in px.iter_mut().enumerate() {
                *p = BG * (1.0 - c) + inside[i] as f32 * c;
            }
            for (a, b) in [(line_l, line_l + LINE_W), (line_r, line_r + LINE_W)] {
                let k = cov(a, b);
                let red = [0.0, 0.0, 255.0];
                for (i, p) in px.iter_mut().enumerate() {
                    *p = *p * (1.0 - k) + red[i] * k;
                }
            }
            out.extend_from_slice(&[px[0].round() as u8, px[1].round() as u8, px[2].round() as u8, 255]);
        }
        out
    }

    #[test]
    fn the_curve_swings_between_the_extremes_and_repeats() {
        assert_eq!(width_at(0.0), W_MIN);
        assert!((width_at(300.0) - W_MAX).abs() < 1e-3);
        assert!((width_at(600.0) - W_MIN).abs() < 1e-3);
        assert!((width_at(150.0) - 530.0).abs() < 1e-3);
        assert_eq!(width_at(75.0), width_at(675.0));
        // Symmetric: the shrink mirrors the grow.
        assert!((width_at(100.0) - width_at(500.0)).abs() < 1e-3);
    }

    #[test]
    fn a_row_in_sync_reads_zero_mismatch_at_any_subpixel_position() {
        for l in [100.0f32, 100.4, 133.75, 160.5] {
            let r = 720.0 - l + 0.3;
            let bytes = row(l, r, l - GAP - LINE_W, r + GAP);
            let e = analyse_row(&bytes).expect("edges");
            assert!((e.sprite_l - l).abs() < 0.08, "{l}: {e:?}");
            assert!((e.sprite_r - r).abs() < 0.08, "{r}: {e:?}");
            let (ml, mr) = e.mismatch();
            assert!(ml.unwrap().abs() < 0.2, "{l}: {ml:?}");
            assert!(mr.unwrap().abs() < 0.2, "{r}: {mr:?}");
        }
    }

    #[test]
    fn a_lagging_overlay_shows_as_a_signed_gap_error() {
        // Sprite already 3 px wider on each side than the overlay: lines too far in (negative).
        let (l, r) = (150.0, 570.0);
        let bytes = row(l, r, l - GAP - LINE_W + 3.0, r + GAP - 3.0);
        let (ml, mr) = analyse_row(&bytes).unwrap().mismatch();
        assert!((ml.unwrap() + 3.0).abs() < 0.2, "{ml:?}");
        assert!((mr.unwrap() + 3.0).abs() < 0.2, "{mr:?}");
        // Overlay 2 px wider than the sprite: positive.
        let bytes = row(l, r, l - GAP - LINE_W - 2.0, r + GAP + 2.0);
        let (ml, mr) = analyse_row(&bytes).unwrap().mismatch();
        assert!((ml.unwrap() - 2.0).abs() < 0.2, "{ml:?}");
        assert!((mr.unwrap() - 2.0).abs() < 0.2, "{mr:?}");
    }

    #[test]
    fn a_row_without_a_sprite_is_not_analysed() {
        assert!(analyse_row(&vec![215u8; 720 * 4]).is_none());
    }

    #[test]
    fn the_summary_counts_frames_off_by_the_threshold() {
        let rec = |t: i64, l: f32, off: f32| {
            let r = 720.0 - l;
            let bytes = row(l, r, l - GAP - LINE_W + off, r + GAP - off);
            Rec { t, edges: analyse_row(&bytes), cross: None }
        };
        let recs: Vec<Rec> = (0..10)
            .map(|i| rec(i * 41_667, 150.0 - i as f32, if i == 4 { 2.0 } else { 0.0 }))
            .collect();
        let s = summarize(&recs, (0.0, 0.0), 4.1667);
        assert_eq!(s.analysed, 10);
        assert_eq!(s.off_one, 1);
        assert!(s.max_abs > 1.8 && s.max_abs < 2.2, "{}", s.max_abs);
        assert_eq!(s.long_gaps, 0);
    }
}
