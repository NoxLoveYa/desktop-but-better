//! shell-host: spike S1a of docs/shell-design.md section 9. See README.md for what it proves and
//! how to run it.
//!
//! The UI thread owns the bar (window, both composition trees, the wgpu scene) and pumps
//! messages. A worker thread owns the stage window, runs the measurements and asks the UI thread
//! to change the bar through [`Ui::call`].

#![cfg(windows)]

mod effect;
mod host;
mod magnify;
mod measure;
mod stage;
mod system;

use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use host::{Bar, Glass, Options, Order};
use measure::Grabber;
use windows::Win32::{
    Foundation::LPARAM,
    Graphics::Dwm::DwmFlush,
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        },
        Threading::{GetCurrentProcessId, GetCurrentThreadId},
    },
    UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, PostThreadMessageW, SetWindowPos, TranslateMessage,
        ShowWindow, HWND_TOPMOST, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE,
        SW_SHOWNOACTIVATE, WM_APP, WM_QUIT,
    },
};

#[derive(Clone, Debug)]
struct Args {
    glass: Glass,
    tint: Option<[f32; 4]>,
    order: Order,
    layered: bool,
    no_commit: bool,
    no_bar: bool,
    drag: bool,
    gpu: bool,
    transp: bool,
    secondary: bool,
    shot: Option<String>,
    /// `--magnify tick|anim`: the S1a-2 magnification rig instead of the S1a scenario.
    magnify: Option<magnify::Approach>,
    mg: magnify::Cfg,
}

fn parse_args(argv: &[String]) -> Result<Args, String> {
    let mut a = Args {
        glass: Glass::Plain,
        tint: None,
        order: Order::WinCompFirst,
        layered: false,
        no_commit: false,
        no_bar: false,
        drag: false,
        gpu: false,
        transp: false,
        secondary: true,
        shot: None,
        magnify: None,
        mg: magnify::Cfg {
            approach: magnify::Approach::Tick,
            secs: 4.0,
            present_first: true,
            explicit_commit: true,
            glass_overlay: false,
            lead_ms: 0.0,
            cost: false,
            load: 0,
            prio: 0,
            backdrop: false,
            still: false,
            clip: false,
            delay: 0.0,
            work_us: 0.0,
        },
    };
    let mut it = argv.iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().cloned().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--magnify" => {
                a.mg.approach = match value("--magnify")?.as_str() {
                    "tick" => magnify::Approach::Tick,
                    "anim" => magnify::Approach::Anim,
                    other => return Err(format!("--magnify {other}?")),
                };
                a.magnify = Some(a.mg.approach);
            }
            "--mg-secs" => a.mg.secs = value("--mg-secs")?.parse().map_err(|_| "--mg-secs wants a number")?,
            "--mg-lead" => a.mg.lead_ms = value("--mg-lead")?.parse().map_err(|_| "--mg-lead wants ms")?,
            "--mg-comp-first" => a.mg.present_first = false,
            "--mg-no-commit" => a.mg.explicit_commit = false,
            "--mg-glass" => a.mg.glass_overlay = true,
            "--mg-cost" => a.mg.cost = true,
            "--mg-backdrop" => a.mg.backdrop = true,
            "--mg-still" => a.mg.still = true,
            "--mg-clip" => a.mg.clip = true,
            "--mg-work" => a.mg.work_us = value("--mg-work")?.parse().map_err(|_| "--mg-work wants us")?,
            "--mg-delay" => a.mg.delay = value("--mg-delay")?.parse().map_err(|_| "--mg-delay wants frames")?,
            "--mg-prio" => a.mg.prio = value("--mg-prio")?.parse().map_err(|_| "--mg-prio wants 0, 1 or 2")?,
            "--mg-load" => a.mg.load = value("--mg-load")?.parse().map_err(|_| "--mg-load wants a count")?,
            "--glass" => a.glass = parse_glass(&value("--glass")?)?,
            "--tint" => {
                let alpha: f32 = value("--tint")?.parse().map_err(|_| "--tint wants a number")?;
                a.tint = Some([0.08, 0.08, 0.10, alpha]);
            }
            "--order" => {
                a.order = match value("--order")?.as_str() {
                    "wincomp-first" => Order::WinCompFirst,
                    "dcomp-first" => Order::DCompFirst,
                    other => return Err(format!("--order {other}?")),
                }
            }
            "--monitor" => a.secondary = value("--monitor")? != "primary",
            "--shot" => a.shot = Some(value("--shot")?),
            "--layered" => a.layered = true,
            "--no-commit" => a.no_commit = true,
            "--no-bar" => a.no_bar = true,
            "--drag" => a.drag = true,
            "--gpu" => a.gpu = true,
            "--transp" => a.transp = true,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(a)
}

fn parse_glass(s: &str) -> Result<Glass, String> {
    let parts: Vec<&str> = s.split(':').collect();
    let num = |i: usize| -> Result<f32, String> {
        parts
            .get(i)
            .ok_or(format!("--glass {s}: missing field {i}"))?
            .parse()
            .map_err(|_| format!("--glass {s}: bad number"))
    };
    Ok(match parts[0] {
        "plain" => Glass::Plain,
        "blur" => Glass::Blur(num(1)?),
        "veil" => Glass::Veil { sigma: num(1)?, a: num(2)?, slope: num(3)?, base: num(4)? },
        "color" => Glass::Color([num(1)?, num(2)?, num(3)?, num(4)?]),
        other => return Err(format!("--glass {other}?")),
    })
}

// ---------------------------------------------------------------------------------------
// UI thread bridge
// ---------------------------------------------------------------------------------------

type Job = Box<dyn FnOnce(&mut Option<Bar>) -> String + Send>;

#[derive(Clone)]
struct Ui {
    tx: mpsc::Sender<(Job, mpsc::Sender<String>)>,
    tid: u32,
}

impl Ui {
    fn call(&self, job: impl FnOnce(&mut Option<Bar>) -> String + Send + 'static) -> String {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx.send((Box::new(job), reply_tx)).expect("ui thread alive");
        // SAFETY: posts a thread message to the UI thread, which has a message queue.
        let _ = unsafe { PostThreadMessageW(self.tid, WM_APP, Default::default(), LPARAM(0)) };
        reply_rx.recv().expect("ui thread answers")
    }

    fn quit(&self) {
        // SAFETY: as in `call`.
        let _ = unsafe { PostThreadMessageW(self.tid, WM_QUIT, Default::default(), LPARAM(0)) };
    }
}

// ---------------------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------------------

/// Where everything is on the virtual desktop, physical px.
#[derive(Clone, Copy, Debug)]
struct Env {
    bar: [i32; 4],
    margin: i32,
    stage: [i32; 4],
    /// Screen x of the stage's light/dark split.
    split_x: i32,
    /// Screen y of the scan row (inside the glass, above the quads) and of the control row.
    scan_y: i32,
    ctrl_y: i32,
    /// Scan span: x of the first sample and its length.
    scan_x: i32,
    scan_w: i32,
}

/// `cover`: the stage fills the whole monitor (and 480 px beyond its left edge, room for the drag),
/// so DWM has nothing else to compose there. Only valid for a monitor with nothing to its left.
fn layout(mon: [i32; 4], cover: bool) -> Env {
    let (bar_w, bar_h, margin) = (700, 120, 18);
    let (stage_x, stage_y, stage_w, stage_h) = if cover {
        (mon[0] - 240, mon[1], mon[2] + 480, mon[3])
    } else {
        (mon[0] + 200, mon[1] + 300, 1800, 600)
    };
    let split_x = stage_x + stage_w / 2;
    let bar = [split_x - bar_w / 2, mon[1] + 500, bar_w, bar_h];
    Env {
        bar,
        margin,
        stage: [stage_x, stage_y, stage_w, stage_h],
        split_x,
        scan_y: bar[1] + margin + 10,
        ctrl_y: bar[1] - 10,
        scan_x: bar[0] + margin + 12,
        scan_w: bar_w - 2 * margin - 24,
    }
}

fn find_pid(exe: &str) -> Option<u32> {
    // SAFETY: a ToolHelp snapshot walk with a properly sized entry; the snapshot handle is leaked
    // for the life of this short run.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut e = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            if String::from_utf16_lossy(&e.szExeFile[..len]).eq_ignore_ascii_case(exe) {
                return Some(e.th32ProcessID);
            }
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        None
    }
}

// ---------------------------------------------------------------------------------------
// Measurements run on the worker thread
// ---------------------------------------------------------------------------------------

struct Rig {
    env: Env,
    stage: stage::Stage,
    grab: Grabber,
    ui: Ui,
    bar: bool,
}

fn flush(n: u32) {
    for _ in 0..n {
        // SAFETY: a plain call.
        let _ = unsafe { DwmFlush() };
    }
}

impl Rig {
    fn rows(&self) -> Result<(Vec<f32>, Vec<f32>), String> {
        // One grab holds both rows: the control row on top, the glass row at the bottom.
        let e = &self.env;
        let px = self.grab.grab(e.scan_x, e.ctrl_y)?;
        let stride = (e.scan_w * 4) as usize;
        let ctrl = measure::row_grey(&px[..stride]);
        let bar = measure::row_grey(&px[px.len() - stride..]);
        Ok((bar, ctrl))
    }

    /// Edge profile and blur fit of the glass row, and of the control row for reference.
    fn profile(&self, label: &str) -> Result<Option<measure::EdgeFit>, String> {
        let (bar, ctrl) = self.rows()?;
        let cfit = measure::fit_edge(&ctrl);
        let bfit = measure::fit_edge(&bar);
        println!(
            "[{label}] control row: sigma {} (ideal sharp step), levels {:?}",
            cfit.map_or("none".into(), |f| format!("{:.2}", f.sigma)),
            cfit.map(|f| (f.lo.round(), f.hi.round()))
        );
        match bfit {
            Some(f) => println!(
                "[{label}] glass row:   sigma {:.2} px (fit rms {:.2} levels), 10-90 width sigma {}, levels {:.1} .. {:.1}, edge at x0 {:.1} (split at {})",
                f.sigma,
                f.rms,
                measure::width_sigma(&bar).map_or("n/a".into(), |s| format!("{s:.2}")),
                f.lo,
                f.hi,
                f.x0 + self.env.scan_x as f32,
                self.env.split_x
            ),
            None => println!(
                "[{label}] glass row:   no edge (levels {:.1} .. {:.1})",
                bar.first().copied().unwrap_or(0.0),
                bar.last().copied().unwrap_or(0.0)
            ),
        }
        Ok(bfit)
    }

    /// BGRA of one screen pixel.
    fn pixel(&self, x: i32, y: i32) -> Result<[u8; 4], String> {
        let g = Grabber::new(1, 1)?;
        let p = g.grab(x, y)?;
        Ok([p[2], p[1], p[0], p[3]]) // as RGBA
    }

    fn content_check(&self, label: &str) -> Result<(), String> {
        let e = &self.env;
        let red = self.pixel(e.bar[0] + 60, e.bar[1] + 60)?;
        let green = self.pixel(e.bar[0] + e.bar[2] - 60, e.bar[1] + 60)?;
        let glass = self.pixel(e.bar[0] + 200, e.bar[1] + 60)?;
        println!(
            "[{label}] quad red (expect ~229,26,26): {:?}; quad green 50% over glass: {:?}; glass only: {:?}",
            &red[..3], &green[..3], &glass[..3]
        );
        Ok(())
    }

    /// The scripted drag: the stage moves `dx` px per compositor frame; what the glass shows
    /// is compared with the sharp control row of the same grab.
    fn drag(
        &self,
        label: &str,
        fit: Option<measure::EdgeFit>,
        steps: i32,
        dx: i32,
        pace_ms: u64,
    ) -> Result<(), String> {
        let e = &self.env;
        let (lo, hi) = fit.map_or((stage::DARK as f32, stage::LIGHT as f32), |f| (f.lo, f.hi));
        let start = e.stage[0] - steps * dx / 2;
        let mut rows = Vec::new();
        let mut grab_secs = 0.0f32;
        let began = Instant::now();
        for i in 0..steps {
            if pace_ms > 0 {
                // A fixed cadence: step i is due at i * pace_ms.
                let due = Duration::from_millis(i as u64 * pace_ms);
                if let Some(wait) = due.checked_sub(began.elapsed()) {
                    thread::sleep(wait);
                }
            }
            self.stage.move_to(start + i * dx, e.stage[1]);
            self.stage.pump();
            flush(1);
            let grabbed = Instant::now();
            let (bar, ctrl) = self.rows()?;
            grab_secs += grabbed.elapsed().as_secs_f32();
            let c = measure::crossing(&ctrl, stage::DARK as f32, stage::LIGHT as f32);
            let b = measure::crossing(&bar, lo, hi);
            rows.push((began.elapsed().as_secs_f32(), c, b));
        }
        let total = began.elapsed().as_secs_f32();
        let mut lags = Vec::new();
        let (mut ctrl_changes, mut bar_changes) = (0, 0);
        for w in rows.windows(2) {
            if let (Some(c0), Some(c1)) = (w[0].1, w[1].1) {
                if (c1 - c0).abs() > 0.5 {
                    ctrl_changes += 1;
                }
            }
            if let (Some(b0), Some(b1)) = (w[0].2, w[1].2) {
                if (b1 - b0).abs() > 0.25 {
                    bar_changes += 1;
                }
            }
        }
        // Lag in ms: when did the control row show the edge position the glass shows now?
        for (i, &(t, _, b)) in rows.iter().enumerate() {
            if i < 8 {
                continue; // let the first frames settle
            }
            let Some(b) = b else { continue };
            let past = (0..i).rev().find_map(|j| {
                let c = rows[j].1?;
                (c <= b).then(|| {
                    let next = rows[j + 1].1.filter(|n| *n > c).unwrap_or(c + 1.0);
                    let frac = ((b - c) / (next - c)).clamp(0.0, 1.0);
                    rows[j].0 + frac * (rows[j + 1].0 - rows[j].0)
                })
            });
            if let Some(tp) = past {
                lags.push((t - tp) * 1000.0);
            }
        }
        lags.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let pct = |p: f32| lags.get(((lags.len() as f32 - 1.0) * p) as usize).copied();
        println!(
            "[{label}] drag {steps} steps x {dx} px in {total:.2} s ({:.0} samples/s, {:.1} ms each, of which grabs {:.1} ms): control row moved on {ctrl_changes} samples, glass row on {bar_changes} samples = {:.0} glass updates/s",
            steps as f32 / total,
            1000.0 * total / steps as f32,
            1000.0 * grab_secs / steps as f32,
            bar_changes as f32 / total
        );
        println!(
            "[{label}] glass lag behind the control, ms: median {:.1}, p95 {:.1}, max {:.1} ({} samples)",
            pct(0.5).unwrap_or(f32::NAN),
            pct(0.95).unwrap_or(f32::NAN),
            lags.last().copied().unwrap_or(f32::NAN),
            lags.len()
        );
        Ok(())
    }

    /// Runs `phase` while `typeperf` samples the GPU for `secs` seconds; returns the means for
    /// dwm.exe and for this process.
    fn gpu_phase(&self, secs: u32, mut phase: impl FnMut(&Rig, Instant)) -> Option<[measure::GpuUse; 2]> {
        let pids = [find_pid("dwm.exe").unwrap_or(0), unsafe { GetCurrentProcessId() }];
        let sampler = thread::spawn(move || measure::gpu_use(&pids, secs));
        thread::sleep(Duration::from_millis(1300)); // typeperf's first sample lands about 1 s after its start
        let begin = Instant::now();
        while begin.elapsed() < Duration::from_secs(secs.saturating_sub(1) as u64) {
            phase(self, begin);
        }
        match sampler.join().expect("sampler thread") {
            Ok(u) if u.len() == 2 => Some([u[0], u[1]]),
            Ok(_) => None,
            Err(e) => {
                println!("GPU: {e}");
                None
            }
        }
    }

    /// Interleaved A/B on a GPU that the owner is also using: bar shown, bar hidden, shown, ...
    /// for `rounds` rounds of `secs` samples each, so that drift cancels in the difference.
    fn gpu_ab(&self, name: &str, rounds: u32, secs: u32, mut phase: impl FnMut(&Rig, Instant)) {
        let mut runs: [Vec<[measure::GpuUse; 2]>; 2] = [Vec::new(), Vec::new()];
        for _ in 0..rounds {
            for (slot, shown) in [(0usize, true), (1, false)] {
                self.ui.call(move |bar| {
                    if let Some(b) = bar {
                        // SAFETY: a plain call on the bar's window, from its own thread.
                        let _ = unsafe { ShowWindow(b.hwnd, if shown { SW_SHOWNOACTIVATE } else { SW_HIDE }) };
                    }
                    String::new()
                });
                flush(5);
                thread::sleep(Duration::from_millis(500));
                if let Some(u) = self.gpu_phase(secs, &mut phase) {
                    println!(
                        "[{name}] bar {}: dwm.exe 3D {:.2} %, this process 3D {:.2} % (all engines {:.2} %)",
                        if shown { "shown " } else { "hidden" },
                        u[0].engine_3d,
                        u[1].engine_3d,
                        u[1].all
                    );
                    runs[slot].push(u);
                }
            }
        }
        let mean = |v: &Vec<[measure::GpuUse; 2]>, f: &dyn Fn(&[measure::GpuUse; 2]) -> f32| {
            v.iter().map(f).sum::<f32>() / v.len().max(1) as f32
        };
        let dwm = |u: &[measure::GpuUse; 2]| u[0].engine_3d;
        let app = |u: &[measure::GpuUse; 2]| u[1].engine_3d;
        println!(
            "[{name}] means over {rounds} rounds x {secs} samples: dwm.exe shown {:.2} %, hidden {:.2} % => bar costs {:+.2} points; this process shown {:.2} %, hidden {:.2} %",
            mean(&runs[0], &dwm),
            mean(&runs[1], &dwm),
            mean(&runs[0], &dwm) - mean(&runs[1], &dwm),
            mean(&runs[0], &app),
            mean(&runs[1], &app)
        );
        // Leave the bar shown.
        self.ui.call(|bar| {
            if let Some(b) = bar {
                // SAFETY: as above.
                let _ = unsafe { ShowWindow(b.hwnd, SW_SHOWNOACTIVATE) };
            }
            String::new()
        });
    }

    fn idle_wait(&self, _begin: Instant) {
        self.stage.pump();
        thread::sleep(Duration::from_millis(50));
    }

    fn drag_loop(&self, begin: Instant) {
        let e = &self.env;
        // A triangle wave over 240 px, 500 px/s.
        let p = (begin.elapsed().as_millis() / 4) as i32 % 240;
        let tri = if p < 120 { p } else { 240 - p };
        let x = e.stage[0] - 120 + tri * 2;
        self.stage.move_to(x, e.stage[1]);
        self.stage.pump();
        flush(1);
    }
}

fn scenario(args: Args, ui: Ui, env: Env) -> Result<(), String> {
    let stage = stage::Stage::new(env.stage[0], env.stage[1], env.stage[2], env.stage[3])?;
    let rig = Rig {
        env,
        stage,
        grab: Grabber::new(env.scan_w, env.scan_y - env.ctrl_y + 1)?,
        ui: ui.clone(),
        bar: !args.no_bar,
    };
    let started = Instant::now();
    // Both are topmost and the stage is newer: put the bar back above it.
    ui.call(|bar| {
        if let Some(b) = bar {
            // SAFETY: a plain call on the bar's window, from its own thread.
            let _ = unsafe {
                SetWindowPos(b.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE)
            };
        }
        String::new()
    });
    // Let DWM compose the first frames, then settle.
    for _ in 0..40 {
        rig.stage.pump();
        flush(1);
    }
    thread::sleep(Duration::from_millis(1500));
    flush(5);
    println!("settled after {:.1} s", started.elapsed().as_secs_f32());

    let mut fit = None;
    if rig.bar {
        let enc = ui.call(|bar| {
            let bar = bar.as_ref().unwrap();
            format!(
                "wgpu {} present {:?} frames {} errors {}",
                bar.content.adapter_name,
                bar.content.config.present_mode,
                bar.content.frames,
                bar.content.gpu.error_count()
            )
        });
        println!("bar up: {enc}");
        fit = rig.profile("static")?;
        rig.content_check("static")?;
        if let Some(path) = &args.shot {
            save_shot(&rig, path)?;
        }
        // The mode switch of 5.4: hide the glass sprite, the wgpu content must stay; show it again.
        let set_visible = |visible: bool| {
            ui.call(move |bar| {
                let comp = bar.as_ref().unwrap().comp.as_ref().unwrap();
                comp.set_glass_visible(visible).map(|_| "ok".into()).unwrap_or_else(|e| e)
            })
        };
        println!("glass sprite hidden: {}", set_visible(false));
        flush(5);
        thread::sleep(Duration::from_millis(300));
        rig.profile("sprite hidden")?;
        rig.content_check("sprite hidden")?;
        println!("glass sprite shown: {}", set_visible(true));
        flush(5);
        thread::sleep(Duration::from_millis(300));
        rig.profile("sprite shown again")?;
    }
    if args.drag && rig.bar {
        rig.drag("drag", fit, 120, 2, 0)?;
        rig.drag("drag fast", fit, 60, 6, 0)?;
        rig.drag("drag 60 Hz", fit, 90, 3, 16)?;
        rig.drag("drag 30 Hz", fit, 45, 4, 33)?;
        flush(3);
    }
    if args.gpu {
        rig.gpu_ab("gpu idle", 3, 5, |r, b| r.idle_wait(b));
        rig.gpu_ab("gpu drag", 3, 5, |r, b| r.drag_loop(b));
        println!(
            "frames presented by the wgpu content so far: {}",
            ui.call(|bar| bar.as_ref().map_or("n/a".into(), |b| b.content.frames.to_string()))
        );
    }
    if args.transp && rig.bar {
        transparency_phase(&rig, fit)?;
    }
    Ok(())
}

fn save_shot(rig: &Rig, path: &str) -> Result<(), String> {
    let e = &rig.env;
    let g = Grabber::new(e.bar[2] + 80, e.bar[3] + 60)?;
    let px = g.grab(e.bar[0] - 40, e.bar[1] - 30)?;
    let mut rgba = Vec::with_capacity(px.len());
    for p in px.as_chunks::<4>().0 {
        rgba.extend_from_slice(&[p[2], p[1], p[0], 255]);
    }
    let img = image::RgbaImage::from_raw(g.w as u32, g.h as u32, rgba).ok_or("shot size")?;
    img.save(path).map_err(|e| format!("save {path}: {e}"))?;
    println!("screenshot of the bar region: {path}");
    Ok(())
}

fn transparency_phase(rig: &Rig, fit: Option<measure::EdgeFit>) -> Result<(), String> {
    let effects = system::Effects::new()?;
    println!(
        "[transparency] before: EnableTransparency {}, UISettings.AdvancedEffectsEnabled {}",
        system::enable_transparency(),
        effects.enabled()
    );
    let mut guard = system::TransparencyGuard::off()?;
    let fired = effects.wait_changed(Duration::from_secs(4));
    thread::sleep(Duration::from_millis(800));
    flush(5);
    println!(
        "[transparency] off: EnableTransparency {}, AdvancedEffectsEnabled {}, change event fired: {fired}",
        system::enable_transparency(),
        effects.enabled()
    );
    rig.profile("transparency off, +0.8 s")?;
    rig.content_check("transparency off")?;
    thread::sleep(Duration::from_millis(3000));
    flush(5);
    rig.profile("transparency off, +3.8 s")?;
    // The tint fallback of docs/shell-design.md 5.2: a colour brush on the glass sprite.
    rig.ui.call(|bar| {
        let comp = bar.as_mut().unwrap().comp.as_mut().unwrap();
        comp.set_glass(Glass::Color([0.30, 0.32, 0.36, 0.85])).map(|_| "ok".into()).unwrap_or_else(|e| e)
    });
    flush(5);
    thread::sleep(Duration::from_millis(300));
    rig.profile("transparency off, colour brush")?;
    rig.content_check("transparency off, colour brush")?;
    guard.restore()?;
    let fired = effects.wait_changed(Duration::from_secs(4));
    thread::sleep(Duration::from_millis(800));
    flush(5);
    println!(
        "[transparency] restored: EnableTransparency {}, AdvancedEffectsEnabled {}, change event fired: {fired}",
        system::enable_transparency(),
        effects.enabled()
    );
    // Back to the glass the run started with.
    let glass = rig.ui.call(|bar| format!("{:?}", bar.as_ref().unwrap().opts.glass));
    println!("[transparency] glass option was {glass}");
    let restore_glass = rig.ui.call(|bar| {
        let bar = bar.as_mut().unwrap();
        let g = bar.opts.glass;
        bar.comp.as_mut().unwrap().set_glass(g).map(|_| "ok".into()).unwrap_or_else(|e| e)
    });
    flush(5);
    thread::sleep(Duration::from_millis(500));
    println!("[transparency] glass brush back: {restore_glass}");
    rig.profile("transparency back on")?;
    let _ = fit;
    Ok(())
}

// ---------------------------------------------------------------------------------------
// main
// ---------------------------------------------------------------------------------------

fn main() {
    dbb_win::dpi::make_dpi_aware();
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let args = match parse_args(&argv) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("shell-host: {e}\nusage: shell-host [--glass plain|blur:S|veil:S:A:SLOPE:BASE|color:R:G:B:A] [--tint A] [--order wincomp-first|dcomp-first] [--layered] [--no-commit] [--no-bar] [--drag] [--gpu] [--transp] [--monitor primary|secondary] [--shot PNG]\n       shell-host --magnify tick|anim [--mg-secs S] [--mg-clip] [--mg-delay FRAMES] [--mg-work US] [--mg-lead MS] [--mg-comp-first] [--mg-no-commit] [--mg-glass] [--mg-cost] [--mg-load N] [--mg-prio 0|1|2] [--mg-backdrop] [--mg-still]");
            std::process::exit(2);
        }
    };
    let mon = if args.secondary { dbb_win::monitor::secondary_monitor() } else { dbb_win::monitor::monitor_at(0, 0) }
        .or_else(|| dbb_win::monitor::monitor_at(0, 0))
        .expect("a monitor");
    // Nothing to the left of the secondary monitor: the stage may cover it and overhang its left edge.
    let cover = args.secondary
        && dbb_win::monitor::monitor_at(0, 0).is_some_and(|primary| primary.x > mon.x);
    let env = layout([mon.x, mon.y, mon.w as i32, mon.h as i32], cover);
    println!(
        "monitor {}x{} at ({},{}), {} Hz; bar {:?}; args {:?}",
        mon.w, mon.h, mon.x, mon.y, mon.refresh_hz, env.bar, args
    );

    if args.magnify.is_some() {
        if let Err(e) = magnify::run(args.mg, mon, env.stage, env.split_x, args.shot.as_deref()) {
            println!("MAGNIFY FAILED: {e}");
            std::process::exit(1);
        }
        return;
    }

    let mut bar = None;
    if !args.no_bar {
        let opts = Options {
            glass: args.glass,
            tint: args.tint,
            order: args.order,
            layered: args.layered,
            commit: !args.no_commit,
            rect: env.bar,
            margin: env.margin,
            radius: 28.0,
        };
        match Bar::create(opts) {
            Ok(b) => bar = Some(b),
            Err(e) => {
                println!("BAR CREATION FAILED: {e}");
                std::process::exit(1);
            }
        }
        println!("bar created: {:?}, wgpu {}", args.order, bar.as_ref().unwrap().content.adapter_name);
    }

    let (tx, rx) = mpsc::channel::<(Job, mpsc::Sender<String>)>();
    // SAFETY: a plain call.
    let ui = Ui { tx, tid: unsafe { GetCurrentThreadId() } };
    let worker_ui = ui.clone();
    let worker = thread::spawn(move || {
        let result = scenario(args, worker_ui.clone(), env);
        if let Err(e) = &result {
            println!("SCENARIO FAILED: {e}");
        }
        worker_ui.quit();
        result
    });

    let mut msg = MSG::default();
    // SAFETY: the standard message loop on the thread that owns the bar.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.hwnd.0.is_null() && msg.message == WM_APP {
                while let Ok((job, reply)) = rx.try_recv() {
                    let _ = reply.send(job(&mut bar));
                }
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    let _ = worker.join();
    drop(bar);
}
