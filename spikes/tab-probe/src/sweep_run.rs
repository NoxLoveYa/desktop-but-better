//! `sweep` mode: subscribe widely, re-read the active document's Name every few seconds as the ground truth for a real
//! tab change (polling is allowed in this spike only, as the reference), then correlate. Names are never printed:
//! only a length and a 4-character hash.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

use windows::Win32::{Foundation::HWND, UI::Accessibility::IUIAutomationElement};

use crate::docs::{client_rect, shown_document};
use crate::sweep::{self, Sweep};
use crate::uia::{cached_name, Ctx};
use crate::watch::stop_winevents;
use crate::win::{cpu_ms, own_cost, pids_named, top_windows};
use crate::{sweep_log, sweep_report};

/// Length and 4-char hash of a document name (the same title gives the same hash).
#[derive(Clone, PartialEq)]
pub struct Sig {
    pub(crate) len: usize,
    pub(crate) hash: u16,
}

impl Sig {
    pub(crate) fn of(name: &str) -> Sig {
        let mut h = std::hash::DefaultHasher::new();
        name.hash(&mut h);
        Sig {
            len: name.chars().count(),
            hash: h.finish() as u16,
        }
    }
}

impl fmt::Display for Sig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "len={} hash={:04x}", self.len, self.hash)
    }
}

/// One real tab change seen by the re-read. The change happened between the previous successful read (`t_prev`) and
/// this one (`t`), both in ms since the start.
pub struct Change {
    pub t_prev: f64,
    pub t: f64,
    pub before: Sig,
    pub after: Sig,
    /// The Document element was a different element from the one read before (UIA CompareElements).
    pub replaced: bool,
}

struct Poller<'a> {
    ctx: &'a Ctx,
    hwnd: HWND,
    root: &'a IUIAutomationElement,
    log: &'a Sweep,
    doc: Option<IUIAutomationElement>,
    sig: Option<Sig>,
    t_last: f64,
    changes: Vec<Change>,
    spent: Duration,
    reads: u32,
    missing: u32,
    replaced_total: u32,
}

impl<'a> Poller<'a> {
    fn new(ctx: &'a Ctx, hwnd: HWND, root: &'a IUIAutomationElement, log: &'a Sweep) -> Self {
        let mut p = Poller {
            ctx,
            hwnd,
            root,
            log,
            doc: None,
            sig: None,
            t_last: 0.0,
            changes: Vec::new(),
            spent: Duration::ZERO,
            reads: 0,
            missing: 0,
            replaced_total: 0,
        };
        p.poll();
        match &p.sig {
            Some(s) => println!("initial document name: {s}"),
            None => println!("initial document: none on screen"),
        }
        p
    }

    /// Find the shown tab's Document again (not offscreen, largest visible area: a held reference or `FindFirst` could
    /// give a hidden tab's document) and compare its name.
    fn poll(&mut self) {
        let t = Instant::now();
        let found = shown_document(self.ctx, self.root, &client_rect(self.hwnd));
        self.spent += t.elapsed();
        self.reads += 1;
        let now = self.log.now_ms();
        let Some(doc) = found else {
            self.missing += 1;
            return;
        };
        let sig = Sig::of(&cached_name(&doc));
        let replaced = self.doc.as_ref().is_some_and(|old| {
            // SAFETY: plain COM call on two live references; an error counts as "different".
            !unsafe { self.ctx.auto.CompareElements(old, &doc) }.is_ok_and(|b| b.as_bool())
        });
        self.replaced_total += replaced as u32;
        if let Some(before) = self.sig.take_if(|b| *b != sig) {
            println!(
                "[{:.1}s] document name changed: {before} -> {sig} (element replaced: {replaced})",
                now / 1000.0
            );
            let c = Change {
                t_prev: self.t_last,
                t: now,
                before,
                after: sig.clone(),
                replaced,
            };
            self.log.record_change(&c);
            self.changes.push(c);
        }
        self.doc = Some(doc);
        self.sig = Some(sig);
        self.t_last = now;
    }
}

/// `sweep <exe> <secs> [poll_s]`.
pub fn run(exe: &str, secs: u64, poll_s: u64) -> Result<(), String> {
    let top = top_windows(exe)
        .into_iter()
        .next()
        .ok_or_else(|| format!("{exe}: no visible top-level window"))?;
    let pids = pids_named(exe);
    println!(
        "{exe}: pid {} window class {}, {} processes (WinEvent hooks on all of them)",
        top.pid,
        top.class,
        pids.len()
    );
    let ctx = Ctx::new().map_err(|e| e.to_string())?;
    let file = match sweep_log::create(exe, top.pid) {
        Ok((f, path)) => {
            println!(
                "log (one flushed line per event; `tab-probe report <log>` rebuilds the report): {}",
                path.display()
            );
            Some(f)
        }
        Err(e) => {
            println!("no log file ({e}): a crash would lose the data");
            None
        }
    };
    let log = Sweep::new(top.pid, file);
    let root = ctx.root(top.hwnd).map_err(|e| e.to_string())?;
    let min = sweep::min_cache(&ctx).map_err(|e| e.to_string())?;
    let mut poller = Poller::new(&ctx, top.hwnd, &root, &log);
    for f in sweep::subscribe(&ctx, &root, &min, &log) {
        println!("subscription failed: {f}");
    }
    let hook = sweep::start_winevents(log.clone(), pids.clone());
    println!("-- sweep for {secs} s, document re-read every {poll_s} s: switch tabs now");
    let (c0, y0, t0) = (cpu_ms(&pids), own_cost(), Instant::now());
    let deadline = t0 + Duration::from_secs(secs);
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        std::thread::sleep(left.min(Duration::from_secs(poll_s.max(1))));
        poller.poll();
    }
    let (c1, y1, dur) = (cpu_ms(&pids), own_cost(), t0.elapsed());
    // SAFETY: removes the registrations made above.
    unsafe { ctx.auto.RemoveAllEventHandlers() }.map_err(|e| e.to_string())?;
    stop_winevents(hook);
    log.record_end(dur.as_secs_f64() * 1000.0);
    println!(
        "cost: {exe} CPU {} ms over {:.0} s; probe CPU {} ms, {} cycles (including the re-reads: {} lookups, {:.0} ms in them, {} without a Document, {} replaced elements)",
        c1 - c0,
        dur.as_secs_f64(),
        y1.0 - y0.0,
        y1.1 - y0.1,
        poller.reads,
        poller.spent.as_secs_f64() * 1000.0,
        poller.missing,
        poller.replaced_total
    );
    let evs = std::mem::take(&mut *log.evs.lock().unwrap());
    let focus_other = log.focus_other.load(std::sync::atomic::Ordering::Relaxed);
    sweep_report::print(
        evs,
        &poller.changes,
        dur.as_secs_f64() * 1000.0,
        top.pid,
        focus_other,
    );
    Ok(())
}
