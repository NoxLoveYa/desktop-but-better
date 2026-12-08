//! `impl View`: a dock's construction, layout, cover check, frame and input region.

use std::collections::HashSet;

use dbb_config::{Dock, HoverEffect};
use dbb_glass::RectF;
use dbb_win::frame_clock::Frame as ClockFrame;

use super::shared::{label_changed, slide_end, Shared, SlideCheck};
use super::{anim_id, Clock, View, BOUNCE, PRESS, SCALE, SHIFT};
use crate::anim::{Anim, Animator, FrameLimit, Magnify};
use crate::appbar::Placed;
use crate::bar::window::BarWindow;
use crate::bar::{scale, Piece, Rect};
use crate::dock::items::{self, Slot};
use crate::dock::layout::{self, Frame, Pose};
use crate::dock::render::{self, Drawing};
use crate::dock::reorder::{self};
use crate::dock::{geometry, input, magnify, placement, window_rect, Geometry, FILM};
use crate::glass_window::GlassWindow;
use crate::monitors::MonitorDesc;

impl View {
    /// The view of `bar`, a new bar window: nothing of any old content is in it.
    pub(super) fn new(app_hwnd: isize, clock: Clock, animations: bool, bar: &BarWindow) -> Self {
        Self::blank(
            app_hwnd,
            clock,
            animations,
            bar.hwnd(),
            bar.hwnds()[1] as u32,
        )
    }

    /// [`View::new`] from the handles of the bar (a view that is not in a window is what the tests use).
    pub(super) fn blank(
        app_hwnd: isize,
        clock: Clock,
        animations: bool,
        bar: isize,
        input_hwnd: u32,
    ) -> Self {
        let mut animator = Animator::new(clock);
        if !animations || animator.clock().0.is_none() {
            animator.set_enabled(false);
        }
        Self {
            app_hwnd,
            animator,
            limit: FrameLimit::default(),
            settings: Dock::default(),
            accent: render::DEFAULT_ACCENT,
            slots: Vec::new(),
            kinds: Vec::new(),
            geom: None,
            dpi: 96,
            mon_dpi: 96,
            strip: None,
            bar,
            input_hwnd,
            state: input::State::default(),
            cursor_dx: 0.0,
            frame: Frame::default(),
            poses: Vec::new(),
            target_a: Vec::new(),
            scratch: Vec::new(),
            has_image: Vec::new(),
            images_stale: true,
            icon_px: 0,
            drawn: 0,
            bouncing: HashSet::new(),
            label: None,
            hover_bounds: None,
            effects: Vec::new(),
            drag: None,
            monitor: Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            slide_f: 0.0,
            slide: None,
            slide_changed: false,
            dev_label: None,
            ah: None,
            hide_f: 0.0,
            hide_cursor: None,
            trigger: None,
            trigger_over: false,
            menu_held: false,
            preview_hash: None,
            leave_at: None,
            fullscreen: false,
            start_here: false,
        }
    }

    // --- layout --------------------------------------------------------------------------------------------------

    /// Reserves the strip, sizes and places the window for the current items and settings, and draws. Replaces
    /// `placement::layout`; called on every relayout (settings, monitor, explorer). The settings and items are the
    /// shared ones (`DockUi::prepare`).
    ///
    /// Everything is laid out at the monitor's DPI times `dock.scale` (`bar::ui_dpi`).
    pub(super) fn layout(
        &mut self,
        sh: &mut Shared,
        bar: &mut BarWindow,
        monitor: &MonitorDesc,
    ) -> Placed {
        // A new label look: the shown label has the old size, so it goes and the next hover draws it again.
        if label_changed(&self.settings, &sh.settings) {
            self.label = None;
            render::clear_label(bar.glass());
        }
        if self.settings != sh.settings {
            self.settings = sh.settings.clone();
        }
        self.accent = sh.accent;
        // A slide goes on only in `follow` and while the layout is for the monitor it expects: another mode or
        // monitor (settings, unplugged) ends it where the dock stands.
        let cut = self.slide.as_ref().and_then(|s| {
            slide_end(
                sh.settings.monitor,
                s.phase,
                &s.from,
                &s.to.device,
                SlideCheck::Layout(&monitor.device),
            )
            .map(|why| (why, s.to.device.clone()))
        });
        if let Some((why, to)) = cut {
            self.cut_slide(sh, &to, why);
        }
        self.monitor = monitor.rect;
        self.mon_dpi = monitor.dpi;
        self.dpi = crate::bar::ui_dpi(monitor.dpi, self.settings.scale);
        self.sync_items(sh);
        self.update_geometry(monitor.rect.width());
        self.compute_frame();
        let Some(g) = self.geom else {
            return Placed::NotRegistered;
        };
        // The mode first: a dock that is hidden is placed below the edge from its first frame.
        self.sync_autohide(&sh.front);
        let (placed, strip) = placement::layout_with(
            bar,
            monitor,
            &self.settings,
            self.dpi,
            &g.metrics,
            self.glass_piece(),
            self.offset(),
        );
        self.strip = strip;
        if strip.is_some() {
            self.after_place(sh, bar);
            self.sync_trigger(&sh.monitors);
            // A drag the new items ended no longer holds the dock.
            self.sync_hold(bar);
            // The glass is somewhere else (another monitor, another size): what covers it may be another window.
            self.sync_cover(bar, &sh.front);
        }
        placed
    }

    // --- autohide (`dock.space = autohide`, docs/shell-design.md 4) -----------------------------------------------

    /// How far down the dock is: the slide between monitors or the hiding, whichever is further.
    pub(super) fn offset(&self) -> f32 {
        self.slide_f.max(self.hide_f)
    }

    /// The dock is hidden below the edge: it takes no input.
    pub(super) fn is_hidden(&self) -> bool {
        self.ah.is_some_and(|m| m.is_hidden())
    }

    /// The glass at rest (not slid, not magnified) in screen pixels; `None` before the dock is placed.
    pub(super) fn rest_glass(&self) -> Option<Rect> {
        let (strip, g) = (self.strip?, self.geom?);
        let (w, p) = (
            window_rect(strip, &g.metrics),
            crate::dock::piece(&g.metrics).rect,
        );
        Some(Rect {
            left: w.left + p.left,
            top: w.top + p.top,
            right: w.left + p.right,
            bottom: w.top + p.bottom,
        })
    }

    pub(super) fn update_geometry(&mut self, monitor_w: i32) {
        let room = (monitor_w - 2 * scale(FILM, self.dpi)).max(1) as f32;
        let g = geometry(&self.settings, self.dpi, &self.kinds, room);
        if self.geom.as_ref() != Some(&g) {
            // Another size, another effect or another item count: the hover targets are stale.
            self.target_a.clear();
        }
        self.geom = Some(g);
    }

    /// The glass of the current frame as the piece the bar window places.
    fn glass_piece(&self) -> Piece {
        let (g, radius) = (self.frame.glass, self.geom.map_or(0, |g| g.metrics.radius));
        Piece {
            rect: Rect {
                left: g.x as i32,
                top: g.y as i32,
                right: (g.x + g.w) as i32,
                bottom: (g.y + g.h) as i32,
            },
            radius,
        }
    }

    /// The window changed (items, size): place it again in the same strip. No reservation work.
    pub(super) fn replace(&mut self, sh: &mut Shared, bar: &mut BarWindow) {
        let Some(strip) = self.strip else { return };
        self.update_geometry(strip.width());
        self.compute_frame();
        let Some(g) = self.geom else { return };
        let at = placement::slid(
            window_rect(strip, &g.metrics),
            self.monitor.bottom,
            self.offset(),
        );
        bar.glass().set_clip(placement::clip(at, self.monitor));
        if let Err(e) = bar.place(at, &[self.glass_piece()]) {
            log::warn!("dock: {e}");
        }
        self.after_place(sh, bar);
        // The glass has another width: so has the trigger, and what covers it may be another window.
        self.sync_trigger(&sh.monitors);
        self.sync_cover(bar, &sh.front);
    }

    /// After the window is placed: its sprite bounds, icons, content, input region.
    fn after_place(&mut self, sh: &mut Shared, bar: &mut BarWindow) {
        let Some(g) = self.geom else { return };
        let m = g.metrics;
        let glass = bar.glass();
        glass.set_glass_bounds(
            0,
            Some(RectF {
                x: ((m.window_w - g.bound_w) / 2) as f32,
                y: m.head as f32,
                w: g.bound_w as f32,
                h: m.glass_h as f32,
            }),
        );
        self.refresh_content(sh, bar);
    }

    /// Icons, hover aims, the frame and the input region for the current items.
    pub(super) fn refresh_content(&mut self, sh: &mut Shared, bar: &mut BarWindow) {
        self.ensure_images(sh, bar.glass());
        crate::trace::step("dock icons");
        self.retarget();
        if let (Some(i), None) = (self.dev_label, &self.label) {
            // `--show-label` counts the icons without the Start tile, so the same number names the same app with the button on or off.
            let start_tile = usize::from(
                self.slots
                    .first()
                    .and_then(Slot::item)
                    .is_some_and(|it| it.start),
            );
            self.set_hover(bar.glass(), Some(i + start_tile));
        }
        crate::trace::step("dock layout");
        self.render(bar.glass());
        crate::trace::step("dock render");
        self.update_input(bar);
        crate::trace::step("dock input");
    }

    // --- frame ---------------------------------------------------------------------------------------------------

    /// The frame for the animated values now.
    fn compute_frame(&mut self) {
        let Some(g) = self.geom else { return };
        let lead = items::lead(&self.slots);
        // The hover effect shows as much as the dock is up: one value (the slide's) drives both (docs/visual-design.md 4).
        let strength = magnify::reveal_strength(self.hide_f);
        self.poses.clear();
        for (i, slot) in self.slots.iter().enumerate() {
            self.poses.push(match slot {
                Slot::Divider => Pose::REST,
                Slot::Item(it) => {
                    let h = it.hash();
                    let value = |kind, rest| self.animator.value(anim_id(h, kind)).unwrap_or(rest);
                    let a = magnify::eased(value(SCALE, 1.0), strength);
                    let mut pose = magnify::pose(g.effect, a, g.params.lift);
                    pose.visual *= value(PRESS, 1.0);
                    pose.lift += value(BOUNCE, 0.0) * g.params.bounce();
                    pose.dx = value(SHIFT, 0.0);
                    if let Some(d) = self.drag.as_ref().filter(|d| d.item + lead == i) {
                        pose.dx = d.dx;
                        pose.lift += reorder::lift(self.dpi);
                    }
                    pose
                }
            });
        }
        layout::frame_into(
            &mut self.frame,
            &g.params,
            &self.kinds,
            &self.poses,
            g.metrics.window_w as f32 / 2.0,
            g.metrics.head as f32,
        );
    }

    /// Computes the frame, sets the model of `glass` and draws it (one present when something changed).
    ///
    /// A hidden dock (`dock.space = autohide`) is not on the screen: nothing is drawn; the reveal draws once
    /// ([`View::apply_out`]).
    pub(super) fn render(&mut self, glass: &mut GlassWindow) {
        if self.is_hidden() {
            return;
        }
        self.compute_frame();
        let Some(g) = self.geom else { return };
        let (scheme, paint) = (glass.look().scheme, glass.look().paint);
        render::draw(
            glass,
            &Drawing {
                frame: &self.frame,
                slots: &self.slots,
                params: &g.params,
                radius: g.metrics.radius as f32,
                has_image: &self.has_image,
                scheme,
                accent: render::indicator_accent(&self.settings, self.accent, paint),
                previous: self.drawn,
                raised: self
                    .drag
                    .as_ref()
                    .map(|d| d.item + items::lead(&self.slots)),
            },
        );
        self.drawn = self.slots.len();
        if let Some(l) = &self.label {
            if let (Some(rect), Some(Slot::Item(item))) =
                (self.frame.rects.get(l.slot), self.slots.get(l.slot))
            {
                let look = render::label_look(&self.settings, self.dpi);
                let origin = render::label_origin(
                    *rect,
                    l.size,
                    &look,
                    g.metrics.window_w as f32,
                    g.metrics.margin as f32,
                );
                render::set_label(glass, &item.name, &look, origin, l.size, scheme);
            }
        }
        glass.draw();
    }

    /// One frame of the clock (the clock was acknowledged by `DockUi`): advance the animations and draw. A dock with a
    /// frame-rate limit (`motion.fps_ratio`, [`View::limit`]) draws on some ticks only; the tick that ends the run always
    /// draws (the clock parks with it).
    pub(super) fn on_frame(
        &mut self,
        sh: &mut Shared,
        bar: &mut BarWindow,
        monitors: &[MonitorDesc],
        frame: ClockFrame,
    ) {
        let sliding = self.is_sliding();
        let running = self.animator.on_frame(frame.target);
        if !self.limit.should_draw(frame.target, frame.period, running) {
            // Not drawn, but the animation is on: the refraction keeps deferring its backdrop frames to the next draw
            // (below 20 fps the grace period would otherwise run out between two draws and they would present alone).
            bar.glass().set_animating(true);
            return;
        }\n        self.step_slide(sh, bar, monitors);
        self.step_hide(bar);
        // The window moved under a cursor that may be still: the hover follows it, in the same turn as the slide.
        if sliding {
            self.sync_cursor(sh, bar, None);
        }
        // A refraction frame that arrives while the dock animates rides on this tick's present (and the next ones).
        bar.glass().set_animating(running || self.slide.is_some());
        self.render(bar.glass());
        if !running && !self.state.inside {
            // Everything is at rest: forget the values (they equal the defaults).
            for it in self.slots.iter().filter_map(Slot::item) {
                self.animator.cancel(anim_id(it.hash(), SCALE));
                self.animator.cancel(anim_id(it.hash(), PRESS));
                if self.drag.is_none() {
                    self.animator.cancel(anim_id(it.hash(), SHIFT));
                }
            }
        }
    }

    /// `UISettings.AnimationsEnabled`. Off: running animations end where they were going.
    pub(super) fn set_animations(
        &mut self,
        sh: &mut Shared,
        bar: &mut BarWindow,
        monitors: &[MonitorDesc],
        on: bool,
    ) {
        if self.animator.set_enabled(on) {
            // A running slide is finished: its phases run through now (no frame will come for them).
            if self.slide.is_some() {
                self.step_slide(sh, bar, monitors);
            }
            self.step_hide(bar);
            self.render(bar.glass());
        }
    }

    // --- hover, input region -------------------------------------------------------------------------------------

    /// Sets the aim of every icon from the cursor and the effect, and the region that takes input.
    pub(super) fn retarget(&mut self) {
        let Some(g) = self.geom else { return };
        let n = self.slots.len();
        self.target_a.clear();
        self.target_a.resize(n, 1.0);
        // Magnification pauses during a drag: every icon settles to its rest size.
        if self.state.inside && self.drag.is_none() {
            match g.effect {
                HoverEffect::Magnify => {
                    let mg = Magnify::with_spread(
                        g.scale,
                        g.params.icon + g.params.gap,
                        g.params.spread,
                    );
                    magnify::target_scales(
                        &g.params,
                        &self.kinds,
                        &mg,
                        self.cursor_dx,
                        &mut self.scratch,
                    );
                    self.target_a.copy_from_slice(&self.scratch);
                }
                effect => {
                    for i in 0..n {
                        self.target_a[i] =
                            magnify::target(effect, self.state.hover == Some(i), 1.0);
                    }
                }
            }
        }
        if g.effect != HoverEffect::None {
            for (slot, a) in self.slots.iter().zip(&self.target_a) {
                if let Slot::Item(it) = slot {
                    let id = anim_id(it.hash(), SCALE);
                    // Nothing hovered and nothing to settle: no value to keep.
                    if self.state.inside || self.animator.value(id).is_some() {
                        self.animator.start(id, Anim::follow(*a));
                    }
                }
            }
        }
        self.hover_bounds = self.state.inside.then(|| self.target_bounds(&g));
    }

    /// The input rectangle for the aimed state: the glass and every icon where they are headed.
    fn target_bounds(&self, g: &Geometry) -> (i32, i32, i32, i32) {
        let lead = items::lead(&self.slots);
        let poses: Vec<Pose> = self
            .slots
            .iter()
            .zip(&self.target_a)
            .enumerate()
            .map(|(i, (s, a))| match s {
                Slot::Item(_) => {
                    let mut pose = magnify::pose(g.effect, *a, g.params.lift);
                    // The dragged icon is lifted and slides: the input region has to hold it.
                    if let Some(d) = self.drag.as_ref().filter(|d| d.item + lead == i) {
                        pose.dx = d.dx;
                        pose.lift += reorder::lift(self.dpi);
                        pose.visual *= reorder::DRAG_SCALE;
                    }
                    pose
                }
                Slot::Divider => Pose::REST,
            })
            .collect();
        let mut f = Frame::default();
        layout::frame_into(
            &mut f,
            &g.params,
            &self.kinds,
            &poses,
            g.metrics.window_w as f32 / 2.0,
            g.metrics.head as f32,
        );
        layout::hover_bounds(&f)
    }

    /// The glass at rest while the cursor is elsewhere; the glass and the raised icons while it is on the dock; and the rows
    /// of the window under them (the strip: [`View::hover_holds`]). Cut to what shows on the monitor, as the visible window
    /// is (`View::apply_slide`): a dock that slides down takes no mouse of the monitor below.
    pub(super) fn update_input(&mut self, bar: &mut BarWindow) {
        let Some(g) = self.geom else { return };
        let piece = crate::dock::piece(&g.metrics);
        let mut spans = match self.hover_bounds {
            _ if self.is_hidden() => Vec::new(),
            Some(b) => vec![b],
            None => crate::bar::input_spans(&[piece]),
        };
        if !self.is_hidden() && self.strip_in_input() {
            let p = piece.rect;
            let base = self
                .hover_bounds
                .unwrap_or((p.left, p.top, p.right, p.bottom));
            spans.extend(Self::strip_span(base, bar.glass().rect().height()));
        }
        let clip = placement::clip(bar.glass().rect(), self.monitor);
        let spans = placement::clip_spans(spans, clip);
        if let Err(e) = bar.glass().set_input(&spans) {
            log::warn!("dock input region: {e}");
        }
    }
}
