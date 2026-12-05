//! The measuring session of --test anim-measure: the thumbnail of a test window, the analysis of a run and the chain of events performed on one window.

use super::*;

/// One DWM thumbnail of a test window in the host window; unregistered on drop.
pub(super) struct Thumb {
    pub(super) handle: isize,
}

impl Thumb {
    /// The whole window rectangle `win` of the source (in window coordinates, 0, 0 to its size:
    /// the way the mirror lays thumbnails out), drawn 1:1 at (`HOST_PAD`, `HOST_PAD`) of the host,
    /// which is a borderless popup, so those are its client coordinates.
    pub(super) fn register(host: isize, source: isize, win: Rect) -> Result<Self, String> {
        let handle =
            unsafe { DwmRegisterThumbnail(hwnd_from_value(host), hwnd_from_value(source)) }
                .map_err(|e| format!("DwmRegisterThumbnail: {e}"))?;
        let this = Self { handle };
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION
                | DWM_TNP_RECTSOURCE
                | DWM_TNP_OPACITY
                | DWM_TNP_VISIBLE,
            rcDestination: RECT {
                left: HOST_PAD,
                top: HOST_PAD,
                right: HOST_PAD + win.width(),
                bottom: HOST_PAD + win.height(),
            },
            rcSource: RECT {
                left: 0,
                top: 0,
                right: win.width(),
                bottom: win.height(),
            },
            opacity: 255,
            fVisible: true.into(),
            fSourceClientAreaOnly: false.into(),
        };
        unsafe { DwmUpdateThumbnailProperties(handle, &props) }
            .map_err(|e| format!("DwmUpdateThumbnailProperties: {e}"))?;
        Ok(this)
    }

    pub(super) fn set_visible(&self, visible: bool) {
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_VISIBLE,
            fVisible: visible.into(),
            ..Default::default()
        };
        let _ = unsafe { DwmUpdateThumbnailProperties(self.handle, &props) };
    }
}

impl Drop for Thumb {
    fn drop(&mut self) {
        let _ = unsafe { DwmUnregisterThumbnail(self.handle) };
    }
}

pub(super) fn disable_transitions(hwnd: isize) {
    let on = windows::core::BOOL(1);
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd_from_value(hwnd),
            DWMWA_TRANSITIONS_FORCEDISABLED,
            &on as *const _ as *const c_void,
            std::mem::size_of::<windows::core::BOOL>() as u32,
        )
    };
}

/// Turns the raw lines of the frames of a run into points, times in ms after `call`. The boxes are measured in
/// monitor-local pixels; the points hold screen pixels (`origin` is the monitor's top-left corner), like the
/// rectangles the run is compared with.
pub(super) fn analyse(
    frames: &[LineFrame],
    plan: &ProbePlan,
    call: i64,
    thumbs: bool,
    origin: (i32, i32),
) -> Vec<Point> {
    frames
        .iter()
        .map(|f| {
            let raw = RawLines::new(plan, &f.data);
            Point {
                t_ms: (f.time - call) as f64 / 10_000.0,
                win: measure_group(&raw, 0).map(|b| b.to_screen(origin)),
                thumb: if thumbs { measure_group(&raw, 1).map(|b| b.to_screen(origin)) } else { None },
            }
        })
        .filter(|p| p.t_ms > -25.0)
        .collect()
}

/// Drops a frame whose capture time equals the one before it (the pool hands the same compositor
/// frame twice now and then).
pub(super) fn without_repeats(frames: Vec<LineFrame>) -> Vec<LineFrame> {
    let mut out: Vec<LineFrame> = Vec::with_capacity(frames.len());
    for f in frames {
        if out.last().is_none_or(|l| l.time != f.time) {
            out.push(f);
        }
    }
    out
}

/// The window rectangle and the visible frame of a window (`None` where Windows has none).
pub(super) fn window_geometry(hwnd: isize) -> (Option<Rect>, Option<Rect>) {
    (window_rect(hwnd), frame_bounds(hwnd))
}

pub(super) struct Session<'a> {
    pub(super) env: &'a TestEnv,
    pub(super) geo: Geometry,
    pub(super) host: Stage,
    pub(super) _backdrop: Stage,
    pub(super) watcher: LineWatcher,
    pub(super) hook: HookRecorder,
    /// Where minimised windows flew in the runs so far (the taskbar button), for the fine grid.
    pub(super) target: Cell<Option<(i32, i32)>>,
}

impl Session<'_> {
    /// One event on a window: arm, call, record, take the lines, analyse.
    pub(super) fn measure(
        &self,
        actor: &Actor,
        thumb: &Thumb,
        spec: &Spec,
        run: usize,
    ) -> Result<RunTrace, String> {
        let hwnd = actor.hwnd();
        let before = client_rect_on_screen(hwnd);
        let geometry_before = window_geometry(hwnd);
        thumb.set_visible(spec.thumbs);
        let plan = Arc::new(plan_for(
            spec.plan,
            &self.geo,
            spec.thumbs,
            self.target.get(),
        ));
        // A thumbnail property change shows within a frame or two; the screen is still, so no frame comes.
        self.env.sleep(40);
        self.hook.watch(hwnd);
        let cursor = cursor_pos();
        self.watcher.arm(plan.clone());
        let times = actor.exec(spec.action)?;
        self.env.sleep(spec.after_ms);
        let frames = without_repeats(self.watcher.disarm());
        let events = self.hook.events();
        let after = client_rect_on_screen(hwnd);
        let geometry_after = window_geometry(hwnd);
        let hook = first_of(&events, times.call, announcing_codes(spec.event));
        let (window, frame) = if matches!(spec.event, Event::Open | Event::Reshow | Event::Restore)
        {
            geometry_after
        } else {
            geometry_before
        };
        Ok(RunTrace {
            run,
            hook_ms: hook.map(|h| h.0),
            hook_kind: hook.map(|h| h.1),
            call_ms: (times.returned - times.call) as f64 / 10_000.0,
            before,
            after,
            recorded_ms: spec.after_ms as f64,
            points: analyse(
                &frames,
                &plan,
                times.call,
                spec.thumbs,
                (self.geo.monitor.x, self.geo.monitor.y),
            ),
            thumbs: spec.thumbs,
            window,
            frame,
            cursor,
        })
    }

    /// Where the test window's client area shows in its thumbnail (screen pixels): the thumbnail is
    /// the window rectangle drawn 1:1 at the host's padding.
    pub(super) fn thumb_client_rect(&self, actor: &Actor) -> Option<Rect> {
        let (win, client) = (
            window_rect(actor.hwnd())?,
            client_rect_on_screen(actor.hwnd())?,
        );
        let (dx, dy) = (
            self.geo.host.x + HOST_PAD - win.left,
            self.geo.host.y + HOST_PAD - win.top,
        );
        Some(Rect {
            left: client.left + dx,
            top: client.top + dy,
            right: client.right + dx,
            bottom: client.bottom + dy,
        })
    }

    /// The window at rest, measured the same way (a fresh capture session's first frame): the
    /// control that the pipeline reports the rectangle it was given and full opacity.
    pub(super) fn static_control(&self, actor: &Actor, rep: &mut Report) {
        let plan = plan_for(PlanKind::InPlace, &self.geo, true, None);
        let mut probe = LineProbe::default();
        let data = grab_monitor(self.env.monitor, i64::MIN)
            .ok()
            .and_then(|mut g| g.read_lines(&mut probe, &plan));
        let Some(data) = data else {
            return rep.check(
                &format!("control ({}): static grab", actor.kind.name()),
                false,
                "no grab",
            );
        };
        let raw = RawLines::new(&plan, &data);
        let mon = self.geo.monitor;
        let want = |r: Rect| {
            [
                r.left - mon.x,
                r.top - mon.y,
                r.right - mon.x,
                r.bottom - mon.y,
            ]
        };
        let thumb_rect = self.thumb_client_rect(actor).unwrap_or(self.geo.rest);
        for (group, name, rect) in [
            (0u8, "window", self.geo.rest),
            (1u8, "thumbnail", thumb_rect),
        ] {
            let label = format!("control ({}): static {name} measured", actor.kind.name());
            let Some(m) = measure_group(&raw, group) else {
                rep.check(&label, false, "not found");
                continue;
            };
            let w = want(rect);
            let got = [m.left, m.right, m.top, m.bottom];
            let off = [
                got[0] - w[0] as f32,
                got[1] - w[2] as f32,
                got[2] - w[1] as f32,
                got[3] - w[3] as f32,
            ];
            let worst = off.iter().fold(0.0f32, |a, b| a.max(b.abs()));
            rep.check(
                &label,
                worst <= 0.6 && m.opacity >= 0.97,
                format!("edges off by L {:+.2} R {:+.2} T {:+.2} B {:+.2} px, opacity {:.3}, {} rows {} columns", off[0], off[1], off[2], off[3], m.opacity, m.rows, m.cols),
            );
        }
    }

    /// One window through the chain.
    pub(super) fn run_chain(
        &self,
        kind: WindowKind,
        run: usize,
        events: &[Event],
        control: bool,
        rep: &mut Report,
        out: &mut BTreeMap<Event, Vec<RunTrace>>,
    ) -> Result<(), String> {
        let rest = self.geo.rest;
        let actor = Actor::start(
            kind,
            (
                rest.left,
                rest.top,
                rest.width() as u32,
                rest.height() as u32,
            ),
        )?;
        self.env.registry.register("anim", actor.hwnd());
        if let Some(o) = actor.owner() {
            self.env.registry.register("anim-owner", o);
        }
        let result = (|| {
            let win = window_rect(actor.hwnd()).ok_or("no window rectangle")?;
            let thumb = Thumb::register(self.host.hwnd(), actor.hwnd(), win)?;
            self.env.sleep(150);
            for spec in Event::ALL.map(spec).iter().take(chain_length(events)) {
                let wanted = events.contains(&spec.event);
                // The state the step needs: a minimised window to restore, a window with a client
                // area (not minimised) for everything else.
                let state_ok = match spec.event {
                    Event::Restore => unsafe { IsIconic(hwnd_from_value(actor.hwnd())) }.as_bool(),
                    _ => client_rect_on_screen(actor.hwnd()).is_some(),
                };
                if !state_ok {
                    return Err(format!(
                        "{}: the window is not in the state {} needs",
                        kind.name(),
                        spec.event.name()
                    ));
                }
                if wanted {
                    let trace = self.measure(&actor, &thumb, spec, run)?;
                    if spec.event == Event::Minimize {
                        if let Some(p) = anchor_of(Event::Minimize, &trace) {
                            self.target
                                .set(Some((p.0.round() as i32, p.1.round() as i32)));
                        }
                    }
                    out.entry(spec.event).or_default().push(trace);
                } else {
                    // A step that only brings the window to the state the next one needs.
                    actor.exec(spec.action)?;
                    self.env.sleep(spec.after_ms.min(700));
                }
                self.env.sleep(spec.settle_ms);
                if control && spec.event == Event::Open {
                    self.static_control(&actor, rep);
                }
            }
            Ok(())
        })();
        self.env.registry.unregister(actor.hwnd());
        if let Some(o) = actor.owner() {
            self.env.registry.unregister(o);
        }
        result
    }
}

/// How many steps of `Event::ALL` the chain runs for the requested events: every step up to the
/// last requested one, because each leaves the window in the state the next one needs (a step that
/// is not requested runs unmeasured).
pub(super) fn chain_length(wanted: &[Event]) -> usize {
    Event::ALL
        .iter()
        .rposition(|e| wanted.contains(e))
        .map_or(0, |i| i + 1)
}

/// The first time (ms, 0 to 600 in steps of 0.25) a curve crosses `level`; the value at 0 ms is the
/// side it starts on.
pub(super) fn crossing_of(value: impl Fn(f64) -> f64, level: f64) -> Option<f64> {
    let start_below = value(0.0) < level;
    (1..=2400)
        .map(|i| f64::from(i) * 0.25)
        .find(|&t| (value(t) < level) != start_below)
}

/// Holds the curves stored in `anim_curves` against this run: the time at which the run's fitted curve
/// crosses the stored curve's half-way level should be the time at which the stored curve does (within
/// 6 ms: the start of one run varies by a frame or two), and the thumbnail of a closed window should go
/// blank when the stored one did (within 15 ms). A Windows build or a setting that changes the
/// animations shows up here as a failed check.
pub(super) fn compare_with_stored(rep: &mut Report, s: &Summary) {
    let stored = curves_for(s.event);
    for (name, curve) in [
        ("opacity", stored.opacity),
        ("scale", stored.scale),
        ("right", stored.morph),
    ] {
        let Some(curve) = curve else {
            continue;
        };
        let Some(fit) = s
            .signals
            .iter()
            .find(|f| f.name == name)
            .and_then(|f| f.fit)
        else {
            continue;
        };
        // Both as progress from 0 to 1 (a morph is in pixels in the run and 0 to 1 in the store).
        let easing = Easing::new(fit.curve.bezier);
        let (from, to) = (f64::from(curve.from), f64::from(curve.to));
        let stored_t = crossing_of(
            |t| (f64::from(curve.value_at(t as f32)) - from) / (to - from),
            0.5,
        );
        let run_t = crossing_of(
            |t| (fit.curve.value_at(&easing, t) - fit.curve.from) / (fit.curve.to - fit.curve.from),
            0.5,
        );
        let (Some(stored_t), Some(run_t)) = (stored_t, run_t) else {
            continue;
        };
        rep.check(
            &format!("stored curve {} {name} matches this run", s.event.name()),
            (stored_t - run_t).abs() <= 6.0,
            format!("half-way at {run_t:.1} ms in this run, {stored_t:.1} ms in the stored curve (which ends at {:.1} ms)", curve.end_ms()),
        );
    } // The delay from the call to the WinEvent, the anchor of the scale and the minimised window's
      // vanishing, held against the stored values.
    debug_assert_eq!(stored.event, s.event);
    if let Some(hook) = s.hook {
        rep.check(
            &format!(
                "stored call-to-WinEvent delay of {} matches this run",
                s.event.name()
            ),
            (f64::from(stored.call_to_hook_ms) - hook.mean).abs() <= 3.0,
            format!(
                "stored {:.1} ms, measured {:.1} ms (+-{:.1})",
                stored.call_to_hook_ms, hook.mean, hook.sd
            ),
        );
    }
    if let Anchor::WindowCentre { dx, dy } = stored.anchor {
        let offsets: Vec<(f64, f64)> = s
            .anchors
            .iter()
            .filter_map(|a| {
                a.window_centre
                    .map(|c| (a.anchor.0 - c.0, a.anchor.1 - c.1))
            })
            .collect();
        if !offsets.is_empty() {
            let n = offsets.len() as f64;
            let (mx, my) = (
                offsets.iter().map(|o| o.0).sum::<f64>() / n,
                offsets.iter().map(|o| o.1).sum::<f64>() / n,
            );
            rep.check(
                &format!("stored scale anchor of {} matches this run", s.event.name()),
                (f64::from(dx) - mx).abs() <= 3.0 && (f64::from(dy) - my).abs() <= 3.0,
                format!("stored ({dx:.1}, {dy:.1}), measured ({mx:.1}, {my:.1}) px from the window rectangle's centre"),
            );
        }
    }
    if let (Some(vanish), Some(opacity)) = (
        stored.vanishes_ms,
        s.signals
            .iter()
            .find(|f| f.name == "opacity")
            .and_then(|f| f.t50),
    ) {
        rep.check(
            &format!(
                "stored vanishing time of {} matches this run",
                s.event.name()
            ),
            (f64::from(vanish) - opacity.mean).abs() <= 5.0,
            format!("stored {vanish:.1} ms, measured {:.1} ms", opacity.mean),
        );
    }
    if let (Some(blank), Some(life)) = (stored.thumbnail_blank_ms, s.thumb_life) {
        rep.check(
            &format!(
                "stored thumbnail life of {} matches this run",
                s.event.name()
            ),
            (f64::from(blank) - life.mean).abs() <= 15.0,
            format!("stored {blank:.1} ms, measured {:.1} ms", life.mean),
        );
    }
}

pub(super) fn backdrop_is_flat(env: &TestEnv, area: Region) -> Result<usize, String> {
    let mut grab = grab_monitor(env.monitor, i64::MIN).map_err(|e| e.to_string())?;
    let rect = LocalRect {
        x: area.x - env.monitor.x,
        y: area.y - env.monitor.y,
        w: area.w,
        h: area.h,
    };
    let bgra = grab
        .read(rect, Vec::new())
        .ok_or("no pixels for the stage area")?;
    Ok(bgra
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] != 255 || p[1] != 255 || p[2] != 255)
        .count())
}
