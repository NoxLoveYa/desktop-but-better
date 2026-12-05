//! The dock's state and handlers (docs/shell-design.md 6.1): ties the app model, the icon cache, the animator, the
//! input rules and the `GlassWindow` together. [`DockUi`] is owned by `app.rs`, which routes the `wm::*` messages to
//! [`DockUi::on_message`] and calls [`DockUi::layout`] where it used to call `placement::layout`.
//!
//! # Frames
//!
//! Mouse moves and model changes only set **numbers**: per icon a target value (a spring in the [`Animator`]), a press
//! tween, a bounce. The animator holds the frame clock while any of them runs; each frame message calls
//! [`DockUi::on_frame`], which advances the animations, lays the frame out from their values ([`layout::frame_into`]),
//! sets the glass and the quads and calls `GlassWindow::draw`: sprite and overlay change in the same turn (S1a-2). The
//! sprite stays at the widest size (`set_glass_bounds`) and only its clip follows. Text and icons are prepared before
//! the tick: the label is rasterised when the hover changes, an icon when its image arrives. With
//! `AnimationsEnabled` off, or no clock, the animator jumps to the end values and the handlers draw at once.

use std::collections::HashSet;
use std::sync::Mutex;

use dbb_config::{Dock, HoverEffect};
use dbb_glass::{Alpha, RectF};
use dbb_win::frame_clock::{FrameClock, FrameClockOptions};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::{
        Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT, VK_ESCAPE},
        WindowsAndMessaging::{KillTimer, PostMessageW, SetTimer},
    },
};

use super::items::{self, Item, Slot};
use super::layout::{self, Frame, Kind, Pose};
use super::menus::{self, Anchor, Request};
use super::render::{self, Drawing, LABEL_SLOT};
use super::reorder::{self, Strip};
use super::{geometry, input, magnify, placement, window_rect, wm, Geometry, FILM};
use crate::actions::reorder_app;
use crate::anim::{Anim, AnimId, Animator, ClockControl, Curve, Magnify, PRESS_DURATION, REORDER_DURATION};
use crate::appbar::Placed;
use crate::apps::icons::{IconCache, Notify};
use crate::apps::launch::{self, AppWindow};
use crate::apps::{AppId, AppInfo, Delta, Model, Tracker};
use crate::bar::window::BarWindow;
use crate::bar::{scale, Piece, Rect};
use crate::glass_window::{self, GlassWindow};
use crate::monitors::MonitorDesc;

/// The animated values of one icon, in the low two bits of its [`AnimId`].
const SCALE: u64 = 0;
const PRESS: u64 = 1;
const BOUNCE: u64 = 2;
/// The sideways offset of a pinned icon from its place while icons are reordered (px).
const SHIFT: u64 = 3;
/// The slide between monitors (W13): 0 at rest, 1 when the window is just below the monitor's bottom edge.
const SLIDE: AnimId = AnimId(0x534C_4944_455F_5731);

fn anim_id(hash: u64, kind: u64) -> AnimId {
    AnimId((hash & !3) | kind)
}

/// The frame clock, or nothing when it could not be made (the animator is then off: values jump).
struct Clock(Option<FrameClock>);

impl ClockControl for Clock {
    fn acquire(&self) {
        if let Some(c) = &self.0 {
            c.acquire();
        }
    }
    fn release(&self) {
        if let Some(c) = &self.0 {
            c.release();
        }
    }
    fn ack(&self) {
        if let Some(c) = &self.0 {
            c.ack();
        }
    }
}

/// The hovered icon's label.
struct Label {
    slot: usize,
    size: [f32; 2],
}

/// The label's look or its on/off switch differs between two settings.
fn label_changed(a: &Dock, b: &Dock) -> bool {
    (a.label, a.label_weight, a.label_px, a.label_shadow, a.label_style, a.label_offset_px)
        != (b.label, b.label_weight, b.label_px, b.label_shadow, b.label_style, b.label_offset_px)
}

/// A pinned icon being dragged to another place (`reorder`).
struct Drag {
    /// Its slot.
    item: usize,
    /// The place it would drop at now.
    to: usize,
    /// How far it is from its place, from the cursor.
    dx: f32,
    /// The offsets the other pinned icons slide to for `to` (one per pinned slot).
    targets: Vec<f32>,
    /// Keys of the pinned items when the drag began: the drop reorders `dock.pinned` only while it still gives these.
    keys: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlidePhase {
    /// Down off the monitor the dock is on.
    Out,
    /// Up onto the monitor it moved to.
    In,
}

/// The dock's move to another monitor (docs/visual-design.md 6): slide down off the old one, move the reservation and
/// the window to the new one below its edge, slide up. A frame message at a time (`step_slide`).
struct Slide {
    phase: SlidePhase,
    /// The device the dock was on.
    from: String,
    to: MonitorDesc,
}

/// Launches that succeeded and wait for the UI thread to tell the tracker.
static LAUNCHED: Mutex<Vec<AppId>> = Mutex::new(Vec::new());

fn take_launched() -> Vec<AppId> {
    std::mem::take(&mut *LAUNCHED.lock().unwrap_or_else(|e| e.into_inner()))
}

/// The closure for `launch::run`: runs on the launch thread, posts [`wm::LAUNCHED`] after a success.
fn launch_done(id: Option<AppId>, app: isize) -> impl FnOnce(Result<(), String>) + Send + 'static {
    move |result| match result {
        Ok(()) => {
            if let Some(id) = id {
                LAUNCHED.lock().unwrap_or_else(|e| e.into_inner()).push(id);
                // SAFETY: a plain call; a window that is gone makes it fail, which is fine.
                let _ = unsafe { PostMessageW(Some(HWND(app as *mut _)), wm::LAUNCHED, WPARAM(0), LPARAM(0)) };
            }
        }
        Err(e) => log::warn!("launch failed: {e}"),
    }
}

/// The pixel size icons are asked for: the largest an icon gets drawn, so a magnified icon stays sharp.
pub fn icon_request_px(g: &Geometry) -> u32 {
    let top = match g.effect {
        HoverEffect::Magnify => g.scale,
        HoverEffect::Grow => 1.0 + layout::GROW,
        _ => 1.0,
    };
    ((g.params.icon * top).ceil() as u32).clamp(16, 256)
}

pub struct DockUi {
    app_hwnd: isize,
    animator: Animator<Clock>,
    icons: IconCache,
    settings: Dock,
    /// The running apps, from the model.
    apps: Vec<AppInfo>,
    slots: Vec<Slot>,
    kinds: Vec<Kind>,
    geom: Option<Geometry>,
    dpi: u32,
    /// The strip the window sits in (monitor width, `strip_thickness` tall), once placed.
    strip: Option<Rect>,
    /// The bar window the content was set up for; a new one starts from scratch.
    bar: isize,
    input_hwnd: u32,
    state: input::State,
    /// Cursor x relative to the centre of the glass.
    cursor_dx: f32,
    frame: Frame,
    poses: Vec<Pose>,
    /// The animated value each slot aims at (see `magnify`).
    target_a: Vec<f32>,
    scratch: Vec<f32>,
    has_image: Vec<bool>,
    /// Images in the window may belong to other slots now: clear them and set again.
    images_stale: bool,
    icon_px: u32,
    /// How many slots the last frame drew.
    drawn: usize,
    bouncing: HashSet<u64>,
    label: Option<Label>,
    /// While the cursor is on the dock: where input is taken (window pixels).
    hover_bounds: Option<(i32, i32, i32, i32)>,
    effects: Vec<input::Effect>,
    /// A pinned icon is being dragged.
    drag: Option<Drag>,
    /// The rectangle of the monitor the dock is on (its slide ends at the bottom edge).
    monitor: Rect,
    /// Where the window is on its way off the monitor (see `placement::slid`); 0 at rest.
    slide_f: f32,
    slide: Option<Slide>,
}

impl DockUi {
    /// `app_hwnd`: the app window that receives the dock's messages.
    pub fn new(app_hwnd: isize) -> Self {
        let clock = match FrameClock::new(HWND(app_hwnd as *mut _), wm::FRAME, FrameClockOptions::default()) {
            Ok(c) => Some(c),
            Err(e) => {
                log::warn!("dock frame clock: {e}; the dock animates without frames (values jump)");
                None
            }
        };
        let mut animator = Animator::new(Clock(clock));
        if animator.clock().0.is_none() {
            animator.set_enabled(false);
        }
        glass_window::set_input_message(wm::INPUT);
        Self {
            app_hwnd,
            animator,
            icons: IconCache::new(Notify { hwnd: app_hwnd, msg: wm::ICONS }),
            settings: Dock::default(),
            apps: Vec::new(),
            slots: Vec::new(),
            kinds: Vec::new(),
            geom: None,
            dpi: 96,
            strip: None,
            bar: 0,
            input_hwnd: 0,
            state: input::State::default(),
            cursor_dx: 0.0,
            frame: Frame::default(),
            poses: Vec::new(),
            target_a: Vec::new(),
            scratch: Vec::new(),
            has_image: Vec::new(),
            images_stale: false,
            icon_px: 0,
            drawn: 0,
            bouncing: HashSet::new(),
            label: None,
            hover_bounds: None,
            effects: Vec::new(),
            drag: None,
            monitor: Rect { left: 0, top: 0, right: 0, bottom: 0 },
            slide_f: 0.0,
            slide: None,
        }
    }

    // --- layout --------------------------------------------------------------------------------------------------

    /// Reserves the strip, sizes and places the window for the current items and settings, and draws. Replaces
    /// `placement::layout`; called on every relayout (settings, monitor, explorer).
    ///
    /// Everything is laid out at the monitor's DPI times `ui_scale` (`bar::ui_dpi`).
    pub fn layout(&mut self, bar: &mut BarWindow, monitor: &MonitorDesc, settings: &Dock, ui_scale: f32, model: Option<&Model>) -> Placed {
        // A new label look: the shown label has the old size, so it goes and the next hover draws it again.
        if label_changed(&self.settings, settings) {
            self.label = None;
            render::clear_label(bar.glass());
        }
        self.settings = settings.clone();
        if let Some(m) = model {
            self.apps = m.apps();
        }
        if bar.hwnd() != self.bar {
            self.bind(bar);
        }
        // A slide goes on only while the layout is for the monitor it expects: another one (settings, unplugged)
        // ends it where the dock stands.
        let expected = self.slide.as_ref().map(|s| if s.phase == SlidePhase::Out { s.from.as_str() } else { s.to.device.as_str() });
        if expected.is_some_and(|d| d != monitor.device) {
            self.end_slide();
        }
        self.monitor = monitor.rect;
        self.dpi = crate::bar::ui_dpi(monitor.dpi, ui_scale);
        self.rebuild_items();
        self.update_geometry(monitor.rect.width());
        self.compute_frame();
        let Some(g) = self.geom else { return Placed::NotRegistered };
        let (placed, strip) = placement::layout_with(bar, monitor, settings, self.dpi, &g.metrics, self.glass_piece(), self.slide_f);
        self.strip = strip;
        if strip.is_some() {
            self.after_place(bar);
        }
        placed
    }

    /// A new bar window: nothing of the old content is in it.
    fn bind(&mut self, bar: &BarWindow) {
        self.bar = bar.hwnd();
        self.input_hwnd = bar.hwnds()[1] as u32;
        self.has_image.clear();
        self.images_stale = true;
        self.drawn = 0;
        self.label = None;
        self.hover_bounds = None;
        self.icon_px = 0;
        self.end_drag(None, false);
        self.state.reset();
        self.end_slide();
    }

    // --- the move to another monitor (W13) -----------------------------------------------------------------------

    /// The device the dock is moving to while it slides, `None` at rest.
    pub fn sliding_to(&self) -> Option<&str> {
        self.slide.as_ref().map(|s| s.to.device.as_str())
    }

    /// Moves the dock to monitor `to`: it slides down off its monitor, the reservation (one `QUERYPOS` + `SETPOS`,
    /// same registration) and the window go to `to` below its bottom edge, and it slides up. With animations off, or
    /// before the dock was placed, it jumps. Called again during a slide it turns toward the new monitor from where
    /// the window is.
    pub fn move_to(&mut self, bar: &mut BarWindow, to: &MonitorDesc) {
        if self.strip.is_none() || !self.animator.is_enabled() {
            self.end_slide();
            let settings = self.settings.clone();
            bar.device = to.device.clone();
            self.layout(bar, to, &settings, settings.scale, None);
            return;
        }
        let from = match &self.slide {
            Some(s) if s.phase == SlidePhase::Out => s.from.clone(),
            Some(s) => s.to.device.clone(),
            None => bar.device.clone(),
        };
        if from == to.device && self.slide.is_none() {
            return;
        }
        log::debug!("dock slides from {from} to {}", to.device);
        self.slide = Some(Slide { phase: SlidePhase::Out, from, to: to.clone() });
        if !self.animator.start(SLIDE, Anim::slide(self.slide_f, 1.0)) {
            self.step_slide(bar);
        }
    }

    /// Ends the slide where it stands: the window goes back to rest on the next placement.
    fn end_slide(&mut self) {
        self.slide = None;
        self.slide_f = 0.0;
        self.animator.cancel(SLIDE);
    }

    /// One step of the slide after a frame (or after a start that had nothing to animate): follows the animated value
    /// with the window, and changes the phase when one ended.
    fn step_slide(&mut self, bar: &mut BarWindow) {
        while let Some((phase, to)) = self.slide.as_ref().map(|s| (s.phase, s.to.clone())) {
            if let Some(v) = self.animator.value(SLIDE) {
                self.slide_f = v;
            }
            if self.animator.is_running(SLIDE) {
                self.apply_slide(bar);
                return;
            }
            match phase {
                SlidePhase::Out => {
                    // Below the old monitor's edge: the reservation and the window move, still out of sight.
                    if let Some(s) = self.slide.as_mut() {
                        s.phase = SlidePhase::In;
                    }
                    self.slide_f = 1.0;
                    let settings = self.settings.clone();
                    bar.device = to.device.clone();
                    let t = std::time::Instant::now();
                    self.layout(bar, &to, &settings, settings.scale, None);
                    log::debug!("dock slid out; reservation and window moved to {} in {} ms", to.device, t.elapsed().as_millis());
                    self.animator.start(SLIDE, Anim::slide(1.0, 0.0));
                }
                SlidePhase::In => {
                    log::debug!("dock slid in on {}", to.device);
                    self.end_slide();
                    self.apply_slide(bar);
                    return;
                }
            }
        }
    }

    /// The window at the current slide value, clipped to its monitor.
    fn apply_slide(&mut self, bar: &mut BarWindow) {
        let (Some(strip), Some(g)) = (self.strip, self.geom) else { return };
        let at = placement::slid(window_rect(strip, &g.metrics), self.monitor.bottom, self.slide_f);
        bar.glass().set_clip(placement::clip(at, self.monitor));
        if let Err(e) = bar.glass().move_to(at) {
            log::warn!("dock slide: {e}");
        }
    }

    fn update_geometry(&mut self, monitor_w: i32) {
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
            rect: Rect { left: g.x as i32, top: g.y as i32, right: (g.x + g.w) as i32, bottom: (g.y + g.h) as i32 },
            radius,
        }
    }

    /// The window changed (items, size): place it again in the same strip. No reservation work.
    fn replace(&mut self, bar: &mut BarWindow) {
        let Some(strip) = self.strip else { return };
        self.update_geometry(strip.width());
        self.compute_frame();
        let Some(g) = self.geom else { return };
        let at = placement::slid(window_rect(strip, &g.metrics), self.monitor.bottom, self.slide_f);
        bar.glass().set_clip(placement::clip(at, self.monitor));
        if let Err(e) = bar.place(at, &[self.glass_piece()]) {
            log::warn!("dock: {e}");
        }
        self.after_place(bar);
    }

    /// After the window is placed: its sprite bounds, icons, content, input region.
    fn after_place(&mut self, bar: &mut BarWindow) {
        let Some(g) = self.geom else { return };
        let m = g.metrics;
        let glass = bar.glass();
        glass.set_glass_bounds(
            0,
            Some(RectF { x: ((m.window_w - g.bound_w) / 2) as f32, y: m.head as f32, w: g.bound_w as f32, h: m.glass_h as f32 }),
        );
        self.refresh_content(bar);
    }

    /// Icons, hover aims, the frame and the input region for the current items.
    fn refresh_content(&mut self, bar: &mut BarWindow) {
        self.ensure_images(bar.glass());
        self.retarget();
        self.render(bar.glass());
        self.update_input(bar);
    }

    // --- items ---------------------------------------------------------------------------------------------------

    /// Rebuilds the slots from the settings and the apps. `true` when they changed.
    fn rebuild_items(&mut self) -> bool {
        let new = items::build(&self.settings.pinned, &self.apps, self.settings.show_running);
        if new == self.slots {
            return false;
        }
        let keys = |s: &[Slot]| s.iter().map(|s| s.item().map(|i| i.key.clone())).collect::<Vec<_>>();
        if log::log_enabled!(log::Level::Debug) {
            let line = new
                .iter()
                .map(|s| match s.item() {
                    Some(i) => format!("{}{}{}", i.key, if i.pinned { " [pin]" } else { "" }, if i.running() { " [run]" } else { "" }),
                    None => "|".to_string(),
                })
                .collect::<Vec<_>>()
                .join(", ");
            log::debug!("dock items: {line}");
        }
        let reordered = keys(&new) != keys(&self.slots);
        let keep: HashSet<u64> = new.iter().filter_map(Slot::item).map(Item::hash).collect();
        for gone in self.slots.iter().filter_map(Slot::item).filter(|i| !keep.contains(&i.hash())) {
            for kind in [SCALE, PRESS, BOUNCE, SHIFT] {
                self.animator.cancel(anim_id(gone.hash(), kind));
            }
            self.bouncing.remove(&gone.hash());
        }
        self.kinds = new.iter().map(Slot::kind).collect();
        self.slots = new;
        // A drag goes on while the pinned icons are the ones it began with (a running app may come and go after the
        // divider); any other change ends it where it stands.
        if self.drag.as_ref().is_some_and(|d| d.keys != self.pinned_keys()) {
            self.state.cancel_drag();
            self.end_drag(None, false);
        }
        if reordered {
            // Indices point at other icons now.
            self.state.items_changed();
            self.images_stale = true;
            self.label = None;
            self.target_a.clear();
        }
        self.sync_bounce();
        true
    }

    /// Starts the bounce of icons that started launching and ends it for those that stopped.
    fn sync_bounce(&mut self) {
        for it in self.slots.iter().filter_map(Slot::item) {
            let h = it.hash();
            if it.starting() {
                if self.bouncing.insert(h) {
                    self.animator.start(anim_id(h, BOUNCE), Anim::bounce());
                }
            } else if self.bouncing.remove(&h) {
                self.animator.cancel(anim_id(h, BOUNCE));
            }
        }
    }

    /// The window tracker changed the apps (or `layout` found a new model): rebuild and, when the window's size
    /// changed, place it again.
    fn apps_changed(&mut self, bar: Option<&mut BarWindow>) {
        if !self.rebuild_items() {
            return;
        }
        let (Some(bar), Some(strip)) = (bar, self.strip) else { return };
        // The item count decides the width: a new window size is a new placement; anything else (foreground,
        // attention, a window more) only redraws.
        let before = self.geom.map(|g| g.metrics);
        self.update_geometry(strip.width());
        if self.geom.map(|g| g.metrics) == before {
            self.refresh_content(bar);
        } else {
            self.replace(bar);
        }
    }

    // --- icons ---------------------------------------------------------------------------------------------------

    fn ensure_images(&mut self, glass: &mut GlassWindow) {
        let Some(g) = self.geom else { return };
        let px = icon_request_px(&g);
        if px != self.icon_px {
            self.icon_px = px;
            self.images_stale = true;
        }
        if self.images_stale {
            for i in 0..self.has_image.len().max(self.slots.len()) {
                glass.clear_image(i);
            }
            self.has_image.clear();
            self.images_stale = false;
        }
        self.has_image.resize(self.slots.len(), false);
        for (i, slot) in self.slots.iter().enumerate() {
            let (Slot::Item(item), false) = (slot, self.has_image[i]) else { continue };
            let Some(target) = &item.target else { continue };
            if let Some(img) = self.icons.get(target, px) {
                match glass.set_image(i, &img.rgba, img.w, img.h, Alpha::Premultiplied) {
                    Ok(()) => self.has_image[i] = true,
                    Err(e) => log::warn!("dock icon {}: {e}", item.name),
                }
            }
        }
        self.icons.retain_px(&[px]);
    }

    fn on_icons(&mut self, bar: &mut BarWindow) {
        if self.icons.pump().is_empty() {
            return;
        }
        self.ensure_images(bar.glass());
        if !self.animator.is_animating() {
            self.render(bar.glass());
        }
    }

    // --- frame ---------------------------------------------------------------------------------------------------

    /// The frame for the animated values now.
    fn compute_frame(&mut self) {
        let Some(g) = self.geom else { return };
        self.poses.clear();
        for (i, slot) in self.slots.iter().enumerate() {
            self.poses.push(match slot {
                Slot::Divider => Pose::REST,
                Slot::Item(it) => {
                    let h = it.hash();
                    let value = |kind, rest| self.animator.value(anim_id(h, kind)).unwrap_or(rest);
                    let mut pose = magnify::pose(g.effect, value(SCALE, 1.0), g.params.lift);
                    pose.visual *= value(PRESS, 1.0);
                    pose.lift += value(BOUNCE, 0.0) * g.params.bounce();
                    pose.dx = value(SHIFT, 0.0);
                    if let Some(d) = self.drag.as_ref().filter(|d| d.item == i) {
                        pose.dx = d.dx;
                        pose.lift += reorder::lift(self.dpi);
                    }
                    pose
                }
            });
        }
        layout::frame_into(&mut self.frame, &g.params, &self.kinds, &self.poses, g.metrics.window_w as f32 / 2.0, g.metrics.head as f32);
    }

    /// Computes the frame, sets the model of `glass` and draws it (one present when something changed).
    fn render(&mut self, glass: &mut GlassWindow) {
        self.compute_frame();
        let Some(g) = self.geom else { return };
        let scheme = glass.look().scheme;
        render::draw(
            glass,
            &Drawing {
                frame: &self.frame,
                slots: &self.slots,
                params: &g.params,
                radius: g.metrics.radius as f32,
                has_image: &self.has_image,
                scheme,
                previous: self.drawn,
                raised: self.drag.as_ref().map(|d| d.item),
            },
        );
        self.drawn = self.slots.len();
        if let Some(l) = &self.label {
            if let (Some(rect), Some(Slot::Item(item))) = (self.frame.rects.get(l.slot), self.slots.get(l.slot)) {
                let look = render::label_look(&self.settings, self.dpi);
                let origin = render::label_origin(*rect, l.size, &look, g.metrics.window_w as f32, g.metrics.margin as f32);
                render::set_label(glass, &item.name, &look, origin, l.size, scheme);
            }
        }
        glass.draw();
    }

    /// One frame of the clock: advance the animations and draw.
    fn on_frame(&mut self, bar: Option<&mut BarWindow>, wparam: usize, lparam: isize) {
        let running = self.animator.on_frame_message(WPARAM(wparam), LPARAM(lparam));
        if let Some(bar) = bar {
            self.step_slide(bar);
            self.render(bar.glass());
        }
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
    pub fn set_animations(&mut self, bar: Option<&mut BarWindow>, on: bool) {
        let on = on && self.animator.clock().0.is_some();
        if self.animator.set_enabled(on) {
            if let Some(bar) = bar {
                self.render(bar.glass());
            }
        }
    }

    /// The look (scheme, theme) changed: the text and indicator colours follow it.
    pub fn on_look(&mut self, bar: Option<&mut BarWindow>) {
        if let Some(bar) = bar {
            self.render(bar.glass());
        }
    }

    // --- hover, input region -------------------------------------------------------------------------------------

    /// Sets the aim of every icon from the cursor and the effect, and the region that takes input.
    fn retarget(&mut self) {
        let Some(g) = self.geom else { return };
        let n = self.slots.len();
        self.target_a.clear();
        self.target_a.resize(n, 1.0);
        // Magnification pauses during a drag: every icon settles to its rest size.
        if self.state.inside && self.drag.is_none() {
            match g.effect {
                HoverEffect::Magnify => {
                    let mg = Magnify::new(g.scale, g.params.icon + g.params.gap);
                    magnify::target_scales(&g.params, &self.kinds, &mg, self.cursor_dx, &mut self.scratch);
                    self.target_a.copy_from_slice(&self.scratch);
                }
                effect => {
                    for i in 0..n {
                        self.target_a[i] = magnify::target(effect, self.state.hover == Some(i), 1.0);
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
        let poses: Vec<Pose> = self
            .slots
            .iter()
            .zip(&self.target_a)
            .enumerate()
            .map(|(i, (s, a))| match s {
                Slot::Item(_) => {
                    let mut pose = magnify::pose(g.effect, *a, g.params.lift);
                    // The dragged icon is lifted and slides: the input region has to hold it.
                    if let Some(d) = self.drag.as_ref().filter(|d| d.item == i) {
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
        layout::frame_into(&mut f, &g.params, &self.kinds, &poses, g.metrics.window_w as f32 / 2.0, g.metrics.head as f32);
        layout::hover_bounds(&f)
    }

    /// The glass at rest while the cursor is elsewhere; the glass and the raised icons while it is on the dock.
    fn update_input(&mut self, bar: &mut BarWindow) {
        let Some(g) = self.geom else { return };
        let spans = match self.hover_bounds {
            Some(b) => vec![b],
            None => crate::bar::input_spans(&[super::piece(&g.metrics)]),
        };
        if let Err(e) = bar.glass().set_input(&spans) {
            log::warn!("dock input region: {e}");
        }
    }

    // --- mouse ---------------------------------------------------------------------------------------------------

    /// A mouse message of an input window that the top bars did not take (`app.rs` resolves the coalesced move):
    /// `window` is the input window, `msg` the mouse message, `lparam` its position.
    pub fn on_forwarded(&mut self, bar: Option<&mut BarWindow>, window: u32, msg: u32, lparam: isize) {
        let Some(bar) = bar else { return };
        if window != self.input_hwnd {
            return;
        }
        if let Some(m) = input::decode(msg, lparam) {
            self.on_mouse(bar, m);
        }
    }

    fn on_mouse(&mut self, bar: &mut BarWindow, m: input::Mouse) {
        let Some(g) = self.geom else { return };
        if m.kind != input::Kind::Leave {
            self.cursor_dx = m.x - g.metrics.window_w as f32 / 2.0;
        }
        let under = input::hit(&self.frame, &self.kinds, m.x);
        let mut effects = std::mem::take(&mut self.effects);
        effects.clear();
        // With fewer than two pinned icons there is nothing to reorder: a press stays a click.
        let pinned = self.pinned_count();
        let rule = input::DragRule { threshold: reorder::threshold(self.dpi), pinned: if pinned >= 2 { pinned } else { 0 } };
        self.state.apply_with(m, under, rule, &mut effects);
        for e in effects.drain(..) {
            self.effect(bar, e, m);
        }
        self.effects = effects;
        self.retarget();
        self.update_input(bar);
        if !self.animator.is_animating() {
            self.render(bar.glass());
        }
    }

    fn effect(&mut self, bar: &mut BarWindow, e: input::Effect, m: input::Mouse) {
        use input::Effect;
        match e {
            Effect::Enter => {}
            Effect::Leave => {}
            Effect::Hover(i) => self.set_hover(bar.glass(), i),
            Effect::Press { item, down } => {
                if let Some(it) = self.slots.get(item).and_then(Slot::item) {
                    self.animator.start(anim_id(it.hash(), PRESS), Anim::press(down));
                }
            }
            Effect::Click(i) => self.click(i),
            Effect::Context(i) => self.context(bar, i, m),
            Effect::DragStart(i) => self.drag_start(i),
            Effect::DragMove => self.drag_move(m.x),
            Effect::DragEnd { drop, .. } => self.end_drag(Some(bar.glass()), drop),
        }
    }

    // --- reordering ----------------------------------------------------------------------------------------------

    /// The slots before the divider that are pinned items.
    fn pinned_count(&self) -> usize {
        self.slots.iter().take_while(|s| s.item().is_some_and(|i| i.pinned)).count()
    }

    fn pinned_keys(&self) -> Vec<String> {
        self.slots.iter().map_while(|s| s.item().filter(|i| i.pinned)).map(|i| i.key.clone()).collect()
    }

    /// The pinned icons at rest in window pixels.
    fn strip(&self) -> Option<Strip> {
        let g = self.geom?;
        let rest = layout::rest(&g.params, &self.kinds);
        let origin = g.metrics.window_w as f32 / 2.0 - rest.total / 2.0;
        Some(Strip {
            first_left: origin + rest.left.first().copied().unwrap_or(0.0),
            pitch: g.params.icon + g.params.gap,
            icon: g.params.icon,
            count: self.pinned_count(),
        })
    }

    /// The press on pinned icon `item` became a drag: the icon lifts, the others stay put until it moves.
    fn drag_start(&mut self, item: usize) {
        let keys = self.pinned_keys();
        let Some(key) = keys.get(item) else { return };
        // The pins of the settings must give these very items, or the drop could not write them back.
        let saved: Vec<String> = items::pin_slots(&self.settings.pinned).into_iter().map(|(_, k)| k).collect();
        if saved != keys {
            self.state.cancel_drag();
            return;
        }
        self.animator.start(anim_id(items::key_hash(key), PRESS), Anim::tween_to(reorder::DRAG_SCALE, PRESS_DURATION, Curve::EaseOut));
        self.drag = Some(Drag { item, to: item, dx: 0.0, targets: vec![0.0; keys.len()], keys });
        self.arm_escape(true);
    }

    /// The cursor moved to window x `x` during a drag: the icon follows it, and the others make room for the place it
    /// would drop at.
    fn drag_move(&mut self, x: f32) {
        let Some(strip) = self.strip() else { return };
        let press_x = self.state.press_x();
        let Some(d) = self.drag.as_mut() else { return };
        d.dx = strip.dragged_dx(d.item, press_x, x);
        let to = strip.drop_index(d.item, d.dx);
        if to == d.to {
            return;
        }
        d.to = to;
        let mut targets = Vec::with_capacity(strip.count);
        strip.offsets(d.item, to, &mut targets);
        let (item, old) = (d.item, std::mem::replace(&mut d.targets, targets.clone()));
        let keys = d.keys.clone();
        for (j, (key, target)) in keys.iter().zip(&targets).enumerate() {
            if j == item || old.get(j) == Some(target) {
                continue;
            }
            let id = anim_id(items::key_hash(key), SHIFT);
            let from = self.animator.value(id).unwrap_or(0.0);
            self.animator.start(id, Anim::Tween { from: Some(from), to: *target, duration: REORDER_DURATION, curve: Curve::EaseOut });
        }
    }

    /// Ends the drag. With `drop` and a new place the order is written to `dock.pinned` and the items are rebuilt in it;
    /// every pinned icon then slides from where it is to its place (the new order's), and the dragged one settles.
    /// Without (Esc, the cursor left, the pins changed) everything slides back. `glass`: the window, to set the
    /// icons again after a reorder.
    fn end_drag(&mut self, glass: Option<&mut GlassWindow>, drop: bool) {
        let Some(d) = self.drag.take() else { return };
        self.arm_escape(false);
        let moved = if drop && d.to != d.item { self.strip() } else { None };
        let new_pins = moved.and_then(|_| self.save_order(&d));
        let (offsets, shift) = match (moved, &new_pins) {
            (Some(s), Some(_)) => {
                let mut v = Vec::new();
                s.offsets(d.item, d.to, &mut v);
                (v, s.settled_shift(d.item, d.to))
            }
            _ => (Vec::new(), 0.0),
        };
        for (j, key) in d.keys.iter().enumerate() {
            let id = anim_id(items::key_hash(key), SHIFT);
            // Where the icon is now, relative to the place the new order gives it.
            let (now, delta) = if j == d.item {
                (d.dx, shift)
            } else {
                (self.animator.value(id).unwrap_or(0.0), offsets.get(j).copied().unwrap_or(0.0))
            };
            self.animator.start(id, Anim::Tween { from: Some(now - delta), to: 0.0, duration: REORDER_DURATION, curve: Curve::EaseOut });
        }
        if let Some(key) = d.keys.get(d.item) {
            self.animator.start(anim_id(items::key_hash(key), PRESS), Anim::press(false));
        }
        if let Some(pins) = new_pins {
            self.settings.pinned = pins;
            self.rebuild_items();
            if let Some(glass) = glass {
                self.ensure_images(glass);
            }
        }
    }

    /// Writes the dropped order to `settings.json`; the pins as saved, or `None` when nothing was written.
    fn save_order(&self, d: &Drag) -> Option<Vec<dbb_config::Pin>> {
        let path = dbb_config::settings_path()?;
        match reorder_app(&path, &d.keys, d.item, d.to) {
            Ok(Some(pins)) => Some(pins),
            Ok(None) => {
                log::info!("dock: the pins changed during the drag; the order stays as it is");
                None
            }
            Err(e) => {
                log::warn!("dock: cannot save the new order of the pins: {e}");
                None
            }
        }
    }

    /// Esc (the hot key that exists during a drag) or any other cancel from outside: the icon slides back.
    pub fn cancel_drag(&mut self, bar: Option<&mut BarWindow>) {
        if self.state.cancel_drag().is_none() {
            return;
        }
        self.end_drag(None, false);
        if let Some(bar) = bar {
            self.retarget();
            self.update_input(bar);
            if !self.animator.is_animating() {
                self.render(bar.glass());
            }
        }
    }

    /// Registers (or frees) Esc as a global hot key: a drag with the mouse never has the keyboard focus (the dock does
    /// not take it), so this is how Esc reaches us. It exists only while an icon is dragged.
    fn arm_escape(&self, on: bool) {
        let hwnd = Some(HWND(self.app_hwnd as *mut _));
        // SAFETY: plain calls with our own window and a fixed id; a failed registration (another program holds Esc)
        // only means Esc does not cancel, and freeing a hot key that is not registered is an error value.
        unsafe {
            if on {
                if let Err(e) = RegisterHotKey(hwnd, wm::HOTKEY_ESC, MOD_NOREPEAT, u32::from(VK_ESCAPE.0)) {
                    log::debug!("dock: Esc hot key: {e}");
                }
            } else {
                let _ = UnregisterHotKey(hwnd, wm::HOTKEY_ESC);
            }
        }
    }

    /// The label follows the hovered icon; its text is rasterised here, not in the frame tick.
    fn set_hover(&mut self, glass: &mut GlassWindow, hovered: Option<usize>) {
        self.label = None;
        render::clear_label(glass);
        if !self.settings.label {
            return;
        }
        let Some(i) = hovered else { return };
        let Some(Slot::Item(item)) = self.slots.get(i) else { return };
        let look = render::label_look(&self.settings, self.dpi);
        let Some(size) = render::label_size(&item.name, look.style) else { return };
        self.label = Some(Label { slot: i, size });
        // Rasterise now; `render` only moves it.
        if let (Some(g), Some(rect)) = (self.geom, self.frame.rects.get(i)) {
            let origin = render::label_origin(*rect, size, &look, g.metrics.window_w as f32, g.metrics.margin as f32);
            render::set_label(glass, &item.name, &look, origin, size, glass.look().scheme);
        }
        debug_assert_eq!(LABEL_SLOT, 0);
    }

    /// Left click: the rules of `apps::launch` (launch, activate, minimise all).
    fn click(&mut self, i: usize) {
        let Some(item) = self.slots.get(i).and_then(Slot::item) else { return };
        let (windows, foreground, starting) = match &item.app {
            Some(a) => (a.windows.iter().map(|w| AppWindow::probe(w.hwnd)).collect::<Vec<_>>(), a.foreground, a.starting),
            None => (Vec::new(), false, false),
        };
        let action = launch::click_action(&windows, foreground, starting);
        let target = item.target.clone().unwrap_or_default();
        let id = target.app_id();
        log::debug!("dock click on {}: {action:?}", item.name);
        launch::run(&action, &target, launch_done(id, self.app_hwnd));
    }

    /// Right click: a menu request for the icon, or for the empty dock. The menus are W14's.
    fn context(&mut self, bar: &mut BarWindow, i: Option<usize>, m: input::Mouse) {
        let window = bar.glass().rect();
        let at = |x: f32, y: f32| Anchor { x: window.left + x.round() as i32, y: window.top + y.round() as i32 };
        let request = match i.and_then(|i| self.slots.get(i).and_then(Slot::item).zip(self.frame.rects.get(i))) {
            Some((item, r)) => Request::Item {
                app: item.app.clone(),
                pinned: item.pinned,
                name: item.name.clone(),
                target: item.target.clone(),
                anchor: at(r.x + r.w / 2.0, r.y),
            },
            None => Request::Empty { anchor: at(m.x, m.y) },
        };
        menus::request(request);
    }

    // --- tracker -------------------------------------------------------------------------------------------------

    /// Arms the one-shot timer for the end of the next `starting` state, or cancels it.
    fn arm_timer(&self, tracker: &Tracker) {
        let hwnd = Some(HWND(self.app_hwnd as *mut _));
        match tracker.next_timeout_ms() {
            // SAFETY: our own window and timer id; setting the same id again restarts it.
            Some(ms) => unsafe {
                SetTimer(hwnd, wm::TIMER_STARTING, ms, None);
            },
            // SAFETY: as above.
            None => unsafe {
                let _ = KillTimer(hwnd, wm::TIMER_STARTING);
            },
        }
    }

    /// Runs one step of the tracker (`f`), takes the apps when the dock's view changed, re-arms the timer.
    fn tracker_step(&mut self, bar: Option<&mut BarWindow>, tracker: &mut Option<Tracker>, f: impl FnOnce(&mut Tracker) -> Delta) -> Delta {
        let Some(t) = tracker.as_mut() else { return Delta::default() };
        let delta = f(t);
        if delta.dock {
            self.apps = t.model().apps();
            self.apps_changed(bar);
        }
        self.arm_timer(t);
        delta
    }

    /// Everything the dock hears: `wm::*` messages. Returns what the tracker changed, so the top bar can follow
    /// `Delta::front` from the same turn.
    pub fn on_message(&mut self, bar: Option<&mut BarWindow>, tracker: &mut Option<Tracker>, msg: u32, wparam: usize, lparam: isize) -> Delta {
        match msg {
            wm::FRAME => {
                self.on_frame(bar, wparam, lparam);
                Delta::default()
            }
            wm::APPS => self.tracker_step(bar, tracker, Tracker::process),
            wm::TIMER => {
                // SAFETY: our own window and timer id.
                let _ = unsafe { KillTimer(Some(HWND(self.app_hwnd as *mut _)), wm::TIMER_STARTING) };
                self.tracker_step(bar, tracker, Tracker::on_deadline)
            }
            wm::TASKBAR => self.tracker_step(bar, tracker, Tracker::on_taskbar_created),
            wm::LAUNCHED => {
                let mut bar = bar;
                let mut delta = Delta::default();
                for id in take_launched() {
                    delta.merge(self.tracker_step(bar.as_deref_mut(), tracker, |t| t.launched(id)));
                }
                delta
            }
            wm::ICONS => {
                match bar {
                    Some(bar) => self.on_icons(bar),
                    None => drop(self.icons.pump()),
                }
                Delta::default()
            }
            _ => Delta::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::AppId;

    fn icons(n: usize) -> Vec<Kind> {
        vec![Kind::Icon; n]
    }

    #[test]
    fn the_three_values_of_an_icon_have_distinct_ids_and_icons_do_not_collide() {
        let a = anim_id(0xABCD_EF12_3456_7890, SCALE);
        let b = anim_id(0xABCD_EF12_3456_7890, PRESS);
        let c = anim_id(0xABCD_EF12_3456_7890, BOUNCE);
        assert!(a != b && b != c && a != c);
        assert_ne!(anim_id(0x1000, SCALE), anim_id(0x1004, SCALE));
    }

    #[test]
    fn icons_are_asked_for_at_their_largest_drawn_size() {
        let d = Dock::default();
        let g = geometry(&d, 96, &icons(7), 2542.0);
        assert_eq!(icon_request_px(&g), 90); // 56 * 1.6 = 89.6
        let g = geometry(&Dock { hover_effect: HoverEffect::Grow, ..d.clone() }, 96, &icons(7), 2542.0);
        assert_eq!(icon_request_px(&g), 61); // 56 * 1.08 = 60.5
        let g = geometry(&Dock { hover_effect: HoverEffect::None, ..d }, 96, &icons(7), 2542.0);
        assert_eq!(icon_request_px(&g), 56);
    }

    #[test]
    fn launches_that_succeeded_are_handed_over_once() {
        let _ = take_launched();
        // No window to post to (0): the id is queued, the post is skipped by the failing call.
        launch_done(Some(AppId::from_path("c:\\a.exe").unwrap()), 0)(Ok(()));
        launch_done(Some(AppId::from_path("c:\\b.exe").unwrap()), 0)(Err("no".into()));
        launch_done(None, 0)(Ok(()));
        assert_eq!(take_launched(), vec![AppId::from_path("c:\\a.exe").unwrap()]);
        assert!(take_launched().is_empty());
    }
}
