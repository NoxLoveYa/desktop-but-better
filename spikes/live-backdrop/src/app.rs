//! The winit application: starts the stage, the glass window and the source in the order the
//! tests need, draws a glass frame whenever the source has a new one (event-driven: the
//! loop sleeps in `Wait`), and hands over to the test driver thread.
//!
//! Start-up order, which matters for a clean first grab:
//!
//! 1. the stage (if any) is created and painted;
//! 2. the glass window is created hidden and registered; A1 is logged;
//! 3. the source starts with the glass hidden and never yet on screen;
//! 4. the harness waits for the first frame (2 s at most), uploads it, then shows the glass;
//! 5. the first glass frame is drawn and the test driver (or the `--run-secs` timer) starts.

use std::{
    sync::{atomic::Ordering, Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use winit::{
    application::ApplicationHandler,
    event::{StartCause, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy},
    window::{Window, WindowId},
};
use windows::Win32::UI::WindowsAndMessaging::{WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW};

use crate::{
    cli::{Args, MonitorChoice, StageKind, TestKind},
    fullscreen::{self, FullscreenWatcher},
    glass::{self, Glass, GlassMode, RenderOutcome},
    input_window::InputWindow,
    layout::{self, Layout, Probes},
    pacing::{Decision, FrameCap},
    selftest::{self, analysis::count_magenta, TestEnv},
    shared::{lock, FsTransition, Shared, UserEvent},
    source::{self, BackdropSource, CpuFrame, FrameData, SourceContext, Wake},
    stage::{Content, Script, Stage},
    sys::{
        affinity::Registry,
        cpu::current_thread_cycles,
        win::{self, MonitorInfo},
    },
};

/// How long the harness waits for a source's first frame before giving up.
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(2);

struct Running {
    window: Arc<Window>,
    /// The input-only window shaped like the glass, above the glass.
    input: InputWindow,
    glass: Glass,
    source: Box<dyn BackdropSource>,
    /// The stage, until a test driver takes it.
    stage: Option<Stage>,
    driver: Option<JoinHandle<()>>,
    monitor: MonitorInfo,
    layout: Layout,
    probes: Probes,
    /// A "frame skipped" line is printed once per reason.
    skip_logged: Option<&'static str>,
    /// The presents-per-second cap.
    cap: FrameCap,
    /// A source wake-up is waiting for the cap's deadline (one `WaitUntil` is pending).
    deferred: bool,
    /// The fullscreen watcher thread, when the switch is on.
    fullscreen: Option<FullscreenWatcher>,
    /// Option B is on: the capture is stopped, the glass shows its last frame.
    option_b: bool,
    /// After leaving option B: the index in `Shared::transitions` waiting for the first live frame.
    live_wait: Option<usize>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.source.stop();
    }
}

impl Running {
    /// Glass on top of every topmost window, the input window above it, the source's mirror
    /// right under the glass.
    fn raise_glass(&mut self) {
        if let Some(hwnd) = win::hwnd_of(&self.window) {
            win::raise_topmost(hwnd);
        }
        self.input.show_on_top();
        self.source.glass_raised();
    }
}

pub struct App {
    args: Args,
    proxy: EventLoopProxy<UserEvent>,
    pub shared: Arc<Shared>,
    pub registry: Registry,
    run: Option<Running>,
    pub failure: Option<String>,
}

impl App {
    pub fn new(args: Args, proxy: EventLoopProxy<UserEvent>) -> Self {
        Self {
            args,
            proxy,
            shared: Shared::new(),
            registry: Registry::default(),
            run: None,
            failure: None,
        }
    }

    /// Joins the driver thread and counts what went wrong. Call after the loop ended.
    pub fn finish(&mut self) -> bool {
        let mut ok = self.failure.is_none();
        if let Some(run) = self.run.as_mut() {
            if let Some(driver) = run.driver.take() {
                let _ = driver.join();
            }
            let errors = run.glass.gpu_errors();
            if errors > 0 {
                println!("wgpu validation or device errors: {errors}");
                ok = false;
            }
            println!(
                "glass frames presented: {}; source frames taken: {}",
                self.shared.glass_frames.load(Ordering::SeqCst),
                self.shared.source_frames.load(Ordering::SeqCst)
            );
        }
        if self.registry.ever_failed() {
            println!("A1 FAILED: a window of ours has a display affinity");
            ok = false;
        } else {
            println!("A1 ok: every window of ours is WDA_NONE (start, running, exit)");
        }
        ok && self.shared.exit_code.load(Ordering::SeqCst) == 0
    }

    fn start(&mut self, el: &ActiveEventLoop) -> Result<Running, String> {
        // The TSC calibration of the CPU-per-frame figures sleeps for 100 ms once: do it now.
        let _ = crate::sys::cpu::Calibration::cached();
        let args = &self.args;
        let focus_before = win::foreground();
        let mon = match args.monitor {
            MonitorChoice::Primary => win::monitor_at(0, 0).ok_or("no primary monitor")?,
            MonitorChoice::Secondary => win::secondary_monitor()
                .ok_or("--monitor secondary: this desktop has no second monitor; nothing was started")?,
        };
        let glass_rect = layout::bar_glass(args.bar, args.scale, &mon);
        let params = layout::bar_params(&glass_rect, args.appearance);
        let lay = layout::layout(glass_rect, &params);
        let mut probes = layout::probes(&lay, &mon);
        if args.b_outside {
            probes = layout::probes_outside(&probes, &lay);
        }
        println!(
            "live-backdrop: source {:?}, bar {} x{}, appearance {}, test {:?}, hide {:?}, poke {:?}, gpu path {}, fps cap {}, fullscreen switch {}",
            args.source,
            args.bar.name(),
            args.scale,
            args.appearance,
            args.test,
            args.hide,
            args.poke,
            if args.gpu_path { "on" } else { "off" },
            args.effective_fps_cap(),
            if args.fullscreen_switch_on() { "on" } else { "off" }
        );
        println!(
            "monitor {}x{} at ({}, {}), {} Hz",
            mon.w, mon.h, mon.x, mon.y, mon.refresh_hz
        );
        println!(
            "glass {}x{} at ({}, {}); window {}x{} (margin {}); region {}x{} (reach {}, {:.2} Mpx); probes A {:?} B {:?}",
            lay.glass.w,
            lay.glass.h,
            lay.glass.x,
            lay.glass.y,
            lay.window.w,
            lay.window.h,
            lay.margin,
            lay.region.w,
            lay.region.h,
            lay.reach,
            lay.region.pixels() as f64 / 1e6,
            probes.a,
            probes.b
        );

        // 1. The stage, so a snapshot sees it.
        let stage = if args.needs_stage() {
            let content = match (args.test, args.stage) {
                // A stripe survives a blurred source (LB1's host backdrop): the anim test
                // reads one colour at rest, the bars of the drag test would not decode.
                (
                    Some(
                        TestKind::Purity
                        | TestKind::Anim
                        | TestKind::Cadence
                        | TestKind::Order
                        | TestKind::Popups
                        | TestKind::Cap
                        | TestKind::Fullscreen,
                    ),
                    _,
                )
                | (None, StageKind::Anim) => {
                    Content::Stripe(0)
                }
                _ => Content::Bars,
            };
            let stage = Stage::start(&self.registry, layout::stage_rect(&probes, &mon), content)?;
            // Diagnostic (README, "LB_STAGE_ALPHA"): the stage as a layered window at this
            // alpha, to see the mirror compose a partly transparent window.
            if let Some(alpha) = std::env::var("LB_STAGE_ALPHA").ok().and_then(|v| v.parse::<u8>().ok()) {
                stage.set_layered_alpha(alpha);
            }
            win::dwm_flush();
            win::dwm_flush();
            Some(stage)
        } else {
            None
        };

        // 2. The glass window, hidden.
        let window = glass::create_window(el, &lay)?;
        let hwnd = win::hwnd_of(&window).ok_or("no Win32 handle for the glass window")?;
        win::add_ex_style(hwnd, WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0);
        // Click-through: the glass window itself takes no input; an input-only window shaped
        // like the glass does (see `hit_test.rs`).
        glass::make_click_through(&window)?;
        let input = InputWindow::create(el, &lay, &params)?;
        self.registry.register("glass", hwnd.0 as isize);
        self.registry.register("input", input.hwnd());
        self.registry.check("start");
        let mut gl = Glass::new(window.clone(), lay, &params)?;
        let mode = match args.test {
            Some(
                TestKind::Drag
                | TestKind::Anim
                | TestKind::Fidelity
                | TestKind::Content
                | TestKind::Clicks
                | TestKind::Visibility
                | TestKind::Cadence
                | TestKind::Order
                | TestKind::Popups
                | TestKind::Shadow
                | TestKind::Mica
                | TestKind::Desktop,
            ) => GlassMode::PassThrough,
            Some(TestKind::Purity) => GlassMode::Magenta,
            _ if args.passthrough => GlassMode::PassThrough,
            _ => GlassMode::Shader,
        };
        println!(
            "present: {} ({}), {} {}, {}, glass mode {:?}, GPU timestamps {}",
            gl.present.adapter,
            gl.present.backend,
            gl.present.alpha_mode,
            gl.present.format,
            gl.present.present_mode,
            mode,
            gl.present.timestamps
        );
        self.shared.set_mode(mode);
        self.shared
            .count_magenta
            .store(args.test == Some(TestKind::Purity), Ordering::SeqCst);
        self.shared
            .keep_last
            .store(
                matches!(
                    args.test,
                    Some(TestKind::Fidelity | TestKind::Content | TestKind::Shadow)
                ),
                Ordering::SeqCst,
            );

        // 3. The source, glass still hidden.
        let mut source = source::create(args.source)?;
        let signal = Arc::new((Mutex::new(false), Condvar::new()));
        let wake = {
            let (proxy, signal, shared) = (self.proxy.clone(), signal.clone(), self.shared.clone());
            Wake::new(move || {
                let (flag, cond) = &*signal;
                *lock(flag) = true;
                cond.notify_all();
                // Coalesced: one event in the queue at a time, however many frames arrive
                // while the UI thread is busy presenting (a source at the compositor rate
                // otherwise piles up events and every later event, a re-raise included,
                // waits behind them: LB2 measured seconds).
                if !shared.wake_pending.swap(true, Ordering::SeqCst) {
                    let _ = proxy.send_event(UserEvent::SourceWake);
                }
            })
        };
        let ctx = SourceContext {
            monitor: mon,
            glass_hwnd: hwnd.0 as isize,
            own_windows: vec![hwnd.0 as isize, input.hwnd()],
            hide: args.hide,
            poke: args.poke,
            registry: self.registry.clone(),
            wake,
            out: args.out.clone(),
            gpu: args.gpu_path.then(|| gl.gpu_handles()),
            anim_fps_cap: args.effective_fps_cap(),
        };
        source.start(&ctx, lay.region)?;
        println!(
            "source {} started, delivering {:?}",
            source.name(),
            source.region()
        );

        // 4. First frame, then show the glass.
        {
            // The wait pumps this thread's messages: a Composition-based source (LB1) only
            // makes progress while the thread that made its `Compositor` dispatches.
            let (flag, _) = &*signal;
            let deadline = Instant::now() + FIRST_FRAME_TIMEOUT;
            while !*lock(flag) {
                let now = Instant::now();
                if now >= deadline {
                    break;
                }
                win::pump_messages();
                if *lock(flag) {
                    break;
                }
                win::wait_for_message((deadline - now).as_millis().min(50) as u32);
            }
        }
        let mut running = Running {
            window,
            input,
            glass: {
                // Upload the first frame before the glass is visible, so it is already
                // drawn over the backdrop on its first visible frame.
                if let Some(frame) = source.take() {
                    take_frame(&self.shared, &mut gl, &mut *source, frame);
                }
                gl
            },
            source,
            stage,
            driver: None,
            monitor: mon,
            layout: lay,
            probes,
            skip_logged: None,
            cap: FrameCap::new(args.effective_fps_cap()),
            deferred: false,
            fullscreen: None,
            option_b: false,
            live_wait: None,
        };
        if !running.glass.has_backdrop() {
            return Err(format!(
                "source {} delivered no frame within {} s",
                running.source.name(),
                FIRST_FRAME_TIMEOUT.as_secs()
            ));
        }
        running.window.set_visible(true);
        running.raise_glass();
        if args.fullscreen_switch_on() {
            let own = vec![hwnd.0 as isize, running.input.hwnd()];
            running.fullscreen = Some(FullscreenWatcher::start(mon, own, self.proxy.clone())?);
        }
        let focus_after = win::foreground();
        println!(
            "keyboard focus: 0x{focus_before:X} before, 0x{focus_after:X} after the windows appeared{}",
            if focus_before == focus_after {
                ""
            } else {
                " (CHANGED: a window of ours took the focus)"
            }
        );
        Ok(running)
    }

    /// A source wake-up: draw the newest frame now, or, when the presents-per-second cap says it is
    /// too soon, ask the event loop for one wake-up at the deadline (no timer runs otherwise).
    fn on_source_wake(&mut self, el: &ActiveEventLoop) {
        let Some(run) = self.run.as_mut() else {
            return;
        };
        match run.cap.decide(Instant::now()) {
            Decision::DrawNow => self.draw_new_frame(),
            Decision::WaitUntil(deadline) => {
                // `wake_pending` stays set: the source's further wake-ups are swallowed until the
                // draw at the deadline, which takes the newest frame.
                run.deferred = true;
                el.set_control_flow(ControlFlow::WaitUntil(deadline));
            }
        }
    }

    /// Draws a glass frame: the newest source frame first, then the current mode.
    fn draw(&mut self) {
        self.draw_frame(false);
    }

    /// The draw for a source wake-up (or the cap's deadline): only when there is a new frame to
    /// show. A wake-up whose frame is gone (option B stopped the capture in between, or a forced
    /// draw already took it) presents nothing.
    fn draw_new_frame(&mut self) {
        self.draw_frame(true);
    }

    fn draw_frame(&mut self, only_if_new: bool) {
        let Some(run) = self.run.as_mut() else {
            return;
        };
        let started = current_thread_cycles();
        // A forced draw also serves a wake-up that was waiting for the cap's deadline.
        run.deferred = false;
        // Before `take`: a frame that arrives after this line queues the next wake-up.
        self.shared.wake_pending.store(false, Ordering::SeqCst);
        let mut took = false;
        if let Some(frame) = run.source.take() {
            let taking = current_thread_cycles();
            take_frame(&self.shared, &mut run.glass, &mut *run.source, frame);
            self.shared.take_cycles.fetch_add(
                current_thread_cycles().saturating_sub(taking),
                Ordering::Relaxed,
            );
            self.shared.takes.fetch_add(1, Ordering::Relaxed);
            took = true;
        }
        if only_if_new && !took {
            return;
        }
        let mode = self.shared.mode();
        for _ in 0..2 {
            match run.glass.render(mode) {
                RenderOutcome::Presented => {
                    let now = Instant::now();
                    run.cap.presented(now);
                    self.shared.glass_frames.fetch_add(1, Ordering::SeqCst);
                    if self.shared.log_presents.load(Ordering::Relaxed) {
                        lock(&self.shared.presents).push(win::qpc_100ns());
                    }
                    if took {
                        if let Some(index) = run.live_wait.take() {
                            finish_live_transition(&self.shared, index);
                        }
                    }
                    break;
                }
                RenderOutcome::Skipped("surface outdated") => continue,
                RenderOutcome::Skipped(why) => {
                    if run.skip_logged != Some(why) {
                        println!("glass frame skipped: {why}");
                        run.skip_logged = Some(why);
                    }
                    break;
                }
            }
        }
        if self.shared.readback.swap(false, Ordering::SeqCst) {
            *lock(&self.shared.backdrop_copy) = Some(run.glass.read_backdrop());
        }
        self.shared.draws.fetch_add(1, Ordering::Relaxed);
        self.shared.draw_cycles.fetch_add(
            current_thread_cycles().saturating_sub(started),
            Ordering::Relaxed,
        );
    }

    /// A fullscreen app started or stopped covering the bar's monitor: option B on or off. In this
    /// spike option B is "the capture is stopped and the glass keeps its last frame" (the
    /// shader over a frozen backdrop, the window title says so); the real DWM host-backdrop glass
    /// of option B belongs to the product.
    fn on_fullscreen(&mut self, on: bool, decided_at: i64) {
        let Some(run) = self.run.as_mut() else {
            return;
        };
        if on == run.option_b {
            return;
        }
        let counters = run.source.counters();
        if on {
            run.source.suspend();
            run.option_b = true;
            run.live_wait = None;
            self.shared.option_b.store(true, Ordering::SeqCst);
            let done = win::qpc_100ns();
            lock(&self.shared.transitions).push(FsTransition {
                entering: true,
                decided_at,
                done_at: Some(done),
                os_frames: counters.os_frames(),
            });
            run.window
                .set_title("live-backdrop glass [OPTION B: fullscreen app, capture stopped, backdrop frozen]");
            println!(
                "OPTION B ON (fallback look: shader over the frozen last frame): capture stopped {:.1} ms after the WinEvent decision; mirror OS frames so far {}",
                (done - decided_at) as f64 / 10_000.0,
                counters.os_frames()
            );
        } else {
            let os_before = counters.os_frames();
            match run.source.resume() {
                Ok(()) => {
                    run.option_b = false;
                    self.shared.option_b.store(false, Ordering::SeqCst);
                    let mut log = lock(&self.shared.transitions);
                    log.push(FsTransition {
                        entering: false,
                        decided_at,
                        done_at: None,
                        os_frames: os_before,
                    });
                    run.live_wait = Some(log.len() - 1);
                    drop(log);
                    run.window.set_title("live-backdrop glass");
                    println!(
                        "OPTION B OFF: capture restarted {:.1} ms after the WinEvent decision; waiting for the first live frame",
                        (win::qpc_100ns() - decided_at) as f64 / 10_000.0
                    );
                }
                Err(e) => println!("OPTION B stays on: the source did not restart: {e}"),
            }
        }
    }

    /// After the first frame: the test driver, the `--stage anim` loop, the `--run-secs` timer.
    fn after_first_frame(&mut self) {
        let Some(run) = self.run.as_mut() else {
            return;
        };
        if let Some(test) = self.args.test {
            let env = TestEnv {
                args: self.args.clone(),
                monitor: run.monitor,
                layout: run.layout,
                probes: run.probes,
                stage: run.stage.take(),
                shared: self.shared.clone(),
                registry: self.registry.clone(),
                counters: run.source.counters(),
                source_name: run.source.name().to_string(),
                proxy: self.proxy.clone(),
                gpu_us: run.glass.gpu_us.clone(),
                glass_hwnd: win::hwnd_of(&run.window).map_or(0, |h| h.0 as isize),
            };
            match selftest::spawn(env, test) {
                Ok(handle) => run.driver = Some(handle),
                Err(e) => self.failure = Some(e),
            }
            return;
        }
        if self.args.stage == StageKind::Anim {
            if let Some(stage) = &run.stage {
                // Cancelled when the stage is dropped at exit.
                drop(stage.run_async(Script::AnimFor(Duration::from_secs(24 * 3600))));
            }
        }
        if self.args.stage == StageKind::Drag {
            if let Some(stage) = &run.stage {
                // Bursts of 12 moves with a short rest, until the stage is dropped at exit.
                drop(stage.run_async(Script::Drag {
                    runs: u32::MAX,
                    steps: 12,
                    dx: 8,
                    gap: Duration::from_millis(40),
                }));
            }
        }
        if let Some(secs) = self.args.run_secs {
            let proxy = self.proxy.clone();
            let _ = thread::Builder::new().name("run-secs".into()).spawn(move || {
                thread::sleep(Duration::from_secs(secs));
                let _ = proxy.send_event(UserEvent::Quit);
            });
        }
        println!("running; Ctrl+C to quit");
    }
}

/// Marks the first live frame after option B as drawn.
fn finish_live_transition(shared: &Shared, index: usize) {
    let now = win::qpc_100ns();
    let mut log = lock(&shared.transitions);
    if let Some(t) = log.get_mut(index) {
        t.done_at = Some(now);
        println!(
            "OPTION B OFF: first live frame drawn {:.1} ms after the WinEvent decision",
            (now - t.decided_at) as f64 / 10_000.0
        );
    }
}

/// Uploads a source frame and does the bookkeeping the tests read. A GPU frame has no CPU pixels:
/// the tests that count or keep pixels read the glass's backdrop texture back (the very texture
/// the shader samples), which also proves the GPU path end to end.
fn take_frame(
    shared: &Shared,
    glass: &mut Glass,
    source: &mut dyn BackdropSource,
    mut frame: source::BackdropFrame,
) {
    shared.source_frames.fetch_add(1, Ordering::SeqCst);
    shared.last_taken_seq.store(frame.seq, Ordering::SeqCst);
    if !glass.upload(&mut frame) {
        println!(
            "source frame #{} has region {:?}, the glass wants {:?}: dropped",
            frame.seq,
            frame.region,
            glass.layout().region
        );
    }
    let count = shared.count_magenta.load(Ordering::SeqCst);
    let keep = shared.keep_last.load(Ordering::SeqCst);
    if count || keep {
        let read_back;
        let bgra: &[u8] = match &frame.data {
            FrameData::Cpu(b) => b,
            FrameData::Gpu(_) => {
                read_back = glass.read_backdrop();
                &read_back
            }
        };
        if count {
            let count = count_magenta(bgra);
            let mut p = lock(&shared.purity);
            p.log.push((frame.seq, frame.captured_at, count));
            p.frames += 1;
            match p.baseline {
                None => p.baseline = Some(count),
                Some(base) => {
                    let extra = count.saturating_sub(base);
                    if extra > 0 {
                        p.frames_over += 1;
                        p.max_extra = p.max_extra.max(extra);
                    }
                }
            }
        }
        if keep {
            *lock(&shared.last_frame) = Some(CpuFrame {
                region: frame.region,
                bgra: bgra.to_vec(),
            });
        }
    }
    if let Some(bgra) = frame.into_bgra() {
        source.recycle(bgra);
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn new_events(&mut self, el: &ActiveEventLoop, cause: StartCause) {
        self.shared.wakeups.fetch_add(1, Ordering::Relaxed);
        // The cap's one-shot deadline: draw the newest frame, then back to sleeping.
        if matches!(cause, StartCause::ResumeTimeReached { .. }) {
            el.set_control_flow(ControlFlow::Wait);
            if self.run.as_ref().is_some_and(|r| r.deferred) {
                self.draw_new_frame();
            }
        }
    }

    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.run.is_some() || self.failure.is_some() {
            return;
        }
        el.set_control_flow(ControlFlow::Wait);
        match self.start(el) {
            Ok(run) => {
                let switch = run.fullscreen.is_some();
                let (monitor, own) = (run.monitor, vec![win::hwnd_of(&run.window).map_or(0, |h| h.0 as isize), run.input.hwnd()]);
                self.run = Some(run);
                self.draw();
                self.after_first_frame();
                // A fullscreen app that was already there when the bar started.
                if switch && fullscreen::current(&monitor, &own).is_some() {
                    self.on_fullscreen(true, win::qpc_100ns());
                }
            }
            Err(e) => {
                self.failure = Some(e.clone());
                eprintln!("error: {e}");
                el.exit();
            }
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::SourceWake => self.on_source_wake(el),
            UserEvent::Redraw => self.draw(),
            UserEvent::Fullscreen { on, at } => self.on_fullscreen(on, at),
            UserEvent::RaiseGlass => {
                if let Some(run) = self.run.as_mut() {
                    run.raise_glass();
                }
            }
            UserEvent::Quit => {
                if self.args.test.is_none() {
                    self.registry.check("exit");
                }
                el.exit();
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::CloseRequested => el.exit(),
            _ => {}
        }
    }
}
