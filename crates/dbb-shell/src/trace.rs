//! `DBB_TRACE=1`: once a second, how many wake-ups of each kind the UI had (docs/qa/m1-results.md, idle CPU).
//!
//! Sources are counted where they enter the process: window messages of the app window by id, timers by id, WinEvent
//! callbacks by event, shell hook codes, messages of the bars' windows, loop wake-ups by kind, presents, raw mouse
//! input. A background thread prints the difference every second together with the CPU time the process used (so the
//! UI thread itself is not woken by the trace). Without the variable every call is one relaxed atomic load.
//!
//! Also under `DBB_TRACE`: the steps of the start-up with their times ([`mark`], [`timed`]) and the memory breakdown of
//! `memtrace` (docs/qa/memory-startup.md).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

static ENABLED: AtomicBool = AtomicBool::new(false);
static COUNTS: Mutex<BTreeMap<(&'static str, u32), u64>> = Mutex::new(BTreeMap::new());
/// When `init` ran (just after the single-instance check): the zero of the startup marks.
static START: OnceLock<Instant> = OnceLock::new();

/// Whether tracing is on.
#[inline]
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Counts one occurrence of `id` in the group `kind` (`"msg"`, `"timer"`, `"winevent"`, ...).
#[inline]
pub fn count(kind: &'static str, id: u32) {
    if enabled() {
        if let Ok(mut m) = COUNTS.lock() {
            *m.entry((kind, id)).or_insert(0) += 1;
        }
    }
}

/// Logs `what` with the time since the start, when tracing is on (the steps of the startup).
pub fn mark(what: &str) {
    if enabled() {
        let ms = START
            .get()
            .map_or(0.0, |s| s.elapsed().as_secs_f64() * 1000.0);
        log::info!("trace +{ms:.0} ms: {what}");
    }
}

/// Runs `f` and, when tracing is on, logs how long it took and when it started.
pub fn timed<T>(what: &str, f: impl FnOnce() -> T) -> T {
    if !enabled() {
        return f();
    }
    let started = Instant::now();
    let at = START
        .get()
        .map_or(0.0, |s| s.elapsed().as_secs_f64() * 1000.0);
    let out = f();
    log::info!(
        "trace +{at:.0} ms: {what} took {:.1} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );
    out
}

// --- step timings of one handler ---------------------------------------------------------------------------------------

/// A handler that runs this long gets its steps in the log ([`end_steps`]); a faster one logs nothing.
const SLOW_STEPS: Duration = Duration::from_millis(100);
/// Most distinct step names of one handler (more are folded into the last one).
const MAX_STEPS: usize = 24;

/// The time of one handler, split by the steps that [`step`] named.
struct Steps {
    started: Instant,
    last: Instant,
    steps: Vec<(&'static str, Duration)>,
}

impl Steps {
    fn new(now: Instant) -> Self {
        Self {
            started: now,
            last: now,
            steps: Vec::with_capacity(MAX_STEPS),
        }
    }

    /// The time since the previous step (or the start) belongs to `name`; the same name adds up.
    fn step(&mut self, name: &'static str, now: Instant) {
        let took = now.saturating_duration_since(self.last);
        self.last = now;
        if let Some((_, total)) = self.steps.iter_mut().find(|(n, _)| *n == name) {
            *total += took;
        } else if self.steps.len() < MAX_STEPS {
            self.steps.push((name, took));
        } else if let Some((_, total)) = self.steps.last_mut() {
            *total += took;
        }
    }

    /// `name 12.3 ms, other 0.4 ms`, the longest first.
    fn describe(&self) -> String {
        let mut sorted: Vec<&(&'static str, Duration)> = self.steps.iter().collect();
        sorted.sort_by_key(|s| std::cmp::Reverse(s.1));
        sorted
            .iter()
            .map(|(n, d)| format!("{n} {:.1} ms", d.as_secs_f64() * 1000.0))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

thread_local! {
    static STEPS: std::cell::RefCell<Option<Steps>> = const { std::cell::RefCell::new(None) };
}

/// Starts the step timings of a handler on this thread.
pub fn begin_steps() {
    STEPS.with(|s| *s.borrow_mut() = Some(Steps::new(Instant::now())));
}

/// The time since the previous step belongs to `name`. Call it after the work it names. Nothing happens outside
/// [`begin_steps`] and [`end_steps`]. This reads the clock once, so it is not gated on `DBB_TRACE`: the steps of a
/// handler that turned out slow are the only way to name the cause afterwards.
pub fn step(name: &'static str) {
    STEPS.with(|s| {
        if let Ok(mut s) = s.try_borrow_mut() {
            if let Some(steps) = s.as_mut() {
                steps.step(name, Instant::now());
            }
        }
    });
}

/// Ends the timings: when the handler took [`SLOW_STEPS`] or more, one warning lists the steps, longest first.
pub fn end_steps(what: impl FnOnce() -> String) {
    let Some(steps) = STEPS.with(|s| s.borrow_mut().take()) else {
        return;
    };
    let total = steps.started.elapsed();
    if total >= SLOW_STEPS {
        log::warn!(
            "{} took {} ms: {}",
            what(),
            total.as_millis(),
            steps.describe()
        );
    }
}

/// A name for [`timed`] that is only made when tracing is on: an empty string (no allocation) otherwise. For callers
/// whose `f` borrows what the name reads; the others use [`timed_with`].
pub fn label(what: impl FnOnce() -> String) -> String {
    if enabled() {
        what()
    } else {
        String::new()
    }
}

/// [`timed`] with a name that is only made when tracing is on (no `format!` in the normal run).
pub fn timed_with<T>(what: impl FnOnce() -> String, f: impl FnOnce() -> T) -> T {
    if !enabled() {
        return f();
    }
    timed(&what(), f)
}

/// Turns tracing on when `DBB_TRACE` is set, and starts the thread that prints the counts every second.
pub fn init() {
    let _ = START.set(Instant::now());
    if std::env::var_os("DBB_TRACE").is_none() {
        return;
    }
    ENABLED.store(true, Ordering::Relaxed);
    let started = std::thread::Builder::new()
        .name("dbb-trace".into())
        .spawn(|| {
            let mut last_cpu = cpu_ms();
            let first_cpu = last_cpu;
            let mut total: BTreeMap<(&'static str, u32), u64> = BTreeMap::new();
            let mut seconds = 0u32;
            let mut last_raw = 0u64;
            let mut last_hook: BTreeMap<u32, u64> = BTreeMap::new();
            loop {
                std::thread::sleep(Duration::from_secs(1));
                seconds += 1;
                let mut snapshot = COUNTS
                    .lock()
                    .map(|mut m| std::mem::take(&mut *m))
                    .unwrap_or_default();
                let raw = dbb_win::cursor_monitor::WM_INPUT_COUNT.load(Ordering::Relaxed);
                if raw != last_raw {
                    snapshot.insert(("raw-input", 0), raw - last_raw);
                    last_raw = raw;
                }
                // The WinEvent hook threads live in dbb-win: their callbacks by event (the fullscreen watcher's own hooks and
                // the one shared hub thread of the mirrors). The hub takes each callback once for all the mirrors, so a total
                // here no longer grows with the number of sources (it did, x N, when every tracker had hooks of its own); the
                // `fs-hook` name is kept for the trace's readers. A tracker's own count is `EventStats` (events that reached
                // it), not these.
                for (event, n) in dbb_win::backdrop::win_events::callback_counts() {
                    let seen = last_hook.entry(event).or_insert(0);
                    if n != *seen {
                        snapshot.insert(("fs-hook", event), n - *seen);
                        *seen = n;
                    }
                }
                let cpu = cpu_ms();
                let line = snapshot
                    .iter()
                    .map(|((k, id), n)| format!("{k}:{id:#x}={n}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                log::info!(
                    "trace t={seconds}s cpu={}ms (total {}ms) {line}",
                    cpu - last_cpu,
                    cpu - first_cpu
                );
                last_cpu = cpu;
                for (key, n) in snapshot {
                    *total.entry(key).or_insert(0) += n;
                }
                if seconds.is_multiple_of(10) {
                    let sums = total
                        .iter()
                        .map(|((k, id), n)| format!("{k}:{id:#x}={n}"))
                        .collect::<Vec<_>>()
                        .join(" ");
                    log::info!("trace total after {seconds}s: {sums}");
                }
                // The memory breakdown: early, once more when it should be flat, then every ten minutes, and on demand
                // (the file `dbb-trace-mem` in the temp folder; `Remove-Item` is the reply).
                let on_demand =
                    std::fs::remove_file(std::env::temp_dir().join("dbb-trace-mem")).is_ok();
                if on_demand || seconds == 4 || seconds == 20 || seconds.is_multiple_of(600) {
                    crate::memtrace::report(&format!("t={seconds}s"));
                }
            }
        });
    if let Err(e) = started {
        log::warn!("DBB_TRACE: cannot start the trace thread: {e}");
    }
}

/// User plus kernel CPU time of the process in milliseconds.
fn cpu_ms() -> u64 {
    use windows::Win32::{
        Foundation::FILETIME,
        System::Threading::{GetCurrentProcess, GetProcessTimes},
    };
    let (mut c, mut e, mut k, mut u) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: the pseudo handle of this process and four live locals.
    if unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) }.is_err() {
        return 0;
    }
    let ticks =
        |f: FILETIME| (u64::from(f.dwHighDateTime) << 32 | u64::from(f.dwLowDateTime)) / 10_000;
    ticks(k) + ticks(u)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_add_up_by_name_and_list_the_longest_first() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut s = Steps::new(t0);
        s.step("a", at(10));
        s.step("b", at(310));
        s.step("a", at(330));
        assert_eq!(s.steps.len(), 2);
        assert_eq!(s.describe(), "b 300.0 ms, a 30.0 ms");
    }

    #[test]
    fn too_many_names_are_folded_into_the_last() {
        let t0 = Instant::now();
        let names: [&'static str; MAX_STEPS + 1] =
            std::array::from_fn(|i| Box::leak(format!("s{i}").into_boxed_str()) as &'static str);
        let mut s = Steps::new(t0);
        for (i, n) in names.iter().enumerate() {
            s.step(n, t0 + Duration::from_millis(i as u64 + 1));
        }
        assert_eq!(s.steps.len(), MAX_STEPS);
        assert_eq!(s.steps[MAX_STEPS - 1].1, Duration::from_millis(2));
    }

    #[test]
    fn a_step_outside_a_handler_is_ignored_and_a_fast_handler_logs_nothing() {
        step("nothing");
        end_steps(|| panic!("no handler is being timed"));
        begin_steps();
        step("quick");
        // Under the limit: the name is never built.
        end_steps(|| panic!("a fast handler is not named"));
        assert!(STEPS.with(|s| s.borrow().is_none()));
    }
}
