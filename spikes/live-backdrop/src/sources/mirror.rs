//! The library's thumbnail mirror as the harness runs it: a thin wrapper that hands the tests
//! what they need from it (its window for the A1 check and for `WM_SETTINGCHANGE`, its tracker's
//! counters for the animation test) and prints what the old harness printed, and the translation of
//! the command line into [`MirrorOptions`].

use std::sync::{Arc, Mutex};

use dbb_win::backdrop::{
    anim::{curves::Event, settings::{AnimOptions, KindSwitches}, Kind},
    tracker::TrackerShared,
    windows_set::class_name,
    BackdropError, BackdropFrame, BackdropSource, Lead, MirrorOptions, Region, SourceContext,
    SourceCounters, ThumbnailMirror, WindowFilter,
};
use windows::Win32::{
    System::Threading::GetCurrentProcessId,
    UI::WindowsAndMessaging::GetWindowThreadProcessId,
};

use crate::{
    cli::{Args, MirrorArgs, TestKind},
    harness::shared::lock,
};

/// What the tests read from the running mirror (empty while it is not started).
#[derive(Default)]
pub struct MirrorHandles {
    window: Mutex<Option<isize>>,
    tracker: Mutex<Option<Arc<TrackerShared>>>,
}

impl MirrorHandles {
    /// The mirror window (`HWND` as an integer).
    pub fn window(&self) -> Option<isize> {
        *lock(&self.window)
    }

    /// The tracker's shared state: counters, window list, the animation clock.
    pub fn tracker(&self) -> Option<Arc<TrackerShared>> {
        lock(&self.tracker).clone()
    }
}

/// [`ThumbnailMirror`] with the harness's handles and log lines.
pub struct MirrorSource {
    inner: ThumbnailMirror,
    handles: Arc<MirrorHandles>,
}

impl MirrorSource {
    pub fn new(handles: Arc<MirrorHandles>) -> Self {
        Self {
            inner: ThumbnailMirror::new(),
            handles,
        }
    }

    fn describe_start(&self, ctx: &SourceContext) {
        let Some(shared) = self.inner.tracker() else {
            return;
        };
        let a = &ctx.options.anim;
        println!(
            "mirror hwnd 0x{:X}; window animations: {} (settings: {}), kinds {}, ticks at most {} per second, lead {}",
            self.inner.window().unwrap_or(0),
            if a.active() { "played" } else { "off" },
            dbb_win::backdrop::anim::settings::AnimationSettings::read().describe(),
            kinds_text(&a.kinds),
            if a.fps_cap == 0 { "one per compositor frame".to_string() } else { a.fps_cap.to_string() },
            lead_text(a.lead)
        );
        if let Some(e) = lock(&shared.clock_error).as_ref() {
            println!("animation clock not started, no window animations: {e}");
        }
        let list = lock(&shared.last_list).clone();
        println!("thumbnail mirror: {} windows behind the region (bottom to top):", list.len());
        for e in &list {
            println!(
                "    0x{:X} {:<28} ({},{})-({},{})",
                e.hwnd,
                class_name(e.hwnd),
                e.rect.left,
                e.rect.top,
                e.rect.right,
                e.rect.bottom
            );
        }
    }

    fn describe_stop(&self) {
        use std::sync::atomic::Ordering::Relaxed;
        let Some(shared) = self.inner.tracker() else {
            return;
        };
        let s = &shared.stats;
        let events = self.inner.event_stats();
        println!(
            "thumbnail tracker: {} rebuilds ({} thumbnails registered), {} moves applied, {} moves ignored, {} ms in the handler; WinEvent callbacks {} of which {} for top-level windows",
            s.rebuilds.load(Relaxed),
            s.registered.load(Relaxed),
            s.moves.load(Relaxed),
            s.ignored_moves.load(Relaxed),
            s.busy_ns.load(Relaxed) / 1_000_000,
            events.as_ref().map_or(0, |e| e.callbacks.load(Relaxed)),
            events.as_ref().map_or(0, |e| e.delivered.load(Relaxed)),
        );
        println!(
            "window animations: {} opens, {} hides, {} closes, {} minimizes, {} restores, {} maximizes, {} restore-downs played; {} ticks handled in {} ms; {} thumbnails registered at the end",
            s.opens.load(Relaxed),
            s.hides.load(Relaxed),
            s.closes.load(Relaxed),
            s.minimizes.load(Relaxed),
            s.restores.load(Relaxed),
            s.maximizes.load(Relaxed),
            s.restore_downs.load(Relaxed),
            s.ticks.load(Relaxed),
            s.tick_ns.load(Relaxed) / 1_000_000,
            s.thumbs.load(Relaxed),
        );
        println!(
            "landing probe: armed {} times, {} samples taken, {} rejected as out of range, estimate {}",
            s.probe_arms.load(Relaxed),
            s.landing_samples.load(Relaxed),
            s.landing_rejected.load(Relaxed),
            s.landing_estimate().map_or("none".to_string(), |e| format!("{:.2} ms", e as f64 / 1e4)),
        );
        if let Some(ring) = self.inner.ring_stats() {
            println!(
                "GPU ring: {} frames written, {} unread frames replaced by a newer one, {} dropped (no free slot), {} failed (fence call)",
                ring.written, ring.replaced, ring.dropped, ring.failed
            );
        }
    }
}

/// The lead for the log lines: `1.5 frame(s) (fixed)` or the measured rule.
pub fn lead_text(lead: Lead) -> String {
    match lead {
        Lead::Fixed { frames } => format!("{frames} frame(s) (fixed)"),
        Lead::Measured { offset_ms, seed_frames } => format!(
            "measured (landing estimate {offset_ms:+} ms; {seed_frames} frame(s) until the first animation has given an estimate)"
        ),
    }
}

fn kinds_text(k: &KindSwitches) -> String {
    let all = [
        Kind::Open,
        Kind::Hide,
        Kind::Close,
        Kind::Minimize,
        Kind::Restore,
        Kind::Maximize,
        Kind::RestoreDown,
    ];
    let on: Vec<&str> = all.iter().filter(|&&x| k.allows(x)).map(|x| x.event().name()).collect();
    if on.is_empty() { "none".into() } else { on.join(",") }
}

impl BackdropSource for MirrorSource {
    fn name(&self) -> &'static str {
        self.inner.name()
    }

    fn start(&mut self, ctx: &SourceContext, region: Region) -> Result<(), BackdropError> {
        self.inner.start(ctx, region)?;
        *lock(&self.handles.window) = self.inner.window();
        *lock(&self.handles.tracker) = self.inner.tracker();
        self.describe_start(ctx);
        Ok(())
    }

    fn region(&self) -> Region {
        self.inner.region()
    }

    fn set_region(&mut self, region: Region) -> Result<(), BackdropError> {
        self.inner.set_region(region)
    }

    fn take(&mut self) -> Option<BackdropFrame> {
        // The mirror's jobs (the session after a resume or a new size) are adopted here, like the shell does at its wake-up.
        if let Some(Err(e)) = self.inner.poll_start() {
            eprintln!("mirror: a capture job failed: {e}");
        }
        self.inner.take()
    }

    fn recycle(&mut self, bgra: Vec<u8>) {
        self.inner.recycle(bgra);
    }

    fn counters(&self) -> Arc<SourceCounters> {
        self.inner.counters()
    }

    fn glass_raised(&mut self) {
        self.inner.glass_raised();
    }

    fn suspend(&mut self) {
        self.inner.suspend();
    }

    fn resume(&mut self) -> Result<(), BackdropError> {
        self.inner.resume()
    }

    fn stop(&mut self) {
        self.describe_stop();
        self.inner.stop();
        *lock(&self.handles.window) = None;
    }
}

/// True when the window belongs to this process.
fn is_ours(h: isize) -> bool {
    let mut pid = 0u32;
    // SAFETY: `pid` is a live local; a stale handle leaves it 0.
    unsafe { GetWindowThreadProcessId(crate::harness::os::hwnd_from_value(h), Some(&mut pid)) };
    // SAFETY: no preconditions.
    pid == unsafe { GetCurrentProcessId() }
}

/// The window filter of `--thumb-only` and `--thumb-skip`, `None` when neither is given.
fn window_filter(args: &MirrorArgs) -> Option<WindowFilter> {
    if args.only.is_none() && args.skip.is_empty() {
        return None;
    }
    let (only, skip) = (args.only.clone(), args.skip.clone());
    Some(Arc::new(move |h| {
        let class = class_name(h);
        let wanted = only.as_ref().is_none_or(|list| {
            (list.iter().any(|c| c == "ours") && is_ours(h)) || list.contains(&class)
        });
        wanted && !skip.contains(&class)
    }))
}

/// The kinds that play for `args`: `--anim-play` or the library's default, plus (for `--test
/// anim-window`) the kinds of the events the test measures.
fn kinds_for(args: &Args) -> KindSwitches {
    let mut kinds = match &args.mirror.play {
        Some(list) => list
            .iter()
            .filter_map(|e| kind_of(*e))
            .fold(KindSwitches::none(), |k, kind| k.with(kind, true)),
        None => KindSwitches::default(),
    };
    if args.test == Some(TestKind::AnimWindow) {
        for name in args.anim.events.iter().flatten() {
            if let Some(kind) = Event::parse(name).and_then(kind_of) {
                kinds = kinds.with(kind, true);
            }
        }
    }
    kinds
}

fn kind_of(event: Event) -> Option<Kind> {
    Some(match event {
        Event::Open => Kind::Open,
        Event::Hide => Kind::Hide,
        Event::Close => Kind::Close,
        Event::Minimize => Kind::Minimize,
        Event::Restore => Kind::Restore,
        Event::Maximize => Kind::Maximize,
        Event::RestoreDown => Kind::RestoreDown,
        Event::Reshow => return None,
    })
}

/// The options the harness gives the mirror.
pub fn options(args: &Args) -> MirrorOptions {
    MirrorOptions {
        shadows: args.mirror.shadows,
        occlusion_cull: args.mirror.occlude,
        window_filter: window_filter(&args.mirror),
        anim: AnimOptions {
            enabled: args.mirror.anim,
            kinds: kinds_for(args),
            fps_cap: args.effective_fps_cap(),
            lead: args.mirror.lead(),
        },
        pixel_gate: args.mirror.pixel_gate,
        ..MirrorOptions::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli;

    fn args(line: &str) -> Args {
        let v: Vec<String> = line.split_whitespace().map(String::from).collect();
        cli::parse(&v).unwrap().unwrap()
    }

    #[test]
    fn the_defaults_are_the_librarys_and_the_cap_is_the_glass_cap() {
        let o = options(&args("--source mirror-thumbs"));
        assert!(o.shadows && o.occlusion_cull && o.window_filter.is_none() && o.anim.enabled);
        assert_eq!(o.anim.kinds, KindSwitches::default());
        assert_eq!(o.anim.fps_cap, 60);
        // The latency tests run uncapped.
        assert_eq!(options(&args("--test drag")).anim.fps_cap, 0);
        // The lead is the product's unless asked for.
        assert_eq!(o.anim.lead, dbb_win::backdrop::anim::settings::DEFAULT_LEAD);
        assert_eq!(options(&args("--anim-lead -1")).anim.lead, Lead::Fixed { frames: -1.0 });
        assert!(matches!(options(&args("--anim-lead measured")).anim.lead, Lead::Measured { .. }));
    }

    #[test]
    fn the_lead_reads_in_the_log() {
        assert_eq!(lead_text(Lead::Fixed { frames: 1.5 }), "1.5 frame(s) (fixed)");
        assert!(lead_text(Lead::Measured { offset_ms: -9.0, seed_frames: -1.0 }).starts_with("measured"));
    }

    #[test]
    fn the_switches_reach_the_options() {
        let o = options(&args("--anim off --shadows off --occlude off --anim-play maximize"));
        assert!(!o.shadows && !o.occlusion_cull && !o.anim.enabled);
        assert_eq!(o.anim.kinds, KindSwitches::none().with(Kind::Maximize, true));
    }

    #[test]
    fn the_animation_test_turns_on_the_kinds_it_measures() {
        let o = options(&args("--test anim-window --anim-events open,minimize,restore"));
        assert!(o.anim.kinds.minimize && o.anim.kinds.restore && o.anim.kinds.open);
        // With every kind switched off, the test still turns on exactly the kinds it measures.
        let o = options(&args(
            "--anim-play none --test anim-window --anim-events open,minimize,restore",
        ));
        assert!(o.anim.kinds.minimize && o.anim.kinds.restore && o.anim.kinds.open);
        assert!(!o.anim.kinds.maximize);
        // Without a test the events of the measurement do not switch anything on.
        let o = options(&args("--anim-events minimize"));
        assert_eq!(o.anim.kinds, KindSwitches::default());
    }

    #[test]
    fn a_window_filter_exists_only_when_asked_for() {
        assert!(window_filter(&MirrorArgs::default()).is_none());
        let skip = MirrorArgs { skip: vec!["Progman".into()], ..MirrorArgs::default() };
        assert!(window_filter(&skip).is_some());
    }
}
