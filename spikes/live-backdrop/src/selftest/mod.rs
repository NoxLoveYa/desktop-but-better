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
//! | `anim-measure` | LB2b-2 | DWM's window animations at the compositor rate (`anim_measure.rs`, `anim_report.rs`) |
//! | `mica` | LB2b-2 | the Mica / acrylic gap of the thumbnail mirror (`mica.rs`) |
//! | `anim-window` (`anim` with `--anim-events`) | LB2b-3 | the mirror against the screen while windows open, hide and close (`anim.rs`, `anim_compare.rs`) |

mod anim;
mod anim_compare;
mod anim_measure;
mod anim_report;
pub mod analysis;
mod cadence;
mod cap;
mod content;
mod desktop;
pub mod dump;
mod fidelity;
mod fullscreen;
mod clicks;
mod idle;
mod latency;
mod mica;
mod order;
mod popups;
mod purity;
mod shadow;
mod shadow_reach;
mod visibility;

use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::Duration,
};

use winit::event_loop::EventLoopProxy;

use crate::{
    cli::{Args, TestKind},
    glass::GlassMode,
    layout::{Layout, Probes},
    shared::{Shared, UserEvent},
    source::SourceCounters,
    stage::Stage,
    sys::{
        affinity::Registry,
        capture::LocalRect,
        win::MonitorInfo,
    },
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
    pub source_name: String,
    pub proxy: EventLoopProxy<UserEvent>,
    pub gpu_us: Arc<Mutex<Vec<(&'static str, f64)>>>,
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
        let passes = crate::shared::lock(&self.gpu_us).clone();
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
    pub fn abort(mut self, why: impl AsRef<str>) -> Self {
        println!("  [FAIL] harness: {}", why.as_ref());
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
                TestKind::Drag => latency::run(&env, latency::Kind::Drag),
                TestKind::Anim => latency::run(&env, latency::Kind::Anim),
                TestKind::Idle => idle::run(&env),
                TestKind::Purity => purity::run(&env),
                TestKind::Fidelity => fidelity::run(&env),
                TestKind::Content => content::run(&env),
                TestKind::Clicks => clicks::run(&env),
                TestKind::Visibility => visibility::run(&env),
                TestKind::Cadence => cadence::run(&env),
                TestKind::Order => order::run(&env),
                TestKind::Popups => popups::run(&env),
                TestKind::Shadow => shadow::run(&env),
                TestKind::Desktop => desktop::run(&env),
                TestKind::Cap => cap::run(&env),
                TestKind::Fullscreen => fullscreen::run(&env),
                TestKind::AnimMeasure => anim_measure::run(&env),
                TestKind::Mica => mica::run(&env),
                TestKind::AnimWindow => anim::run(&env),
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
