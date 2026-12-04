//! The command line: `Args`, `DropStyle` and `parse_args`.

use std::path::PathBuf;

use dbb_win::window::HideMethod;

const USAGE: &str = "glass-preview [--snapshot PATH] [--drop-test] [--drop-runs N] [--drop-style around|clean|legacy] [--settings PATH] [--centre X,Y] [--live] [--no-exclude] [--hide-method cloak|hide] [--flushes N] [--refresh-runs N]";

/// What a drop (end of a drag that moved the bubble) runs. `Around` is the app's behaviour;
/// the other two exist for the drop self-test, to measure what they cost on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DropStyle {
    /// Grab with the bubble visible, keep the bubble's pixels from the previous snapshot.
    Around,
    /// The clean refresh (cloak, grab, present, uncloak), as the hotkey runs it.
    Clean,
    /// The first version: cloak, wait, grab, uncloak, and only then render the new frame.
    Legacy,
}

pub(crate) struct Args {
    pub(crate) snapshot: Option<PathBuf>,
    pub(crate) drop_test: bool,
    pub(crate) drop_runs: usize,
    pub(crate) drop_style: DropStyle,
    pub(crate) settings: Option<PathBuf>,
    pub(crate) centre: Option<(i32, i32)>,
    pub(crate) live: bool,
    pub(crate) no_exclude: bool,
    pub(crate) hide_method: HideMethod,
    pub(crate) flushes: u32,
    pub(crate) refresh_runs: usize,
}

pub(crate) fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        snapshot: None,
        drop_test: false,
        drop_runs: 30,
        drop_style: DropStyle::Around,
        settings: None,
        centre: None,
        live: false,
        no_exclude: false,
        hide_method: HideMethod::Cloak,
        flushes: 1,
        refresh_runs: 5,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--snapshot" => args.snapshot = Some(PathBuf::from(value("--snapshot")?)),
            "--drop-test" => args.drop_test = true,
            "--drop-runs" => {
                args.drop_runs = value("--drop-runs")?
                    .parse()
                    .map_err(|e| format!("--drop-runs: {e}"))?
            }
            "--drop-style" => {
                args.drop_style = match value("--drop-style")?.as_str() {
                    "around" => DropStyle::Around,
                    "clean" => DropStyle::Clean,
                    "legacy" => DropStyle::Legacy,
                    other => return Err(format!("unknown drop style {other}")),
                }
            }
            "--settings" => args.settings = Some(PathBuf::from(value("--settings")?)),
            "--centre" | "--center" => {
                let v = value("--centre")?;
                let (x, y) = v.split_once(',').ok_or("--centre wants X,Y")?;
                args.centre = Some((
                    x.trim().parse().map_err(|e| format!("--centre: {e}"))?,
                    y.trim().parse().map_err(|e| format!("--centre: {e}"))?,
                ));
            }
            "--live" => args.live = true,
            "--no-exclude" => args.no_exclude = true,
            "--hide-method" => {
                args.hide_method = match value("--hide-method")?.as_str() {
                    "cloak" => HideMethod::Cloak,
                    "hide" => HideMethod::Hide,
                    other => return Err(format!("unknown hide method {other}")),
                }
            }
            "--flushes" => {
                args.flushes = value("--flushes")?
                    .parse()
                    .map_err(|e| format!("--flushes: {e}"))?
            }
            "--refresh-runs" => {
                args.refresh_runs = value("--refresh-runs")?
                    .parse()
                    .map_err(|e| format!("--refresh-runs: {e}"))?
            }
            "--help" | "-h" => {
                outln!("{USAGE}");
                std::process::exit(0);
            }
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(args)
}
