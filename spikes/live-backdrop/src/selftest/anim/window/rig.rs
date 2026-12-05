//! The rig of the animation acceptance: a test window put under the mirror, one event recorded on the screen and in the mirror, compared and pooled.

use super::*;

impl Rig<'_> {
    pub(super) fn pixels(&self) -> (usize, usize) {
        (self.region.w as usize, self.region.h as usize)
    }

    /// The region as the screen shows it now.
    pub(super) fn grab(&self) -> Result<Vec<u8>, String> {
        // A new capture session per grab: Windows refuses one now and then (the monitor was busy), and
        // the next attempt works.
        let mut grab = None;
        let mut last = String::new();
        let mut mon = self.mon;
        for _ in 0..5 {
            match grab_monitor(mon, i64::MIN) {
                Ok(g) => {
                    grab = Some(g);
                    break;
                }
                Err(e) => {
                    last = e.to_string();
                    self.env.sleep(150);
                    // The handle may have gone stale (a display mode change makes a new one): look the
                    // monitor up again, at the same place, before the next attempt.
                    mon = crate::harness::os::monitor_at(self.mon.x, self.mon.y).unwrap_or(mon);
                }
            }
        }
        let mut grab = grab.ok_or(last)?;
        let mut bgra = grab
            .read(self.region.to_local(&self.mon), Vec::new())
            .ok_or("no pixels for the region")?;
        for px in bgra.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        Ok(bgra)
    }

    /// Where the client area of the test windows goes: wide, centred on the region, with its top
    /// half in a top bar's region (title bar and a few rows of client) or its bottom edge in a dock's.
    pub(super) fn client(&self) -> (i32, i32, u32, u32) {
        let (cw, ch) = self.env.args.anim.size.unwrap_or((480, 320));
        if let Some((x, y)) = self.env.args.anim.at {
            return (self.mon.x + x, self.mon.y + y, cw, ch);
        }
        let x = self.region.x + (self.region.w / 2) as i32 - (cw / 2) as i32;
        let on_top = self.region.y + (self.region.h / 2) as i32 <= self.mon.y + (self.mon.h / 2) as i32;
        let y = if on_top {
            // The window's top edge 9 px below the monitor's: its title bar fills the region's lower rows.
            self.mon.y + 40
        } else {
            // The window's bottom edge 40 px into the region.
            self.region.y + 40 - 8 - ch as i32
        };
        (x, y, cw, ch)
    }

    /// Animations started so far, by kind: opens, hides, closes, minimises, restores, maximises,
    /// restore-downs.
    pub(super) fn counts(&self) -> [u64; 7] {
        let s = &self.tracker.stats;
        [
            s.opens.load(Relaxed),
            s.hides.load(Relaxed),
            s.closes.load(Relaxed),
            s.minimizes.load(Relaxed),
            s.restores.load(Relaxed),
            s.maximizes.load(Relaxed),
            s.restore_downs.load(Relaxed),
        ]
    }

    /// `Err` when the foreground window is not the one the test last saw.
    pub(super) fn check_foreground(&self, when: &str) -> Result<(), String> {
        let now = unsafe { GetForegroundWindow() }.0 as isize;
        let before = self.foreground.replace(now);
        if now == before {
            return Ok(());
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd_from_value(now), Some(&mut pid)) };
        let ours = pid == std::process::id();
        Err(format!(
            "{}: the foreground window changed from 0x{before:X} to 0x{now:X} ({}) {when}",
            if ours { FOREGROUND_ABORT } else { FOREIGN_FOREGROUND },
            if ours { "a window of ours" } else { "another program's" },
        ))
    }

    /// Records what `call` does: baseline, arm both recorders, call, wait, collect.
    pub(super) fn record(
        &self,
        call: impl FnOnce() -> Result<CallTimes, String>,
    ) -> Result<Recorded, String> {
        self.check_foreground("before the step")?;
        let baseline = self.grab()?;
        let ring = &self.env.taps.ring;
        ring.start_with_capacity(RING_FRAMES);
        let counts = self.counts();
        // The probe's trace of earlier steps is not this event's; DWM's timing is read just before the call.
        let _ = self.tracker.probe.drain_trace();
        let clock = lock(&self.tracker.clock).clone();
        let clock_before = clock.as_deref().map_or((0, 0), landing::counters);
        let dwm = landing::dwm_snapshot();
        self.watcher.arm();
        let times = call()?;
        if std::env::var_os("LB_LOG_EVENTS").is_some() {
            println!("call at {:.2} ms", times.call as f64 / 10_000.0);
        }
        self.env.sleep(RECORD_MS);
        let started = self.counts().iter().sum::<u64>() - counts.iter().sum::<u64>();
        let screen = self
            .watcher
            .disarm()
            .into_iter()
            .map(|f| Timed { time: f.time, bgra: f.bgra })
            .collect();
        ring.stop();
        self.check_foreground("after the step")?;
        let mirror = ring.drain().into_iter().map(|(time, bgra)| Timed { time, bgra }).collect();
        let clock_after = clock.as_deref().map_or((0, 0), landing::counters);
        let landing = landing::EventLanding {
            records: self.tracker.probe.drain_trace(),
            estimate: self.tracker.stats.landing_estimate(),
            dwm,
            clock_ticks: clock_after.0 - clock_before.0,
            fallback_ticks: clock_after.1 - clock_before.1,
        };
        Ok(Recorded { call: times.call, started, baseline, after: self.grab()?, screen, mirror, landing })
    }

    /// One recorded event, compared and pooled.
    pub(super) fn pool(&self, rec: &Recorded, animated: bool, event: Event, run: usize, into: &mut Pooled) {
        let (w, h) = self.pixels();
        let period = self.env.period_100ns();
        // The window's opacity is read at the pixel it covers most of the time: against the picture
        // without it (before the call for an open, after it for a hide or a close).
        let backdrop = if matches!(event, Event::Open | Event::Restore) { &rec.baseline } else { &rec.after };
        let probe = (animated && fades(event))
            .then(|| choose_probe(&rec.screen, backdrop.clone(), w, h, CLIENT_COLOUR))
            .flatten();
        let analysis = std::time::Instant::now();
        let stats = compare(
            &rec.mirror, &rec.screen, &rec.baseline, w, h, period, self.sigma, rec.call, FROM_MS, TO_MS,
            probe.as_ref(),
        );
        if analysis.elapsed().as_secs_f64() > 5.0 {
            println!(
                "slow analysis: {} {} run {run}: {:.1} s for {} mirror frames and {} screen frames",
                event.name(),
                if animated { "animated" } else { "unanimated" },
                analysis.elapsed().as_secs_f64(),
                rec.mirror.len(),
                rec.screen.len()
            );
        }
        into.runs += 1;
        into.landing.add(&rec.landing);
        into.started += rec.started;
        into.per_run.push(stats.len());
        into.probes += usize::from(probe.is_some());
        if animated && fades(event) {
            let half = half_change_ms(&rec.screen, &rec.baseline, rec.call);
            if let (Some(phase), Some(half)) = (call_phase_ms(&rec.screen, rec.call, period), half) {
                into.phase_half.push((phase, half));
            }
        }
        if let (Some(m), Some(s)) = (rec.mirror.iter().find(|f| (f.time - rec.call) as f64 / 1e4 >= FROM_MS), rec.screen.first()) {
            into.start_frames.push((m.time - s.time) as f64 / period as f64);
        }
        for s in &stats {
            if into.worst.as_ref().is_none_or(|w| s.blur_max > w.max) {
                let state = crate::selftest::anim::compare::state_at(
                    &rec.screen,
                    &rec.baseline,
                    rec.mirror[s.index].time + i64::from(s.offset) * period + period / 8,
                );
                into.worst = Some(Worst {
                    max: s.blur_max,
                    run,
                    t_ms: s.t_ms,
                    mirror: rec.mirror[s.index].bgra.clone(),
                    screen: state.to_vec(),
                });
            }
        }
        into.frames.extend(stats.into_iter().map(|s| (run, s)));
    }

    /// A test window of `kind` put right under the mirror, above the backdrop, never shown yet.
    pub(super) fn window(&self, kind: WindowKind) -> Result<Actor, String> {
        let actor = Actor::start_options(kind, self.client(), CLIENT_COLOUR, self.passive)?;
        self.env.registry.register("anim", actor.hwnd());
        if let Some(o) = actor.owner() {
            self.env.registry.register("anim-owner", o);
        }
        actor.place_below(self.mirror);
        Ok(actor)
    }

    pub(super) fn release(&self, actor: &Actor) {
        self.env.registry.unregister(actor.hwnd());
        if let Some(o) = actor.owner() {
            self.env.registry.unregister(o);
        }
    }

    /// The window reached the mirror's list (z-order and region right), else a measurement proves nothing.
    pub(super) fn in_mirror(&self, hwnd: isize) -> bool {
        lock(&self.tracker.last_list).iter().any(|e| e.hwnd == hwnd)
    }

    /// The taskbar button a window minimises to, measured from a minimise of a test window: the scale
    /// anchor of the shrinking client box (`anim_compare::minimise_anchor`) over the frames that show the
    /// whole box. Stands in for the shell's answer (nothing in the product reads it yet): the tracker
    /// scales minimises and restores about it. `Err` when no frame shows a whole box. Also returns how
    /// many frames it was read from and their spread (px).
    pub(super) fn calibrate_button(&self) -> Result<Calibrated, String> {
        let actor = self.window(WindowKind::Framed)?;
        let client = self.client();
        let result = (|| {
            self.env.sleep(300);
            actor.exec(Action::Show)?;
            self.env.sleep(600);
            let rec = self.record(|| actor.exec(Action::Minimize))?;
            let (w, h) = self.pixels();
            let mut points: Vec<(f64, f64)> = rec
                .screen
                .iter()
                .filter_map(|f| {
                    minimise_anchor(&f.bgra, w, h, (self.region.x, self.region.y), client, CLIENT_COLOUR)
                })
                .map(|(_, x, y)| (x, y))
                .collect();
            if points.len() < 3 {
                return Err(format!("only {} frame(s) show the whole shrinking client box in the region", points.len()));
            }
            let median = |mut v: Vec<f64>| {
                v.sort_by(f64::total_cmp);
                (v[v.len() / 2], v[v.len() - 1] - v[0])
            };
            let n = points.len();
            let (x, sx) = median(points.iter().map(|p| p.0).collect());
            let (y, sy) = median(points.drain(..).map(|p| p.1).collect());
            Ok(((x as f32, y as f32), n, (sx, sy)))
        })();
        // Back to a restored window and away again: nothing of this run is left behind.
        self.env.sleep(600);
        actor.place_below(self.mirror);
        let _ = actor.exec(Action::Restore);
        self.env.sleep(600);
        self.release(&actor);
        drop(actor);
        self.env.sleep(400);
        self.check_foreground("after the calibration")?;
        result
    }

    /// One window through open, (hide, re-show,) close.
    pub(super) fn chain(
        &self,
        kind: WindowKind,
        run: usize,
        events: &[Event],
        pooled: &mut BTreeMap<Event, Pooled>,
    ) -> Result<(), String> {
        let animated = kind_is_animated(kind.name());
        let actor = self.window(kind)?;
        let result = (|| {
            let want = |e: Event| events.contains(&e);
            // One step of the chain: recorded and pooled when the test is about its event, else only done
            // (the windows go through minimise, restore, maximise and restore-down in this order, each
            // one the state the next needs).
            let step = |action: Action, event: Event, pooled: &mut BTreeMap<Event, Pooled>| -> Result<(), String> {
                if want(event) {
                    let rec = self.record(|| actor.exec(action))?;
                    self.pool(&rec, animated, event, run, pooled.entry(event).or_default());
                } else {
                    self.check_foreground("before an unrecorded step")?;
                    actor.exec(action)?;
                    // The tracker and DWM settle before the next step or the list check.
                    self.env.sleep(300);
                }
                self.check_foreground("after the step")?;
                Ok(())
            };
            self.env.sleep(300);
            self.check_foreground("before the chain")?;
            step(Action::Show, Event::Open, pooled)?;
            if !self.in_mirror(actor.hwnd()) {
                return Err(format!("{}: the window never reached the mirror's list (z-order or region)", kind.name()));
            }
            self.env.sleep(600);
            if want(Event::Hide) {
                step(Action::Hide, Event::Hide, pooled)?;
                self.env.sleep(500);
                // Shown again: DWM does not animate that, and neither must the mirror.
                actor.exec(Action::Show)?;
                self.env.sleep(600);
            }
            // An owned dialog has no taskbar button: DWM's minimise anchor for it was not measured.
            if (want(Event::Minimize) || want(Event::Restore)) && kind != WindowKind::Dialog {
                step(Action::Minimize, Event::Minimize, pooled)?;
                self.env.sleep(600);
                // A minimised window sits at the bottom of the z-order, under the stage: back under the mirror
                // while it is minimised (the restore keeps the window where it is).
                actor.place_below(self.mirror);
                step(Action::Restore, Event::Restore, pooled)?;
                self.env.sleep(600);
            }
            if want(Event::Maximize) || want(Event::RestoreDown) {
                step(Action::Maximize, Event::Maximize, pooled)?;
                self.env.sleep(600);
                step(Action::RestoreDown, Event::RestoreDown, pooled)?;
                self.env.sleep(600);
            }
            if want(Event::Close) {
                step(Action::Destroy, Event::Close, pooled)?;
                self.env.sleep(300);
            }
            Ok(())
        })();
        self.release(&actor);
        result
    }
}
