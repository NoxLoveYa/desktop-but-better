//! Command line.

mod usage;
#[cfg(test)]
mod tests;

use std::path::PathBuf;

use dbb_win::backdrop::{
    anim::{curves::Event, settings::DEFAULT_LEAD},
    HideMode, Lead,
};

use crate::{harness::layout::Bar, sources::SourceKind};

pub use usage::USAGE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestKind {
    Drag,
    Anim,
    Idle,
    Purity,
    Fidelity,
    /// LB1 gate 1: the source frame is a picture, not a fill.
    Content,
    /// LB1 gate 3: scripted clicks in the margins reach the stage.
    Clicks,
    /// LB1 gate 3: no trail in the mirror's ring during a drag.
    Visibility,
    /// LB2 gate 0: does the mirror capture deliver frames at the compositor rate, no poke?
    Cadence,
    /// LB2 gate: two overlapping windows behind the glass, raised alternately.
    Order,
    /// LB2 gate: a popup of the stage window appears in the source within a few frames.
    Popups,
    /// LB2 gate: what the desktop (`Progman`/`WorkerW`) thumbnail shows.
    Desktop,
    /// LB2 fidelity: a framed window with a DWM shadow behind the glass.
    Shadow,
    /// LB4: the 60 fps cap, measured with a fast source behind the glass.
    Cap,
    /// LB4: a fullscreen window enters and leaves; option B switches on and off.
    Fullscreen,
    /// LB2b-2: DWM's window animations, measured at the compositor rate.
    AnimMeasure,
    /// LB2b-2: a Mica / acrylic window under the bar, thumbnail vs the screen.
    Mica,
    /// LB2b-3: open, hide and close of windows behind the glass, the mirror against the screen.
    AnimWindow,
}

/// What `--test anim-window` puts behind its test windows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backdrop {
    /// Flat white: a document-like backdrop, the window's own edges are what differs.
    #[default]
    White,
    /// The stage's 8 px bars in 16 saturated colours: the stress case, every edge of the window is a
    /// 200-level edge over a different colour.
    Bars,
}

/// Options of `--test anim-measure` and `--test anim-window`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnimArgs {
    /// Window kinds (`anim_actor::WindowKind` names), `None` for all.
    pub kinds: Option<Vec<String>>,
    /// Events (`anim_curves::Event` names), `None` for all.
    pub events: Option<Vec<String>>,
    /// Runs of the chain for the framed kind, and for each other kind.
    pub runs: u32,
    pub other_runs: u32,
    /// Where the client area of the test window starts (monitor pixels) and its size; `None` for the
    /// defaults (640, 300) and 480 x 320. Moving it shows what the scale animation is anchored to.
    pub at: Option<(i32, i32)>,
    pub size: Option<(u32, u32)>,
    /// `anim-window`: open/close cycles of the cost check.
    pub cycles: u32,
    /// `anim-window`: what is behind the test windows.
    pub backdrop: Backdrop,
}

impl Default for AnimArgs {
    fn default() -> Self {
        Self {
            kinds: None,
            events: None,
            runs: 10,
            other_runs: 3,
            at: None,
            size: None,
            cycles: 20,
            backdrop: Backdrop::default(),
        }
    }
}

/// `--anim-lead`: how far ahead of the tick the mirror evaluates its poses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LeadArg {
    /// The library's own (`DEFAULT_LEAD`).
    Product,
    /// `--anim-lead F`: a fixed lead of F compositor frames (the lead sweep of the owner session).
    Fixed(f64),
    /// `--anim-lead measured`: the landing estimate plus `--anim-offset-ms`.
    Measured,
}

/// The seed of `--anim-lead measured` (compositor frames, before the first burst has an estimate): the
/// design's "today's best" (docs/live-backdrop.md, "Run-time latency calibration").
pub const MEASURED_SEED_FRAMES: f64 = -1.0;

/// What the harness asks of the library's thumbnail mirror (`dbb_win::backdrop::MirrorOptions`).
#[derive(Clone, Debug, PartialEq)]
pub struct MirrorArgs {
    /// `--anim-lead`.
    pub lead: LeadArg,
    /// `--anim-offset-ms`: the offset of `--anim-lead measured`, ms (default 0).
    pub offset_ms: f64,
    /// `--anim off`: the window animations do not play (the negative control of the animation
    /// acceptance test).
    pub anim: bool,
    /// `--anim-play`: the kinds that play (`None`: the library's default, open, hide and close).
    /// `--test anim-window` adds the kinds of its `--anim-events`.
    pub play: Option<Vec<Event>>,
    /// `--shadows off`: the plain window rectangle, no DWM shadow (the negative control of the
    /// shadow test).
    pub shadows: bool,
    /// `--occlude off`: no occlusion cull.
    pub occlude: bool,
    /// `--pixel-gate off`: frames whose pixels equal the last published ones are published anyway
    /// (the "before" of the pixel gate measurement).
    pub pixel_gate: bool,
    /// `--thumb-only ours,Class,...`: only windows of this process (`ours`) and of the listed
    /// classes (idle measurements on a desktop where another program renders continuously).
    pub only: Option<Vec<String>>,
    /// `--thumb-skip Class,...`: classes left out of the backdrop.
    pub skip: Vec<String>,
}

impl MirrorArgs {
    /// The library's lead option for these arguments.
    pub fn lead(&self) -> Lead {
        match self.lead {
            LeadArg::Product => DEFAULT_LEAD,
            LeadArg::Fixed(frames) => Lead::Fixed { frames },
            LeadArg::Measured => Lead::Measured { offset_ms: self.offset_ms, seed_frames: MEASURED_SEED_FRAMES },
        }
    }
}

impl Default for MirrorArgs {
    fn default() -> Self {
        Self {
            lead: LeadArg::Product,
            offset_ms: 0.0,
            anim: true,
            play: None,
            shadows: true,
            occlude: true,
            pixel_gate: true,
            only: None,
            skip: Vec::new(),
        }
    }
}

fn parse_hide(v: &str) -> Result<HideMode, String> {
    match v {
        "cloak" => Ok(HideMode::Cloak),
        "under" => Ok(HideMode::Under),
        "offscreen" => Ok(HideMode::Offscreen),
        _ => Err(format!("--hide wants cloak, under or offscreen, not {v}")),
    }
}

fn class_list(v: &str) -> Vec<String> {
    v.split(',').map(str::to_string).collect()
}

/// `all`, `none` or event names (open, hide, close, minimize, restore, maximize, restore-down).
fn kind_list(name: &str, v: &str) -> Result<Vec<Event>, String> {
    let playable = |e: &Event| *e != Event::Reshow;
    match v {
        "all" => Ok(Event::ALL.into_iter().filter(playable).collect()),
        "none" => Ok(Vec::new()),
        _ => v
            .split(',')
            .map(|n| {
                Event::parse(n)
                    .filter(playable)
                    .ok_or_else(|| format!("{name}: {n} is not an animation (open, hide, close, minimize, restore, maximize, restore-down)"))
            })
            .collect(),
    }
}
/// `measured`, or a number of compositor frames (negative allowed, at most 10 either way).
fn lead_arg(v: &str) -> Result<LeadArg, String> {
    if v == "measured" {
        return Ok(LeadArg::Measured);
    }
    v.parse::<f64>()
        .ok()
        .filter(|f| f.is_finite() && f.abs() <= 10.0)
        .map(LeadArg::Fixed)
        .ok_or_else(|| format!("--anim-lead wants measured or a number of frames (at most 10 either way), not {v}"))
}

fn pair<T: std::str::FromStr>(name: &str, v: &str) -> Result<(T, T), String> {
    let bad = || format!("{name} wants two numbers like 640,300, not {v}");
    let (a, b) = v.split_once(',').ok_or_else(bad)?;
    Ok((a.parse().map_err(|_| bad())?, b.parse().map_err(|_| bad())?))
}

fn name_list(name: &str, v: &str, valid: impl Fn(&str) -> bool) -> Result<Vec<String>, String> {
    let list: Vec<String> = v.split(',').map(str::to_string).collect();
    match list.iter().find(|n| !valid(n)) {
        Some(bad) => Err(format!("{name}: unknown name {bad}")),
        None => Ok(list),
    }
}

/// Which monitor the harness puts its windows on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MonitorChoice {
    #[default]
    Primary,
    Secondary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageKind {
    None,
    Bars,
    Anim,
    /// Bars moved 8 px per compositor frame in bursts, without a test (the GPU runs).
    Drag,
}

#[derive(Clone, Debug)]
pub struct Args {
    pub source: SourceKind,
    pub monitor: MonitorChoice,
    /// `--list-monitors`: print them and exit.
    pub list_monitors: bool,
    pub bar: Bar,
    pub scale: u32,
    pub appearance: f32,
    pub hide: HideMode,
    /// --present: how the glass's swap chain presents.
    pub mailbox: bool,
    pub mirror: MirrorArgs,
    pub passthrough: bool,
    pub gpu_path: bool,
    pub fps_cap: Option<u32>,
    pub fullscreen_switch: Option<bool>,
    pub test: Option<TestKind>,
    pub expect_fail: bool,
    pub b_outside: bool,
    pub runs: u32,
    pub steps: u32,
    pub secs: Option<u64>,
    /// `--no-cursor`: idle leaves the cursor alone (no parking, no mouse phases).
    pub no_cursor: bool,
    pub stage: StageKind,
    pub run_secs: Option<u64>,
    pub out: PathBuf,
    pub anim: AnimArgs,
}

impl Default for Args {
    fn default() -> Self {
        Self {
            source: SourceKind::Snapshot,
            monitor: MonitorChoice::Primary,
            list_monitors: false,
            bar: Bar::TopBar,
            scale: 1,
            appearance: 0.5,
            hide: HideMode::Cloak,
            mailbox: true,
            mirror: MirrorArgs::default(),
            passthrough: false,
            gpu_path: true,
            fps_cap: None,
            fullscreen_switch: None,
            test: None,
            expect_fail: false,
            b_outside: false,
            runs: 30,
            steps: 12,
            secs: None,
            no_cursor: false,
            stage: StageKind::None,
            run_secs: None,
            out: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("out"),
            anim: AnimArgs::default(),
        }
    }
}

impl Args {
    /// A test needs a stage behind the glass (idle makes its own, later, away from it).
    pub fn needs_stage(&self) -> bool {
        matches!(
            self.test,
            Some(
                TestKind::Drag
                    | TestKind::Anim
                    | TestKind::Purity
                    | TestKind::Fidelity
                    | TestKind::Content
                    | TestKind::Clicks
                    | TestKind::Visibility
                    | TestKind::Cadence
                    | TestKind::Order
                    | TestKind::Popups
                    | TestKind::Shadow
                    | TestKind::Cap
                    | TestKind::Fullscreen
                    | TestKind::Mica
            )
        ) || self.stage != StageKind::None
    }

    /// The presents-per-second cap in force: `--fps-cap`, else 60, except that the latency tests
    /// measure the glass path itself and run uncapped (a cap adds up to one interval to every lag).
    pub fn effective_fps_cap(&self) -> u32 {
        self.fps_cap.unwrap_or(match self.test {
            Some(
                TestKind::Drag | TestKind::Anim | TestKind::Order | TestKind::Popups,
            ) => 0,
            _ => 60,
        })
    }

    /// Whether the fullscreen watcher runs: `--fullscreen-switch`, else on for a plain run and
    /// the fullscreen test, off for the other tests (so a game on the bar's monitor cannot turn
    /// a measurement into option B, and the extra hook thread does not show in their CPU).
    pub fn fullscreen_switch_on(&self) -> bool {
        self.fullscreen_switch
            .unwrap_or(matches!(self.test, None | Some(TestKind::Fullscreen)))
    }
}

/// `Ok(None)` for `--help`.
pub fn parse(args: &[String]) -> Result<Option<Args>, String> {
    let mut out = Args::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| -> Result<String, String> {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--source" => out.source = value("--source")?.parse()?,
            "--monitor" => {
                out.monitor = match value("--monitor")?.as_str() {
                    "primary" => MonitorChoice::Primary,
                    "secondary" => MonitorChoice::Secondary,
                    other => return Err(format!("--monitor wants primary or secondary, not {other}")),
                }
            }
            "--list-monitors" => out.list_monitors = true,
            "--bar" => {
                out.bar = match value("--bar")?.as_str() {
                    "topbar" => Bar::TopBar,
                    "dock" => Bar::Dock,
                    other => return Err(format!("--bar wants topbar or dock, not {other}")),
                }
            }
            "--scale" => {
                out.scale = match value("--scale")?.as_str() {
                    "1" => 1,
                    "2" => 2,
                    other => return Err(format!("--scale wants 1 or 2, not {other}")),
                }
            }
            "--appearance" => {
                let v = value("--appearance")?;
                out.appearance = v
                    .parse::<f32>()
                    .map_err(|e| format!("--appearance: {e}"))?
                    .clamp(0.0, 1.0);
            }
            "--hide" => out.hide = parse_hide(&value("--hide")?)?,
            "--present" => {
                out.mailbox = match value("--present")?.as_str() {
                    "mailbox" => true,
                    "auto" => false,
                    other => return Err(format!("--present wants mailbox or auto, not {other}")),
                }
            }
            "--anim" => out.mirror.anim = on_off("--anim", &value("--anim")?)?,
            "--anim-lead" => out.mirror.lead = lead_arg(&value("--anim-lead")?)?,
            "--anim-offset-ms" => {
                let v = value("--anim-offset-ms")?;
                out.mirror.offset_ms = v
                    .parse::<f64>()
                    .ok()
                    .filter(|f| f.is_finite() && f.abs() <= 100.0)
                    .ok_or_else(|| format!("--anim-offset-ms wants a number of milliseconds (at most 100 either way), not {v}"))?;
            }
            "--anim-play" => out.mirror.play = Some(kind_list("--anim-play", &value("--anim-play")?)?),
            "--shadows" => out.mirror.shadows = on_off("--shadows", &value("--shadows")?)?,
            "--occlude" => out.mirror.occlude = on_off("--occlude", &value("--occlude")?)?,
            "--pixel-gate" => out.mirror.pixel_gate = on_off("--pixel-gate", &value("--pixel-gate")?)?,
            "--thumb-only" => out.mirror.only = Some(class_list(&value("--thumb-only")?)),
            "--thumb-skip" => out.mirror.skip = class_list(&value("--thumb-skip")?),
            "--passthrough" => out.passthrough = true,
            "--gpu-path" => out.gpu_path = on_off("--gpu-path", &value("--gpu-path")?)?,
            "--fps-cap" => out.fps_cap = Some(number("--fps-cap", &value("--fps-cap")?)?),
            "--fullscreen-switch" => {
                out.fullscreen_switch =
                    Some(on_off("--fullscreen-switch", &value("--fullscreen-switch")?)?)
            }
            "--test" => {
                out.test = Some(match value("--test")?.as_str() {
                    "drag" => TestKind::Drag,
                    "anim" => TestKind::Anim,
                    "idle" => TestKind::Idle,
                    "purity" => TestKind::Purity,
                    "fidelity" => TestKind::Fidelity,
                    "content" => TestKind::Content,
                    "clicks" => TestKind::Clicks,
                    "visibility" => TestKind::Visibility,
                    "cadence" => TestKind::Cadence,
                    "order" => TestKind::Order,
                    "popups" => TestKind::Popups,
                    "desktop" => TestKind::Desktop,
                    "shadow" => TestKind::Shadow,
                    "cap" => TestKind::Cap,
                    "fullscreen" => TestKind::Fullscreen,
                    "anim-measure" => TestKind::AnimMeasure,
                    "mica" => TestKind::Mica,
                    "anim-window" => TestKind::AnimWindow,
                    other => {
                        return Err(format!(
                            "--test wants drag, anim, idle, purity, fidelity, content, clicks, visibility, cadence, order, popups, desktop, shadow, cap, fullscreen, anim-measure, mica or anim-window, not {other}"
                        ))
                    }
                })
            }
            "--anim-kinds" => {
                out.anim.kinds = Some(name_list("--anim-kinds", &value("--anim-kinds")?, |n| crate::measure::anim_actor::WindowKind::parse(n).is_some())?)
            }
            "--anim-events" => {
                out.anim.events = Some(name_list("--anim-events", &value("--anim-events")?, |n| Event::parse(n).is_some())?)
            }
            "--anim-runs" => out.anim.runs = number("--anim-runs", &value("--anim-runs")?)?,
            "--anim-other-runs" => out.anim.other_runs = number("--anim-other-runs", &value("--anim-other-runs")?)?,
            "--anim-cycles" => out.anim.cycles = number("--anim-cycles", &value("--anim-cycles")?)?,
            "--anim-backdrop" => {
                out.anim.backdrop = match value("--anim-backdrop")?.as_str() {
                    "white" => Backdrop::White,
                    "bars" => Backdrop::Bars,
                    other => return Err(format!("--anim-backdrop wants white or bars, not {other}")),
                }
            }
            "--anim-at" => out.anim.at = Some(pair("--anim-at", &value("--anim-at")?)?),
            "--anim-size" => out.anim.size = Some(pair("--anim-size", &value("--anim-size")?)?),
            "--expect" => {
                out.expect_fail = match value("--expect")?.as_str() {
                    "pass" => false,
                    "fail" => true,
                    other => return Err(format!("--expect wants pass or fail, not {other}")),
                }
            }
            "--b-outside" => out.b_outside = true,
            "--runs" => out.runs = number("--runs", &value("--runs")?)?,
            "--steps" => out.steps = number("--steps", &value("--steps")?)?,
            "--secs" => out.secs = Some(number("--secs", &value("--secs")?)?),
            "--no-cursor" => out.no_cursor = true,
            "--stage" => {
                out.stage = match value("--stage")?.as_str() {
                    "none" => StageKind::None,
                    "bars" => StageKind::Bars,
                    "anim" => StageKind::Anim,
                    "drag" => StageKind::Drag,
                    other => {
                        return Err(format!("--stage wants none, bars, anim or drag, not {other}"))
                    }
                }
            }
            "--run-secs" => out.run_secs = Some(number("--run-secs", &value("--run-secs")?)?),
            "--out" => out.out = PathBuf::from(value("--out")?),
            other => return Err(format!("unknown option {other} (try --help)")),
        }
    }
    if out.runs == 0 || out.steps == 0 {
        return Err("--runs and --steps must be at least 1".into());
    }
    if out.steps >= 16 {
        return Err("--steps must be below 16 (the palette repeats after 16 steps)".into());
    }
    // `--test anim --anim-events ...` is the window animation acceptance of LB2b-3; without
    // --anim-events `--test anim` is the A3 latency test.
    if out.test == Some(TestKind::Anim) && out.anim.events.is_some() {
        out.test = Some(TestKind::AnimWindow);
    }
    Ok(Some(out))
}

fn number<T: std::str::FromStr>(name: &str, v: &str) -> Result<T, String> {
    v.parse().map_err(|_| format!("{name} wants a number, not {v}"))
}

fn on_off(name: &str, v: &str) -> Result<bool, String> {
    match v {
        "on" => Ok(true),
        "off" => Ok(false),
        other => Err(format!("{name} wants on or off, not {other}")),
    }
}

