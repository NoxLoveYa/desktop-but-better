//! tab-probe: read-only spike. How can the top bar show a browser's active tab title (Arc, Dia)?
//!
//!   tab-probe title <exe>                      window class and masked title tail of a browser's windows
//!   tab-probe tree  <exe>                      UIA structure (no names) and the names of the selected items
//!   tab-probe find  <exe>                      cold and warm time to find the selected tab
//!   tab-probe watch <exe> [baseline_s idle_s user_s]   event counts, idle cost, bursts while the owner uses it
//!   tab-probe sweep <exe> <secs> [poll_s]      every WinEvent and a wide set of UIA events, correlated with real tab changes
//!   tab-probe docs  <exe>                      every Document and webContentsHost: path, offscreen, rect, name len+hash
//!   tab-probe hooktest <exe|all> [secs]        count WinEvents the sweep's hook thread receives (no input)
//!   tab-probe report <log>                     the sweep report from out/sweep-<time>.log (also after a crash)
//!   tab-probe winui <exe> [--title-hash h|--title t]   the native (WinUI) layer only; never enters the web contents
//!   tab-probe winui-watch <exe> <secs> [--title-hash h]   Name + structure events on the sidebar and toolbar scopes only
//!
//! No input, no focus, no clicks, no window changes. Only reads and listens. Names printed: selected items only
//! (`sweep` prints only the length and a 4-char hash of a document name).

mod docs;
mod hooktest;
mod prop_handler;
mod report;
mod sweep;
mod sweep_log;
mod sweep_report;
mod sweep_run;
mod uia;
mod watch;
mod win;
mod winui;

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

use win::{cpu_ms, mask, own_cost, pids_named, top_windows};

fn main() {
    // UIA rectangles and window rects must be in the same (physical pixel) space.
    // SAFETY: plain call before any window or UIA use; a failure only means the process is already aware.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let args: Vec<String> = std::env::args().collect();
    let (Some(mode), Some(exe)) = (args.get(1), args.get(2)) else {
        eprintln!("usage: tab-probe title|tree|find|watch <exe stem> [baseline_s idle_s user_s]");
        eprintln!("       tab-probe sweep <exe stem> <secs> [poll_s]");
        eprintln!("       tab-probe report <sweep log>");
        eprintln!("       tab-probe winui <exe stem> [--title-hash <hex>]");
        eprintln!("       tab-probe winui-watch <exe stem> <secs> [--title-hash <hex>]");
        return;
    };
    let num = |i: usize, d: u64| args.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
    let result = match mode.as_str() {
        "report" => sweep_log::report(exe),
        "sweep" => sweep_run::run(exe, num(3, 60), num(4, 2)),
        "winui" => winui::title_hash(&args).and_then(|t| winui::run(exe, t)),
        "winui-watch" => {
            winui::title_hash(&args).and_then(|t| winui::run_watch(exe, num(3, 30), t))
        }
        "docs" => docs::run(exe),
        "hooktest" => hooktest::run(exe, num(3, 10)),
        "title" => {
            title(exe);
            Ok(())
        }
        "tree" | "find" | "watch" => run_uia(mode, exe, num(3, 30), num(4, 30), num(5, 60)),
        _ => Err("unknown mode".to_string()),
    };
    if let Err(e) = result {
        eprintln!("error: {e}");
    }
}

fn title(exe: &str) {
    let tops = top_windows(exe);
    println!(
        "{exe}: {} processes, {} top-level windows",
        pids_named(exe).len(),
        tops.len()
    );
    for t in tops {
        let full = win::window_title(t.hwnd);
        // The tab part is cut: only the tail after the last separator is kept (the app name).
        let sep = [" - ", " \u{2014} "]
            .iter()
            .filter_map(|s| full.rfind(s).map(|i| (i, s.len())))
            .max();
        let tail = sep
            .map(|(i, n)| mask(&full[i + n..]))
            .unwrap_or_else(|| "<no separator>".into());
        println!(
            "  class={} title_len={} tail={tail:?} has_tab_prefix={}",
            t.class,
            full.chars().count(),
            sep.is_some()
        );
    }
}

fn run_uia(mode: &str, exe: &str, baseline: u64, idle: u64, user: u64) -> Result<(), String> {
    if mode == "watch" && exe == "desktop" {
        return plumbing_check(idle);
    }
    let top = top_windows(exe)
        .into_iter()
        .next()
        .ok_or_else(|| format!("{exe}: no visible top-level window"))?;
    println!(
        "{exe}: pid {} window class {} (biggest of its top-level windows)",
        top.pid, top.class
    );
    let pids = pids_named(exe);
    if mode == "watch" {
        return watch_run(exe, &top, &pids, baseline, idle, user);
    }
    let ctx = uia::Ctx::new().map_err(|e| e.to_string())?;
    match mode {
        "tree" => uia::dump(&ctx, top.hwnd),
        _ => uia::find_timing(&ctx, top.hwnd),
    }
    .map_err(|e| e.to_string())
}

/// `watch desktop <_> <secs>`: the same handlers on the desktop root (any app), to prove the plumbing delivers
/// events when nothing in the browser moves. Only listens; prints counts per source.
fn plumbing_check(secs: u64) -> Result<(), String> {
    let ctx = uia::Ctx::new().map_err(|e| e.to_string())?;
    let log = watch::Log::new(0);
    // SAFETY: plain COM call.
    let root = unsafe { ctx.auto.GetRootElement() }.map_err(|e| e.to_string())?;
    let which = std::env::var("TAB_EVENTS").unwrap_or_else(|_| "name,focus,sel".into());
    watch::subscribe(&ctx, &root, &log, &which.split(',').collect::<Vec<_>>())
        .map_err(|e| e.to_string())?;
    std::thread::sleep(Duration::from_secs(secs));
    // SAFETY: removes the registrations made above.
    unsafe { ctx.auto.RemoveAllEventHandlers() }.map_err(|e| e.to_string())?;
    let evs = log.evs.lock().unwrap();
    report::summary(&evs, &["desktop-wide plumbing check"], &[secs as f64]);
    for src in ["uia-name", "uia-focus", "uia-selected"] {
        report::shapes(&evs, src);
    }
    Ok(())
}

fn watch_run(
    exe: &str,
    top: &win::Top,
    pids: &[u32],
    baseline: u64,
    idle: u64,
    user: u64,
) -> Result<(), String> {
    let ctx = uia::Ctx::new().map_err(|e| e.to_string())?;
    let log = watch::Log::new(top.pid);
    let secs = [baseline as f64, idle as f64, user as f64];
    let names = [
        "baseline (no subscription)",
        "idle (subscribed)",
        "user (subscribed)",
    ];
    let mut cost = Vec::new();
    // Phase 0: nothing subscribed and no UIA call on the browser yet.
    let t = Instant::now();
    let (c0, y0) = (cpu_ms(pids), own_cost());
    std::thread::sleep(Duration::from_secs(baseline));
    cost.push((
        cpu_ms(pids) - c0,
        own_cost().0 - y0.0,
        own_cost().1 - y0.1,
        t.elapsed(),
    ));

    let root = ctx.root(top.hwnd).map_err(|e| e.to_string())?;
    // Arc exposes no selected tab: the active tab's title is the Name of the web document.
    if let Some(e) = docs::shown_document(&ctx, &root, &docs::client_rect(top.hwnd)) {
        *log.selected.lock().unwrap() = uia::cached_name(&e);
        println!(
            "initial document name: {:?} at {}",
            mask(&uia::cached_name(&e)),
            uia::label(&e)
        );
    } else {
        println!("initial document: none on screen");
    }
    watch::subscribe(&ctx, &root, &log, &["sel", "name", "focus", "struct"])
        .map_err(|e| e.to_string())?;
    let hook = watch::start_winevents(log.clone(), top.hwnd, top.pid);
    for (phase, s) in [(1usize, idle), (2, user)] {
        log.phase.store(phase, Ordering::Relaxed);
        println!("-- phase {phase} ({}) for {s} s", names[phase]);
        let t = Instant::now();
        let (c0, y0, n0) = (
            cpu_ms(pids),
            own_cost(),
            log.callbacks.load(Ordering::Relaxed),
        );
        std::thread::sleep(Duration::from_secs(s));
        let (y1, n1) = (own_cost(), log.callbacks.load(Ordering::Relaxed));
        println!(
            "   callbacks {} (every handler call, any process for focus)",
            n1 - n0
        );
        cost.push((cpu_ms(pids) - c0, y1.0 - y0.0, y1.1 - y0.1, t.elapsed()));
    }
    // SAFETY: removes the registrations made above.
    unsafe { ctx.auto.RemoveAllEventHandlers() }.map_err(|e| e.to_string())?;
    watch::stop_winevents(hook);
    for (i, (target, own, cycles, d)) in cost.iter().enumerate() {
        println!(
            "{}: {exe} CPU {target} ms over {:.0} s; probe CPU {own} ms, {cycles} cycles",
            names[i],
            d.as_secs_f64()
        );
    }
    let evs = log.evs.lock().unwrap();
    report::summary(&evs, &names, &secs);
    report::bursts(&evs, 2);
    for src in [
        "uia-selected",
        "uia-name",
        "uia-focus",
        "uia-structure",
        "we-name-window",
        "we-name-object",
        "we-selection",
    ] {
        report::shapes(&evs, src);
    }
    Ok(())
}
