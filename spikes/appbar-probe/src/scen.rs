//! The measurement scenarios. Each prints plain text that goes into README.md.

use crate::calc::{change_span, expected_work, stat, transitions, Edge, Rect};
use crate::os::*;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MS: fn(u64) -> Duration = Duration::from_millis;
const TOP: i32 = 37;
const DOCK: i32 = 85;

fn flush() {
    let _ = std::io::stdout().flush();
}

fn print_work(mons: &[Monitor], w: &[Rect], indent: &str) {
    for (m, r) in mons.iter().zip(w) {
        println!("{indent}{}: work {r}  (monitor {})", m.name, m.rc);
    }
}

fn describe(h: windows::Win32::Foundation::HWND) -> String {
    format!("{:#x} class {} pid {}", val(h), class_of(h), pid_of(h))
}

fn ms(d: Duration) -> String {
    format!("{:.1} ms", d.as_secs_f64() * 1000.0)
}

fn clean_check(mons: &[Monitor], base: &[Rect]) -> bool {
    let now = work_areas(mons);
    let ok = now == base;
    println!("end state: work areas {} baseline", if ok { "equal" } else { "DIFFER FROM" });
    if !ok {
        print_work(mons, &now, "  now: ");
        print_work(mons, base, "  baseline: ");
    }
    ok
}

// ---------------------------------------------------------------- taskbar auto-hide guard

fn state_file() -> PathBuf {
    std::env::temp_dir().join("appbar-probe-autohide.txt")
}

/// Sets explorer's taskbar auto-hide and restores the original value on drop. The original is written to a file so
/// `restore-autohide` can undo a run that died.
pub struct AutohideGuard {
    orig: bool,
}

impl AutohideGuard {
    pub fn set_on() -> Self {
        let g = Self::new();
        g.apply(true);
        g
    }
    fn new() -> Self {
        let orig = match std::fs::read_to_string(state_file()) {
            Ok(s) => s.trim() == "1",
            Err(_) => {
                let o = taskbar_autohide();
                let _ = std::fs::write(state_file(), if o { "1" } else { "0" });
                o
            }
        };
        Self { orig }
    }
    fn apply(&self, on: bool) {
        if taskbar_autohide() != on {
            set_taskbar_autohide(on);
            pump_for(MS(2500));
        }
    }
}

impl Drop for AutohideGuard {
    fn drop(&mut self) {
        self.apply(self.orig);
        let _ = std::fs::remove_file(state_file());
        println!("taskbar auto-hide restored to {} (now {})", self.orig, taskbar_autohide());
    }
}

pub fn restore_autohide() {
    match std::fs::read_to_string(state_file()) {
        Ok(s) => {
            let on = s.trim() == "1";
            set_taskbar_autohide(on);
            pump_for(MS(2500));
            let _ = std::fs::remove_file(state_file());
            println!("restored auto-hide to {on}; now {}", taskbar_autohide());
        }
        Err(_) => println!("no saved state: nothing to restore (auto-hide is {})", taskbar_autohide()),
    }
}

// ---------------------------------------------------------------- info

pub fn info(mons: &[Monitor]) {
    println!("process DPI awareness: {}", dpi_awareness_name());
    for m in mons {
        println!(
            "{} primary={} dpi={} ({}%) rcMonitor {} rcWork {}",
            m.name,
            m.primary,
            m.dpi,
            m.dpi * 100 / 96,
            m.rc,
            m.work
        );
    }
    for t in taskbars() {
        println!("taskbar {:#x} {} pid {} visible={} rect {}", t.hwnd, t.class, t.pid, t.visible, t.rect);
    }
    println!("ABM_GETSTATE {:#x} (auto-hide {})", ab_state(), taskbar_autohide());
    for m in mons {
        println!("{} autohide-bar owner: bottom {} / top {}", m.name, who(Edge::Bottom, m), who(Edge::Top, m));
    }
    for w in foreign_maximised() {
        println!("maximised app window {:#x} class {} pid {} frame {}", w.hwnd, w.class, w.pid, frame(hwnd_of(w.hwnd)));
    }
    println!("foreground: {}", describe(foreground()));
}

// ---------------------------------------------------------------- reserve (rects, work area, physical pixels)

pub fn reserve(mons: &[Monitor]) {
    println!("process DPI awareness: {}", dpi_awareness_name());
    for m in mons {
        println!("{} dpi {} rcMonitor {}", m.name, m.dpi, m.rc);
    }
    println!("taskbar auto-hide: {}", taskbar_autohide());
    let base = work_areas(mons);
    println!("baseline work areas:");
    print_work(mons, &base, "  ");
    println!("\n-- one bar at a time (QUERYPOS rc = whole monitor; strip = queried rect cut to size)");
    for (mi, m) in mons.iter().enumerate() {
        for (edge, size) in [(Edge::Top, TOP), (Edge::Bottom, DOCK)] {
            drain_events();
            let mut bar = Bar::new(&format!("mon{mi} {edge:?}"));
            let s = Sampler::start(mons, &[]);
            pump_for(MS(30));
            let origin = s.now_ms();
            let t = Instant::now();
            let p = bar.reserve(edge, m.rc, size, true);
            let api = t.elapsed();
            pump_for(MS(400));
            let evs = drain_events();
            let states = s.stop();
            let after = work_areas(mons);
            let want = expected_work(base[mi], &[(edge, p.set_out)]);
            println!("{} {edge:?} {size} px (window dpi {}):", m.name, dpi_of_window(bar.hwnd));
            println!("  ABM_NEW {:?} ({}), QUERYPOS {} -> {} ({}), SETPOS {} -> {} ({})",
                p.new_ok, ms(p.t_new), p.query_in, p.query_out, ms(p.t_query), p.strip, p.set_out, ms(p.t_set));
            println!("  work after: {} = expected {} : {}", after[mi], want, after[mi] == want);
            for (j, a) in after.iter().enumerate() {
                if j != mi {
                    println!("  other monitor {} unchanged: {}", mons[j].name, *a == base[j]);
                }
            }
            let cols: Vec<usize> = (0..mons.len()).collect();
            match change_span(&states, &cols, origin) {
                Some((f, l)) => println!("  work area changed +{f:.1}..+{l:.1} ms after the first call (calls took {})", ms(api)),
                None => println!("  work area never changed (calls took {})", ms(api)),
            }
            print_events(t, &evs, "  ");
            drain_events();
            let t = Instant::now();
            let rm = bar.remove();
            pump_for(MS(400));
            println!("  ABM_REMOVE ({}): work back to baseline: {}", ms(rm), work_areas(mons) == base);
            print_events(t, &drain_events(), "  ");
        }
    }

    println!("\n-- top 37 + dock 85 on every monitor together, then a 5th bar (30 px) on the dock's edge");
    drain_events();
    let mut bars: Vec<(Bar, Edge, usize, Rect)> = Vec::new();
    for (mi, m) in mons.iter().enumerate() {
        for (edge, size) in [(Edge::Top, TOP), (Edge::Bottom, DOCK)] {
            let mut b = Bar::new(&format!("mon{mi} {edge:?}"));
            let p = b.reserve(edge, m.rc, size, true);
            println!("  {} {edge:?}: QUERYPOS -> {} ; SETPOS -> {}", m.name, p.query_out, p.set_out);
            bars.push((b, edge, mi, p.set_out));
        }
    }
    pump_for(MS(600));
    let after = work_areas(mons);
    for (mi, m) in mons.iter().enumerate() {
        let strips: Vec<(Edge, Rect)> = bars.iter().filter(|b| b.2 == mi).map(|b| (b.1, b.3)).collect();
        let want = expected_work(base[mi], &strips);
        println!("  {} work {} expected {} : {}", m.name, after[mi], want, after[mi] == want);
    }
    pump_for(MS(400));
    drain_events();
    let t = Instant::now();
    let mut extra = Bar::new("extra bottom");
    let p = extra.reserve(Edge::Bottom, mons[0].rc, 30, true);
    println!("  5th bar (bottom, 30 px) on {}: QUERYPOS -> {} ; SETPOS -> {} (a later bar sits {} the first)",
        mons[0].name, p.query_out, p.set_out,
        if p.set_out.b <= bars[1].3.t { "outside (above)" } else { "inside" });
    pump_for(MS(400));
    print_events(t, &drain_events(), "  ");
    drop(extra);
    drop(bars);
    pump_for(MS(500));
    clean_check(mons, &base);
}

// ---------------------------------------------------------------- hold (child process of `kill`)

pub fn hold(mons: &[Monitor], mi: usize, edge: Edge, size: i32, secs: u64) {
    let mut bar = Bar::new("holder");
    let p = bar.reserve(edge, mons[mi].rc, size, true);
    println!("READY hwnd={:#x} strip={}", val(bar.hwnd), p.set_out);
    flush();
    pump_for(Duration::from_secs(secs));
    // Safety net: if nobody killed us, leave cleanly.
}

fn spawn_holder(mi: usize, edge: &str, size: i32) -> (std::process::Child, windows::Win32::Foundation::HWND) {
    let exe = std::env::current_exe().expect("exe path");
    let mut child = Command::new(exe)
        .args(["hold", "--mon", &mi.to_string(), "--edge", edge, "--size", &size.to_string(), "--secs", "40"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn holder");
    let mut line = String::new();
    BufReader::new(child.stdout.as_mut().unwrap()).read_line(&mut line).expect("holder line");
    let h = line
        .split_whitespace()
        .find_map(|p| p.strip_prefix("hwnd=0x"))
        .and_then(|v| usize::from_str_radix(v, 16).ok())
        .unwrap_or_else(|| panic!("holder said {line:?}"));
    (child, hwnd_of(h))
}

// ---------------------------------------------------------------- kill

pub fn kill(mons: &[Monitor], mi: usize) {
    let base = work_areas(mons);
    let m = &mons[mi];
    println!("taskbar auto-hide: {}", taskbar_autohide());
    println!("baseline:");
    print_work(mons, &base, "  ");

    println!("\n-- experiment 1: kill the holder (TerminateProcess), watch, then ABM_REMOVE of the dead HWND from this process");
    let (mut child, dead) = spawn_holder(mi, "bottom", DOCK);
    pump_for(MS(400));
    let reserved = work_areas(mons);
    println!("holder {} on {} bottom: work {} (reserved: {})", describe_dead(dead), m.name, reserved[mi], reserved != base);
    let s = Sampler::start(mons, &[]);
    pump_for(MS(30));
    let origin = s.now_ms();
    let _ = child.kill();
    let _ = child.wait();
    let tk = Instant::now();
    println!("holder killed; window still exists: {}", is_window(dead));
    pump_for(MS(300));
    let (cols, states) = (s.cols.clone(), s.stop());
    println!("work area timeline after TerminateProcess (ms after the kill call started):");
    print_timeline(&cols, &states, origin, "  ");
    for wait in [0u64, 100, 400, 1000, 2500, 6000] {
        let target = MS(wait);
        let el = tk.elapsed();
        if target > el {
            pump_for(target - el);
        }
        let now = work_areas(mons);
        println!("  +{:>5} ms after kill: {} work {} (still reserved: {})", wait, m.name, now[mi], now[mi] != base[mi]);
    }
    let t = Instant::now();
    let (ok, dur) = ab_remove(dead);
    println!("ABM_REMOVE of the dead HWND from a second process: result {ok} ({})", ms(dur));
    for wait in [50u64, 300, 1000] {
        let el = t.elapsed();
        if MS(wait) > el {
            pump_for(MS(wait) - el);
        }
        let now = work_areas(mons);
        println!("  +{:>5} ms after remove: work {} (cleared: {})", wait, now[mi], now == base);
    }

    println!("\n-- experiment 2: kill, then another bar registers on the same edge (does the dead one still count?)");
    let (mut child, dead2) = spawn_holder(mi, "bottom", DOCK);
    pump_for(MS(300));
    let _ = child.kill();
    let _ = child.wait();
    pump_for(MS(300));
    let mut other = Bar::new("second");
    let p = other.reserve(Edge::Bottom, m.rc, 30, true);
    println!("second bar QUERYPOS -> {} ; strip {} (dead holder counted: {})", p.query_out, p.strip,
        p.query_out.b < base[mi].b - 1 || p.query_out.b < m.rc.b - 1 && base[mi].b == m.rc.b);
    pump_for(MS(400));
    println!("work with dead holder + second bar: {}", work_areas(mons)[mi]);
    other.remove();
    pump_for(MS(400));
    println!("after the second bar left: work {}", work_areas(mons)[mi]);
    let (ok, dur) = ab_remove(dead2);
    pump_for(MS(400));
    println!("ABM_REMOVE of dead holder 2: {ok} ({}); work {} cleared: {}", ms(dur), work_areas(mons)[mi], work_areas(mons) == base);

    println!("\n-- experiment 3: ABM_REMOVE of a LIVE bar owned by another process");
    let (mut child, live) = spawn_holder(mi, "bottom", DOCK);
    pump_for(MS(300));
    let (ok, dur) = ab_remove(live);
    pump_for(MS(500));
    println!("ABM_REMOVE of a live foreign HWND: {ok} ({}); work {} cleared: {}", ms(dur), work_areas(mons)[mi], work_areas(mons) == base);
    let _ = child.kill();
    let _ = child.wait();
    pump_for(MS(300));
    println!();
    let ok = clean_check(mons, &base);
    if !ok {
        println!("STALE RESERVATION LEFT: restart explorer (`appbar-probe restart-explorer`) to clear it");
    }
}

fn describe_dead(h: windows::Win32::Foundation::HWND) -> String {
    format!("{:#x}", val(h))
}

// ---------------------------------------------------------------- fullscreen

pub fn fullscreen(mons: &[Monitor], mi: usize, activate: bool) {
    let base = work_areas(mons);
    println!("taskbar auto-hide: {}", taskbar_autohide());
    let mut bars: Vec<(Bar, String)> = Vec::new();
    for (i, m) in mons.iter().enumerate() {
        for (edge, size) in [(Edge::Top, TOP), (Edge::Bottom, DOCK)] {
            let name = format!("bar mon{i} {edge:?}");
            let mut b = Bar::new(&name);
            b.reserve(edge, m.rc, size, true);
            bars.push((b, name));
        }
    }
    pump_for(MS(600));
    drain_events();
    let before = work_areas(mons);
    let fg0 = foreground();
    println!("foreground before: {}", describe(fg0));
    let variants: &[bool] = if activate { &[false, true] } else { &[false] };
    for &act in variants {
        println!("\n-- fullscreen popup on {} ({}):", mons[mi].name, if act { "ACTIVATED, 2 s" } else { "WS_EX_NOACTIVATE" });
        drain_events();
        let t = Instant::now();
        let fs = create_fullscreen("fullscreen", &mons[mi], act);
        if act {
            set_foreground(fs);
        }
        pump_for(MS(2000));
        println!("  foreground now: {}", describe(foreground()));
        print_events(t, &drain_events(), "  ");
        println!("  work areas unchanged by the fullscreen window: {}", work_areas(mons) == before);
        let t = Instant::now();
        destroy(fs);
        if act && is_window(fg0) {
            set_foreground(fg0);
        }
        pump_for(MS(1500));
        println!("  after closing it:");
        print_events(t, &drain_events(), "    ");
    }
    drop(bars);
    pump_for(MS(500));
    clean_check(mons, &base);
}

// ---------------------------------------------------------------- autohide

fn who(e: Edge, m: &Monitor) -> String {
    ab_get_autohide(e, m.rc).map(describe).unwrap_or_else(|| "none".into())
}

/// Sets explorer's auto-hide to `on` from the opposite value, so explorer registers (or drops) its own autohide bar anew.
fn reassert(on: bool) {
    set_taskbar_autohide(!on);
    pump_for(MS(2000));
    set_taskbar_autohide(on);
    pump_for(MS(2500));
}

pub fn autohide(mons: &[Monitor]) {
    let base = work_areas(mons);
    let guard = AutohideGuard::new();
    println!("original taskbar auto-hide: {}", guard.orig);

    for phase_on in [true, false] {
        for with_new in [false, true] {
            println!(
                "\n=== explorer's taskbar auto-hide {}; our bars {} ABM_NEW ===",
                if phase_on { "ON (the state the guard sets)" } else { "OFF" },
                if with_new { "with" } else { "without" }
            );
            reassert(phase_on);
            println!("ABM_GETSTATE auto-hide: {}", taskbar_autohide());
            for t in taskbars() {
                println!("  taskbar {:#x} {} visible={} rect {}", t.hwnd, t.class, t.visible, t.rect);
            }
            print_work(mons, &work_areas(mons), "  ");
            for (mi, m) in mons.iter().enumerate() {
                println!("  -- {}", m.name);
                println!("  GET bottom: {}   GET top: {}", who(Edge::Bottom, m), who(Edge::Top, m));
                let mut b1 = Bar::new(&format!("auto{mi}a"));
                let mut b2 = Bar::new(&format!("auto{mi}b"));
                if with_new {
                    b1.registered = ab_new(b1.hwnd).0;
                    b2.registered = ab_new(b2.hwnd).0;
                }
                println!("  bar1 = {:#x}, bar2 = {:#x}", val(b1.hwnd), val(b2.hwnd));
                let r1 = ab_set_autohide(b1.hwnd, Edge::Bottom, m.rc, true);
                println!("  bar1 SET bottom -> {r1}; GET bottom: {}", who(Edge::Bottom, m));
                let r2 = ab_set_autohide(b2.hwnd, Edge::Bottom, m.rc, true);
                println!("  bar2 SET bottom -> {r2}; GET bottom: {}", who(Edge::Bottom, m));
                let rt = ab_set_autohide(b1.hwnd, Edge::Top, m.rc, true);
                println!("  bar1 SET top -> {rt}; GET top: {}", who(Edge::Top, m));
                pump_for(MS(300));
                print_work(mons, &work_areas(mons), "    work with our autohide bars: ");
                // The SET and GET above leave the owner state to be read; now try to unregister from a non-owner.
                let ru = ab_set_autohide(b2.hwnd, Edge::Bottom, m.rc, false);
                println!("  bar2 (not the owner) UNREGISTER bottom -> {ru}; GET bottom: {}", who(Edge::Bottom, m));
                if mi == 0 && !phase_on {
                    println!("  -- explorer's auto-hide ON (ABM_SETSTATE) while bar1 owns the bottom edge");
                    set_taskbar_autohide(true);
                    pump_for(MS(2500));
                    println!("  ABM_GETSTATE auto-hide: {}; GET bottom: {}", taskbar_autohide(), who(Edge::Bottom, m));
                    for t in taskbars() {
                        println!("  taskbar {:#x} {} visible={} rect {}", t.hwnd, t.class, t.visible, t.rect);
                    }
                    print_work(mons, &work_areas(mons), "    work: ");
                    set_taskbar_autohide(false);
                    pump_for(MS(2000));
                }
                let ru1 = ab_set_autohide(b1.hwnd, Edge::Bottom, m.rc, false);
                let ru2 = ab_set_autohide(b1.hwnd, Edge::Top, m.rc, false);
                println!("  bar1 UNREGISTER bottom -> {ru1}, top -> {ru2}; GET bottom: {} top: {}", who(Edge::Bottom, m), who(Edge::Top, m));
                print_events(Instant::now(), &drain_events(), "  ");
            }
        }
    }
    drop(guard);
    pump_for(MS(800));
    clean_check(mons, &base);
}

// ---------------------------------------------------------------- move

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Approach {
    SetPos,
    RemoveNew,
    MakeBeforeBreak,
    ZeroHeight,
}

impl Approach {
    fn name(self) -> &'static str {
        match self {
            Approach::SetPos => "A. same bar: QUERYPOS+SETPOS on the other monitor",
            Approach::RemoveNew => "B. same bar: ABM_REMOVE, then ABM_NEW+QUERYPOS+SETPOS",
            Approach::MakeBeforeBreak => "C. two bars: new one registers on target, then old one ABM_REMOVEd",
            Approach::ZeroHeight => "D. two bars on both monitors: target SETPOS 85 px, old SETPOS 0 px",
        }
    }
}

struct MoveResult {
    api: f64,
    work_first: Option<f64>,
    work_last: Option<f64>,
    own_last: Option<f64>,
    foreign_last: Option<f64>,
    own_steps_max: usize,
    foreign_steps_max: usize,
    final_ok: bool,
    own_follow: bool,
}

pub fn moves(mons: &[Monitor], n: usize) {
    if mons.len() < 2 {
        println!("needs two monitors");
        return;
    }
    let base = work_areas(mons);
    println!("taskbar auto-hide: {}", taskbar_autohide());
    println!("baseline work areas:");
    print_work(mons, &base, "  ");

    let own: Vec<(String, usize)> =
        mons.iter().map(|m| (format!("own-max {}", m.name), val(create_maximised("max", m)))).collect();
    let foreign: Vec<(String, usize)> = foreign_maximised()
        .into_iter()
        .enumerate()
        .map(|(i, w)| (format!("app#{i} {}", w.class), w.hwnd))
        .collect();
    pump_for(MS(800));
    println!("probe maximised windows (one per monitor, near-invisible):");
    for (i, (l, h)) in own.iter().enumerate() {
        let f = frame(hwnd_of(*h));
        println!(
            "  {l}: zoomed {} frame {} GetWindowRect {} (= work area: {})",
            is_zoomed(hwnd_of(*h)),
            f,
            window_rect(hwnd_of(*h)),
            f == base[i]
        );
    }
    println!("maximised windows of other apps tracked (read-only): {}", foreign.len());
    for (l, h) in &foreign {
        println!("  {l}: frame {}", frame(hwnd_of(*h)));
    }
    let mut tracked = own.clone();
    tracked.extend(foreign.iter().cloned());
    let fg0 = foreground();

    struct Row {
        ap: Approach,
        api: Vec<f64>,
        work: Vec<f64>,
        own: Vec<f64>,
        apps: Vec<f64>,
        own_steps: usize,
        app_steps: usize,
        clean: usize,
    }
    let mut summary: Vec<Row> = Vec::new();
    for ap in [Approach::SetPos, Approach::RemoveNew, Approach::MakeBeforeBreak, Approach::ZeroHeight] {
        println!("\n##### {} ({} moves, alternating {} <-> {})", ap.name(), n, mons[0].name, mons[1].name);
        let mut a = Bar::new("dock A");
        let mut b = Bar::new("dock B");
        a.reserve(Edge::Bottom, mons[0].rc, DOCK, true);
        if ap == Approach::ZeroHeight {
            b.reserve(Edge::Bottom, mons[1].rc, 0, true);
        }
        pump_for(MS(700));
        drain_events();
        let mut owner = 0usize; // MakeBeforeBreak: which bar holds the strip
        let mut res = Vec::new();
        for i in 0..n {
            let (from, to) = if i % 2 == 0 { (0, 1) } else { (1, 0) };
            let s = Sampler::start(mons, &tracked);
            pump_for(MS(40));
            let origin = s.now_ms();
            let t = Instant::now();
            let strip_to = match ap {
                Approach::SetPos => a.reserve(Edge::Bottom, mons[to].rc, DOCK, false).set_out,
                Approach::RemoveNew => {
                    a.remove();
                    a.reserve(Edge::Bottom, mons[to].rc, DOCK, true).set_out
                }
                Approach::MakeBeforeBreak => {
                    let (newb, oldb) = if owner == 0 { (&mut b, &mut a) } else { (&mut a, &mut b) };
                    let s = newb.reserve(Edge::Bottom, mons[to].rc, DOCK, true).set_out;
                    oldb.remove();
                    owner ^= 1;
                    s
                }
                Approach::ZeroHeight => {
                    let (tob, fromb) = if to == 0 { (&mut a, &mut b) } else { (&mut b, &mut a) };
                    let s = tob.reserve(Edge::Bottom, mons[to].rc, DOCK, false).set_out;
                    fromb.reserve(Edge::Bottom, mons[from].rc, 0, false);
                    s
                }
            };
            let api = t.elapsed();
            pump_for(MS(450));
            let evs = drain_events();
            let cols = s.cols.clone();
            let states = s.stop();
            let nm = mons.len();
            let work_cols: Vec<usize> = (0..nm).collect();
            let own_cols: Vec<usize> = (nm..nm + own.len()).collect();
            let for_cols: Vec<usize> = (nm + own.len()..nm + tracked.len()).collect();
            let wspan = change_span(&states, &work_cols, origin);
            let last = states.last().unwrap();
            let want_to = expected_work(base[to], &[(Edge::Bottom, strip_to)]);
            let final_ok = last.1[from] == base[from] && last.1[to] == want_to;
            let own_follow = (0..own.len()).all(|k| last.1[nm + k] == last.1[k]);
            let r = MoveResult {
                api: api.as_secs_f64() * 1000.0,
                work_first: wspan.map(|s| s.0),
                work_last: wspan.map(|s| s.1),
                own_last: change_span(&states, &own_cols, origin).map(|s| s.1),
                foreign_last: change_span(&states, &for_cols, origin).map(|s| s.1),
                own_steps_max: own_cols.iter().map(|&c| transitions(&states, c, origin)).max().unwrap_or(0),
                foreign_steps_max: for_cols.iter().map(|&c| transitions(&states, c, origin)).max().unwrap_or(0),
                final_ok,
                own_follow,
            };
            println!(
                "  move {} {}->{}: calls {:.1} ms; work area +{}..+{} ms; own max windows settle +{} ms ({} steps max); other apps settle +{} ms ({} steps max); final work ok {}; own windows follow {}",
                i + 1, mons[from].name, mons[to].name, r.api,
                fmt_opt(r.work_first), fmt_opt(r.work_last), fmt_opt(r.own_last), r.own_steps_max,
                fmt_opt(r.foreign_last), r.foreign_steps_max, r.final_ok, r.own_follow
            );
            if i == 0 {
                println!("    timeline of move 1 (changes after the first call):");
                print_timeline(&cols, &states, origin, "      ");
                print_events(t, &evs, "    ");
            }
            res.push(r);
            pump_for(MS(150));
        }
        let wl: Vec<f64> = res.iter().filter_map(|r| r.work_last).collect();
        let ol: Vec<f64> = res.iter().filter_map(|r| r.own_last).collect();
        let fl: Vec<f64> = res.iter().filter_map(|r| r.foreign_last).collect();
        let api: Vec<f64> = res.iter().map(|r| r.api).collect();
        summary.push(Row {
            ap,
            api,
            work: wl,
            own: ol,
            apps: fl,
            own_steps: res.iter().map(|r| r.own_steps_max).max().unwrap_or(0),
            app_steps: res.iter().map(|r| r.foreign_steps_max).max().unwrap_or(0),
            clean: res.iter().filter(|r| r.final_ok && r.own_follow).count(),
        });
        drop(a);
        drop(b);
        pump_for(MS(700));
        println!("  after removing both bars: work areas equal baseline: {}", work_areas(mons) == base);
    }
    println!("\n##### summary ({n} moves per approach)");
    for r in &summary {
        let show = |v: &[f64]| stat(v).map(|s| s.to_string()).unwrap_or_else(|| "-".into());
        println!("{}", r.ap.name());
        println!("   API calls: {}", show(&r.api));
        println!("   work areas settle (last change): {}", show(&r.work));
        println!("   own maximised windows settle: {}", show(&r.own));
        println!("   other apps' maximised windows settle: {}", show(&r.apps));
        println!(
            "   max steps one maximised window took per move: own {}, other apps {}; moves fully clean: {}/{n}",
            r.own_steps, r.app_steps, r.clean
        );
    }
    println!("foreground unchanged by the probe: {}", foreground() == fg0);
    for (_, h) in &own {
        destroy(hwnd_of(*h));
    }
    pump_for(MS(600));
    clean_check(mons, &base);
}

fn fmt_opt(v: Option<f64>) -> String {
    v.map(|x| format!("{x:.1}")).unwrap_or_else(|| "-".into())
}

// ---------------------------------------------------------------- explorer restart

pub fn restart_explorer(mons: &[Monitor]) {
    let base = work_areas(mons);
    println!("taskbar auto-hide: {}", taskbar_autohide());
    println!("taskbars before: {:?}", taskbars().iter().map(|t| (t.class.clone(), t.pid)).collect::<Vec<_>>());
    let mut bars: Vec<(Bar, Edge, usize, i32)> = Vec::new();
    for (mi, m) in mons.iter().enumerate() {
        for (edge, size) in [(Edge::Top, TOP), (Edge::Bottom, DOCK)] {
            let mut b = Bar::new(&format!("mon{mi} {edge:?}"));
            b.reserve(edge, m.rc, size, true);
            bars.push((b, edge, mi, size));
        }
    }
    pump_for(MS(700));
    let reserved = work_areas(mons);
    println!("with our four bars:");
    print_work(mons, &reserved, "  ");
    drain_events();

    println!("\n-- killing explorer.exe (taskkill /f)");
    let s = Sampler::start(mons, &[]);
    pump_for(MS(30));
    let origin = s.now_ms();
    let t = Instant::now();
    let _ = Command::new("taskkill").args(["/f", "/im", "explorer.exe"]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    println!("taskkill returned after {}", ms(t.elapsed()));
    let mut started_manually = false;
    let mut created_at: Option<Duration> = None;
    loop {
        pump_for(MS(50));
        let evs = peek_events();
        if created_at.is_none() && evs.iter().any(|(_, s)| s.contains("TaskbarCreated")) {
            created_at = evs.iter().find(|(_, s)| s.contains("TaskbarCreated")).map(|(i, _)| i.saturating_duration_since(t));
        }
        if let Some(c) = created_at {
            if t.elapsed() > c + MS(3000) {
                break;
            }
        }
        if created_at.is_none() && !started_manually && t.elapsed() > MS(6000) {
            println!("no automatic restart after 6 s: starting explorer.exe");
            let _ = Command::new("explorer.exe").spawn();
            started_manually = true;
        }
        if t.elapsed() > Duration::from_secs(30) {
            println!("TIMEOUT waiting for the taskbar");
            break;
        }
    }
    let evs = drain_events();
    let cols = s.cols.clone();
    let states = s.stop();
    println!("explorer restarted manually: {started_manually}; TaskbarCreated after {}", created_at.map(ms).unwrap_or("never".into()));
    println!("work area timeline (changes after the kill):");
    print_timeline(&cols, &states, origin, "  ");
    print_events(t, &evs, "  ");
    println!("taskbars after: {:?}", taskbars().iter().map(|t| (t.class.clone(), t.pid, t.rect.to_string())).collect::<Vec<_>>());
    let now = work_areas(mons);
    println!("work areas after the restart, before we re-register anything:");
    print_work(mons, &now, "  ");
    println!("our strips still reserved: {}", now == reserved);
    println!("bar windows still exist: {}", bars.iter().all(|b| is_window(b.0.hwnd)));
    let post = taskbars();
    println!("auto-hide after restart: {}", taskbar_autohide());
    let _ = post;

    println!("\n-- re-registering");
    // First bar: SETPOS only (no ABM_NEW): does explorer accept a bar it forgot?
    {
        let (b, edge, mi, size) = &mut bars[0];
        let t = Instant::now();
        let p = b.reserve(*edge, mons[*mi].rc, *size, false);
        pump_for(MS(400));
        let w = work_areas(mons);
        println!("bar0 SETPOS without ABM_NEW: QUERYPOS -> {} ; SETPOS -> {} ; work {} reserved: {}",
            p.query_out, p.set_out, w[*mi], w[*mi] != now[*mi]);
        print_events(t, &drain_events(), "  ");
    }
    let t = Instant::now();
    for (b, edge, mi, size) in bars.iter_mut() {
        let p = b.reserve(*edge, mons[*mi].rc, *size, true);
        println!("  {} {edge:?}: ABM_NEW {:?}, strip {}", mons[*mi].name, p.new_ok, p.set_out);
    }
    pump_for(MS(600));
    let w = work_areas(mons);
    println!("after ABM_NEW + QUERYPOS + SETPOS on every bar ({}):", ms(t.elapsed()));
    print_work(mons, &w, "  ");
    println!("equals the pre-restart reservation: {}", w == reserved);
    print_events(t, &drain_events(), "  ");
    drop(bars);
    pump_for(MS(600));
    println!("taskbars at the end: {:?}", taskbars().iter().map(|t| (t.class.clone(), t.visible)).collect::<Vec<_>>());
    clean_check(mons, &base);
}
