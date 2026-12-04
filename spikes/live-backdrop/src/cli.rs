//! Command line.

use std::path::PathBuf;

use crate::{
    layout::Bar,
    source::{HideMode, PokeMode, SourceKind},
};

pub const USAGE: &str = "\
live-backdrop: test harness for the live backdrop spike (docs/live-backdrop.md)

usage: live-backdrop [options]

  --source snapshot|monitor|mirror-backdrop|mirror-thumbs|per-window
                       where the pixels behind the glass come from (default snapshot);
                       monitor is the leaky control, the mirrors are LB1 to LB3
  --monitor primary|secondary
                       which monitor the glass, the stage and the test windows are on (default
                       primary). secondary refuses to start on a one-monitor desktop: the desktop
                       tests run there while the owner uses the primary one
  --list-monitors      print the primary and the secondary monitor (position, size, refresh rate)
                       and exit; no window is made
  --bar topbar|dock    which bar the glass is (default topbar)
  --scale 1|2          UI scale of the bar (default 1)
  --appearance F       glass appearance 0..1 (default 0.5; 1 gives the widest blur margin)
  --hide cloak|under|offscreen|alpha
                       how a mirror source hides its window (ignored by snapshot and monitor)
  --poke none|once|every
                       mirror-backdrop only: dirty the mirror window on purpose (default none;
                       see the README: without a poke no frame follows the backdrop)
  --passthrough        draw the backdrop 1:1 inside the glass instead of the glass shader
  --gpu-path on|off    LB4: keep captured frames on the GPU (shared texture + fences, no CPU
                       readback or upload); off is the LB2 CPU path for A/B (default on; only
                       mirror-thumbs has a GPU path)
  --fps-cap N          the glass presents at most N times per second, newest frame always (0 = no
                       cap; default 60, except 0 for the latency tests drag, anim, order, popups;
                       --test anim-window runs with the shipped 60)
  --fullscreen-switch on|off
                       a fullscreen app on the bar's monitor stops the capture and shows option B
                       (default on without --test and for --test fullscreen, off for the others)
  --test drag|anim|idle|purity|fidelity|content|clicks|visibility|cadence|order|popups|desktop|shadow|cap|fullscreen|anim-measure|mica|anim-window
                       run a self-test and exit (drag and anim force --passthrough, purity
                       draws the glass magenta; the others are described in the README;
                       anim-measure opens, hides, minimises, maximises and closes test windows
                       on the real desktop, mica needs --source mirror-thumbs; anim-window (also
                       `--test anim` with --anim-events) is the LB2b-3 acceptance: the mirror
                       holds DWM's open, hide and close animations of windows behind the glass,
                       needs --source mirror-thumbs)
  --anim-kinds K,K     anim-measure: window kinds (framed,popup,popup-shadow,tool,dialog,layered,
                       no-transitions; default all)
  --anim-events E,E    anim-measure: events (open,hide,reshow,minimize,restore,maximize,
                       restore-down,close; default all); anim-window: open,hide,close (default)
  --anim-runs N        anim-measure: runs of the chain for the framed kind (default 10)
  --anim-other-runs N  anim-measure: runs for each other kind (default 3)
  --anim-at X,Y        anim-measure: client area of the test window starts at X,Y (default 640,300)
  --anim-size W,H      anim-measure: client area size (default 480,320)
  --anim-cycles N      anim-window: open/close cycles of the cost check (default 20)
  --anim-backdrop white|bars
                       anim-window: what is behind the test windows: flat white (default) or the
                       stage's saturated 8 px bars (the stress case)
  --expect pass|fail   with --test: the result the run is expected to have; the exit code is 0
                       when the result matches (the snapshot source must fail drag)
  --b-outside          control for drag / anim: put probe B on the real screen next to A instead
                       of inside the glass; the lag must read 0 frames (proves the measurement
                       itself, with real capture timestamps, can report a pass)
  --runs N             runs of drag / anim (default 30)
  --steps N            steps per run of drag / anim (default 12)
  --secs N             idle: seconds per phase (default 10); purity: seconds (default 30)
  --stage none|bars|anim|drag
                       a stage window behind the glass without a test (default none)
  --run-secs N         without --test: exit after N seconds (default: until Ctrl+C)
  --out DIR            where CSV and image dumps go (default: out/ next to the crate)
";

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
    pub poke: PokeMode,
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
            poke: PokeMode::None,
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
            "--hide" => out.hide = value("--hide")?.parse()?,
            "--poke" => out.poke = value("--poke")?.parse()?,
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
                out.anim.kinds = Some(name_list("--anim-kinds", &value("--anim-kinds")?, |n| crate::anim_actor::WindowKind::parse(n).is_some())?)
            }
            "--anim-events" => {
                out.anim.events = Some(name_list("--anim-events", &value("--anim-events")?, |n| crate::anim_curves::Event::parse(n).is_some())?)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_str(s: &str) -> Result<Option<Args>, String> {
        let v: Vec<String> = s.split_whitespace().map(String::from).collect();
        parse(&v)
    }

    #[test]
    fn defaults() {
        let a = parse_str("").unwrap().unwrap();
        assert_eq!(a.source, SourceKind::Snapshot);
        assert_eq!((a.bar, a.scale, a.runs, a.steps), (Bar::TopBar, 1, 30, 12));
        assert!(a.test.is_none() && !a.needs_stage());
    }

    #[test]
    fn full_line() {
        let a = parse_str(
            "--source monitor --bar dock --scale 2 --appearance 1 --hide under --test drag --expect fail --runs 5 --steps 8 --secs 3",
        )
        .unwrap()
        .unwrap();
        assert_eq!(a.source, SourceKind::Monitor);
        assert_eq!((a.bar, a.scale, a.hide), (Bar::Dock, 2, HideMode::Under));
        assert_eq!(a.test, Some(TestKind::Drag));
        assert!(a.expect_fail && a.needs_stage());
        assert_eq!((a.runs, a.steps, a.secs), (5, 8, Some(3)));
    }

    #[test]
    fn lb4_options_and_their_defaults() {
        let a = parse_str("").unwrap().unwrap();
        assert!(a.gpu_path);
        assert_eq!((a.effective_fps_cap(), a.fullscreen_switch_on()), (60, true));
        let a = parse_str("--gpu-path off --fps-cap 30 --fullscreen-switch off").unwrap().unwrap();
        assert!(!a.gpu_path);
        assert_eq!((a.effective_fps_cap(), a.fullscreen_switch_on()), (30, false));
        // The latency tests run uncapped and without the switch unless asked.
        let a = parse_str("--test drag").unwrap().unwrap();
        assert_eq!((a.effective_fps_cap(), a.fullscreen_switch_on()), (0, false));
        let a = parse_str("--test drag --fps-cap 60").unwrap().unwrap();
        assert_eq!(a.effective_fps_cap(), 60);
        // The new tests: capped, and the fullscreen test has its switch.
        let a = parse_str("--test cap").unwrap().unwrap();
        assert_eq!((a.test, a.effective_fps_cap(), a.fullscreen_switch_on()), (Some(TestKind::Cap), 60, false));
        let a = parse_str("--test fullscreen").unwrap().unwrap();
        assert!(a.fullscreen_switch_on() && a.needs_stage());
    }

    #[test]
    fn lb2b_2_options_and_their_defaults() {
        let a = parse_str("--test anim-measure").unwrap().unwrap();
        assert_eq!(a.test, Some(TestKind::AnimMeasure));
        assert!(!a.needs_stage(), "anim-measure makes its own stage");
        assert_eq!(
            a.anim,
            AnimArgs {
                kinds: None,
                events: None,
                runs: 10,
                other_runs: 3,
                at: None,
                size: None,
                cycles: 20,
                backdrop: Backdrop::White
            }
        );
        let a = parse_str(
            "--test anim-measure --anim-kinds framed,dialog --anim-events open,restore-down --anim-runs 5 --anim-other-runs 2 --anim-at 300,200 --anim-size 300,150",
        )
        .unwrap()
        .unwrap();
        assert_eq!(a.anim.kinds, Some(vec!["framed".to_string(), "dialog".to_string()]));
        assert_eq!(a.anim.events, Some(vec!["open".to_string(), "restore-down".to_string()]));
        assert_eq!((a.anim.runs, a.anim.other_runs), (5, 2));
        assert_eq!((a.anim.at, a.anim.size), (Some((300, 200)), Some((300, 150))));
        // The Mica test needs the stage the other mirror tests use, and a mirror source.
        let m = parse_str("--source mirror-thumbs --test mica").unwrap().unwrap();
        assert_eq!(m.test, Some(TestKind::Mica));
        assert!(m.needs_stage());
    }

    #[test]
    fn the_window_animation_test_is_anim_with_events_or_anim_window() {
        // Without --anim-events `--test anim` is the A3 latency test, uncapped like the other latency tests.
        let a = parse_str("--test anim").unwrap().unwrap();
        assert_eq!(a.test, Some(TestKind::Anim));
        assert!(a.needs_stage());
        // With them it is the LB2b-3 acceptance; it makes its own backdrop, and runs with the shipped cap of 60.
        for line in ["--test anim --anim-events open,hide,close", "--test anim-window"] {
            let a = parse_str(&format!("--source mirror-thumbs {line} --anim-cycles 5")).unwrap().unwrap();
            assert_eq!(a.test, Some(TestKind::AnimWindow), "{line}");
            assert!(!a.needs_stage() && a.effective_fps_cap() == 60 && !a.fullscreen_switch_on());
            assert_eq!(a.anim.cycles, 5);
        }
        assert!(parse_str("--anim-cycles x").is_err());
        let a = parse_str("--test anim-window --fps-cap 0 --anim-backdrop bars").unwrap().unwrap();
        assert_eq!((a.effective_fps_cap(), a.anim.backdrop), (0, Backdrop::Bars));
        assert!(parse_str("--anim-backdrop grey").is_err());
    }

    #[test]
    fn the_monitor_defaults_to_the_primary_and_the_secondary_is_asked_for() {
        assert_eq!(parse_str("").unwrap().unwrap().monitor, MonitorChoice::Primary);
        let a = parse_str("--monitor secondary").unwrap().unwrap();
        assert_eq!(a.monitor, MonitorChoice::Secondary);
        assert!(parse_str("--monitor third").is_err());
    }

    #[test]
    fn lb2b_2_options_reject_bad_input() {
        for bad in [
            "--anim-kinds nope",
            "--anim-kinds framed,nope",
            "--anim-events snap",
            "--anim-at 300",
            "--anim-at a,b",
            "--anim-size 100;200",
            "--anim-size -1,2",
            "--anim-runs x",
            "--anim-other-runs",
        ] {
            assert!(parse_str(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rejects_bad_input() {
        for bad in [
            "--gpu-path maybe",
            "--fps-cap fast",
            "--fullscreen-switch 1",
            "--source",
            "--hide never",
            "--poke often",
            "--source nope",
            "--bar side",
            "--scale 3",
            "--test fly",
            "--runs x",
            "--runs 0",
            "--steps 16",
            "--wat",
        ] {
            assert!(parse_str(bad).is_err(), "{bad}");
        }
        assert!(parse_str("--help").unwrap().is_none());
    }
}
