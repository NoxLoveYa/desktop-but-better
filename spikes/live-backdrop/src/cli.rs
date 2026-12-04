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
                       cap; default 60, except 0 for the latency tests drag, anim, order, popups)
  --fullscreen-switch on|off
                       a fullscreen app on the bar's monitor stops the capture and shows option B
                       (default on without --test and for --test fullscreen, off for the others)
  --test drag|anim|idle|purity|fidelity|content|clicks|visibility|cadence|order|popups|desktop|shadow|cap|fullscreen
                       run a self-test and exit (drag and anim force --passthrough, purity
                       draws the glass magenta; the others are described in the README)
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
}

impl Default for Args {
    fn default() -> Self {
        Self {
            source: SourceKind::Snapshot,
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
            )
        ) || self.stage != StageKind::None
    }

    /// The presents-per-second cap in force: `--fps-cap`, else 60, except that the latency tests
    /// measure the glass path itself and run uncapped (a cap adds up to one interval to every lag).
    pub fn effective_fps_cap(&self) -> u32 {
        self.fps_cap.unwrap_or(match self.test {
            Some(TestKind::Drag | TestKind::Anim | TestKind::Order | TestKind::Popups) => 0,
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
                    other => {
                        return Err(format!(
                            "--test wants drag, anim, idle, purity, fidelity, content, clicks, visibility, cadence, order, popups, desktop, shadow, cap or fullscreen, not {other}"
                        ))
                    }
                })
            }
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
