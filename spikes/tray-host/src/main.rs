//! Spike S3 (docs/shell-design.md 6.5, option T1): host the notification area. See README.md.
//!
//! ```text
//! tray-host --dry                       parser and model self-check, no window, touches nothing
//! tray-host --selftest                  window code on a private class with a sender thread; no explorer, no broadcast
//! tray-host --decode FILE               parse a payload saved by --host (payload-dw1-len*.bin)
//! tray-host --host [--seconds N] [--out DIR] [--show] [--no-initial-broadcast] [--poke EXE]
//! tray-host --rebroadcast               post TaskbarCreated once (recovery)
//! ```

mod host;

// The parser, the table and the policy moved to dbb-win (the product's tray host uses them); the spike keeps its window.
use dbb_win::tray::{payload, policy, table};

use payload::synth::{build, mutate, Rng, Spec};
use payload::{Layout, Tier};
use std::process::ExitCode;

const USAGE: &str = "usage: tray-host --dry | --selftest | --decode FILE | --rebroadcast | \
--host [--seconds N (default 30, 0 = until Ctrl+C)] [--out DIR] [--show] [--no-initial-broadcast] [--poke EXE]";

const DEFAULT_SECONDS: u32 = 30;
const DRY_FUZZ_ROUNDS: usize = 200_000;

fn dry() -> Result<(), String> {
    println!("== parser: every layout and tier ==");
    let mut seeds = Vec::new();
    for layout in [Layout::X86, Layout::X64] {
        for tier in [Tier::V1, Tier::V2, Tier::V3, Tier::V4] {
            let bytes = build(&Spec { layout, tier, tip: format!("{layout} {tier}"), ..Spec::default() });
            let p = payload::parse(&bytes).map_err(|e| format!("{layout} {tier}: {e}"))?;
            if p.nid.layout != layout || p.nid.tier != tier || p.nid.tip != format!("{layout} {tier}") {
                return Err(format!("{layout} {tier}: parsed as {:?}", p.nid));
            }
            println!(
                "  {} {} len={} cbSize={} nid at {} tip={:?}",
                payload::nim_name(p.message),
                layout,
                bytes.len(),
                p.nid.cb_size,
                p.nid_offset,
                p.nid.tip
            );
            seeds.push(bytes);
        }
    }

    println!("== parser: mutation fuzz, {DRY_FUZZ_ROUNDS} rounds ==");
    let mut rng = Rng(0xD1B5_4A32_D192_ED03);
    let (mut ok, mut err) = (0u32, 0u32);
    for i in 0..DRY_FUZZ_ROUNDS {
        let mut d = seeds[i % seeds.len()].clone();
        for _ in 0..1 + rng.below(3) {
            mutate(&mut d, &mut rng);
        }
        match payload::parse(&d) {
            Ok(p) if p.nid_offset + p.nid.cb_size as usize + p.tail_len == d.len() => ok += 1,
            Ok(p) => return Err(format!("parse fitted wrongly: {p:?} for {} bytes", d.len())),
            Err(_) => err += 1,
        }
    }
    println!("  parsed {ok}, rejected {err}, no panic");

    println!("== model and callback encoding ==");
    let mut t = table::IconTable::default();
    let add = payload::parse(&build(&Spec::default())).map_err(|e| e.to_string())?;
    let ver = payload::parse(&build(&Spec {
        message: payload::NIM_SETVERSION,
        version_or_timeout: 4,
        ..Spec::default()
    }))
    .map_err(|e| e.to_string())?;
    println!("  add: {:?}, setversion 4: {:?}", t.apply(&add), t.apply(&ver));
    for (name, event) in [
        ("WM_LBUTTONUP", table::WM_LBUTTONUP),
        ("WM_RBUTTONUP", table::WM_RBUTTONUP),
        ("WM_CONTEXTMENU", table::WM_CONTEXTMENU),
        ("NIN_SELECT", table::NIN_SELECT),
        ("NIN_KEYSELECT", table::NIN_KEYSELECT),
        ("NIN_POPUPOPEN", table::NIN_POPUPOPEN),
        ("NIN_POPUPCLOSE", table::NIN_POPUPCLOSE),
    ] {
        let (w3, l3) = table::callback_params(3, event, 7, -100, 50);
        let (w4, l4) = table::callback_params(4, event, 7, -100, 50);
        println!("  {name:<15} id 7 at (-100, 50): v3 wParam {w3:#x} lParam {l3:#x} | v4 wParam {w4:#x} lParam {l4:#x}");
    }

    println!("== read-only look at the desktop ==");
    match host::find_explorer_tray(0) {
        Some((h, pid)) => println!("  explorer tray window {h:#x}, pid {pid} ({})", host::exe_of(pid)),
        None => println!("  no explorer Shell_TrayWnd (explorer not running?)"),
    }
    Ok(())
}

fn decode(path: &str) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    println!("{} bytes", bytes.len());
    match payload::parse(&bytes) {
        Ok(p) => println!("{p:#?}"),
        Err(e) => println!("not parsed: {e}"),
    }
    Ok(())
}

fn parse_host_args(args: &[String]) -> Result<host::Options, String> {
    let mut o = host::Options {
        class: host::CLASS.to_owned(),
        selftest: false,
        poke_delay_ms: host::POKE_DELAY_MS,
        seconds: DEFAULT_SECONDS,
        out_dir: host::default_out_dir(),
        show: false,
        initial_broadcast: true,
        poke: None,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--seconds" => {
                o.seconds = it.next().and_then(|v| v.parse().ok()).ok_or("--seconds needs a number")?;
            }
            "--out" => o.out_dir = it.next().ok_or("--out needs a folder")?.into(),
            "--show" => o.show = true,
            "--no-initial-broadcast" => o.initial_broadcast = false,
            "--poke" => o.poke = Some(it.next().ok_or("--poke needs an exe name")?.clone()),
            "--host" => {}
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(o)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("--dry") => dry(),
        Some("--selftest") => host::selftest(),
        Some("--decode") => args.get(1).map_or_else(|| Err(USAGE.to_owned()), |p| decode(p)),
        Some("--rebroadcast") => {
            println!("TaskbarCreated broadcast {}", if host::rebroadcast() { "posted" } else { "failed" });
            Ok(())
        }
        Some("--host") => parse_host_args(&args).and_then(|o| host::run(&o)),
        _ => Err(USAGE.to_owned()),
    };
    match result {
        Ok(()) => {
            println!("ok");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
