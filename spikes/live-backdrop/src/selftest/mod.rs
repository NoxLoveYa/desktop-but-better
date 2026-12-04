//! The self-tests (`--test ...`). They run on a driver thread that starts once the glass is
//! on screen and showing the source; it drives the stage and the frame watcher, reads the
//! shared counters, prints a report and asks the UI thread to quit.
//!
//! | test | acceptance | what it measures |
//! |---|---|---|
//! | `drag`, `anim` | A3 | lag between probe A (real screen) and probe B (inside the glass) |
//! | `idle` | A4 | CPU and frames with nothing moving behind the glass |
//! | `purity` | A6 | magenta pixels in the source while the glass is magenta |
//! | `fidelity` | LB1 gate | source frame vs a clean monitor grab: PSNR and max difference |
//! | `anim-measure` | LB2b-2 | DWM's window animations at the compositor rate (`anim/measure.rs`, `anim/report.rs`) |
//! | `mica` | LB2b-2 | the Mica / acrylic gap of the thumbnail mirror (`fidelity/mica.rs`) |
//! | `anim-window` (`anim` with `--anim-events`) | LB2b-3 | the mirror against the screen while windows open, hide and close (`anim/window.rs`, `anim/compare.rs`) |
//!
//! The tests are grouped by what they check: `latency/` (A3 and the LB2 gates), `fidelity/` (what
//! the mirror shows), `gates/` (idle cost, cap, clicks, fullscreen), `shadow/`, `anim/` and
//! `support/` (analysis, dumps, the frame watcher).

mod anim;
mod fidelity;
mod gates;
mod latency;
mod shadow;
pub mod support;

use std::{
    fs,
    path::PathBuf,
    sync::Arc,
    thread::{self, JoinHandle},
    time::Duration,
};

use dbb_glass::PassTimer;
use dbb_win::{
    backdrop::{capture::LocalRect, SourceCounters},
    monitor::MonitorInfo,
};
use winit::event_loop::EventLoopProxy;

use crate::{
    cli::{Args, TestKind},
    harness::{
        glass::GlassMode,
        layout::{Layout, Probes, RegionExt},
        registry::Registry,
        shared::{Shared, UserEvent},
    },
    sources::{mirror::MirrorHandles, tap::Taps},
    stage::Stage,
};

/// Everything a test needs; owned by the driver thread.
pub struct TestEnv {
    pub args: Args,
    pub monitor: MonitorInfo,
    pub layout: Layout,
    pub probes: Probes,
    pub stage: Option<Stage>,
    pub shared: Arc<Shared>,
    pub registry: Registry,
    pub counters: Arc<SourceCounters>,
    /// The probe log and the frame ring the source fills for the tests.
    pub taps: Arc<Taps>,
    /// The mirror's window and tracker (empty unless the source is the mirror).
    pub mirror: Arc<MirrorHandles>,
    pub source_name: String,
    pub proxy: EventLoopProxy<UserEvent>,
    pub gpu_timer: Arc<PassTimer>,
    pub glass_hwnd: isize,
}

impl TestEnv {
    pub fn set_mode(&self, mode: GlassMode) {
        self.shared.set_mode(mode);
        let _ = self.proxy.send_event(UserEvent::Redraw);
    }

    /// One compositor frame in 100 ns units, from the monitor's refresh rate (60 Hz when it
    /// is unknown).
    pub fn period_100ns(&self) -> i64 {
        10_000_000 / i64::from(self.monitor.refresh_hz.max(1))
    }

    pub fn period_ms(&self) -> f64 {
        self.period_100ns() as f64 / 10_000.0
    }

    pub fn probe_local(&self, p: (i32, i32)) -> (i32, i32) {
        (p.0 - self.monitor.x, p.1 - self.monitor.y)
    }

    pub fn region_local(&self) -> LocalRect {
        self.layout.region.to_local(&self.monitor)
    }

    /// `out/<name>`, with the directory created.
    pub fn out_path(&self, name: &str) -> PathBuf {
        let _ = fs::create_dir_all(&self.args.out);
        self.args.out.join(name)
    }

    pub fn source_slug(&self) -> String {
        self.source_name
            .split_whitespace()
            .next()
            .unwrap_or("source")
            .to_string()
    }

    /// GPU time per pass of the last timed glass frame (A5), one line.
    pub fn gpu_line(&self) -> String {
        let passes = self.gpu_timer.latest();
        if passes.is_empty() {
            return "GPU time per pass: not recorded (no timestamp queries or no timed frame)"
                .into();
        }
        let list: Vec<String> = passes
            .iter()
            .map(|(name, us)| format!("{name} {us:.1} us"))
            .collect();
        format!("GPU time of the last timed glass frame: {}", list.join(", "))
    }

    pub fn sleep(&self, ms: u64) {
        thread::sleep(Duration::from_millis(ms));
    }
}

/// The outcome of one test, printed as it goes.
pub struct Report {
    pub name: String,
    pub pass: bool,
}

impl Report {
    pub fn new(name: &str) -> Self {
        println!("--- {name} ---");
        Self {
            name: name.to_string(),
            pass: true,
        }
    }

    pub fn line(&self, text: impl AsRef<str>) {
        println!("{}", text.as_ref());
    }

    /// Records one check: prints `PASS`/`FAIL` and folds it into the verdict.
    pub fn check(&mut self, label: &str, ok: bool, detail: impl AsRef<str>) {
        println!(
            "  [{}] {label}: {}",
            if ok { "pass" } else { "FAIL" },
            detail.as_ref()
        );
        self.pass &= ok;
    }

    /// For a harness problem that makes the run meaningless.
    pub fn abort(mut self, why: impl std::fmt::Display) -> Self {
        println!("  [FAIL] harness: {why}");
        self.pass = false;
        self
    }
}

/// Starts the driver thread. It quits the event loop when the test is done.
pub fn spawn(env: TestEnv, test: TestKind) -> Result<JoinHandle<()>, String> {
    thread::Builder::new()
        .name("test driver".into())
        .spawn(move || {
            let report = match test {
                TestKind::Drag => latency::lag::run(&env, latency::lag::Kind::Drag),
                TestKind::Anim => latency::lag::run(&env, latency::lag::Kind::Anim),
                TestKind::Idle => gates::idle::run(&env),
                TestKind::Purity => fidelity::purity::run(&env),
                TestKind::Fidelity => fidelity::frames::run(&env),
                TestKind::Content => fidelity::content::run(&env),
                TestKind::Clicks => gates::clicks::run(&env),
                TestKind::Visibility => fidelity::visibility::run(&env),
                TestKind::Cadence => latency::cadence::run(&env),
                TestKind::Order => latency::order::run(&env),
                TestKind::Popups => latency::popups::run(&env),
                TestKind::Shadow => shadow::gate::run(&env),
                TestKind::Desktop => fidelity::desktop::run(&env),
                TestKind::Cap => gates::cap::run(&env),
                TestKind::Fullscreen => gates::fullscreen::run(&env),
                TestKind::AnimMeasure => anim::measure::run(&env),
                TestKind::Mica => fidelity::mica::run(&env),
                TestKind::AnimWindow => anim::window::run(&env),
            };
            finish(&env, &report);
            let _ = env.proxy.send_event(UserEvent::Quit);
        })
        .map_err(|e| format!("spawn test driver: {e}"))
}

fn finish(env: &TestEnv, report: &Report) {
    let expected = env.args.expect_fail;
    let matches = report.pass != expected;
    println!(
        "RESULT {} with source {}: {}{}",
        report.name,
        env.source_name,
        if report.pass { "PASS" } else { "FAIL" },
        match (expected, matches) {
            (true, true) => " (expected to fail: the test detected it)",
            (true, false) => " (expected to fail, but it passed: the test is not detecting it)",
            (false, _) => "",
        }
    );
    if !matches {
        env.shared.fail();
    }
    // The stage and the glass are both still alive here.
    env.registry.check("exit");
}
