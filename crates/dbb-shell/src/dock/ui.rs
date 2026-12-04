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
    UI::WindowsAndMessaging::{KillTimer, PostMessageW, SetTimer},
};

use super::items::{self, Item, Slot};
use super::layout::{self, Frame, Kind, Pose};
use super::menus::{self, Anchor, Request};
use super::render::{self, Drawing, LABEL_SLOT};
use super::{geometry, input, magnify, placement, window_rect, wm, Geometry, FILM};
use crate::anim::{Anim, AnimId, Animator, ClockControl, Magnify};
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
        }
    }

    // --- layout --------------------------------------------------------------------------------------------------

    /// Reserves the strip, sizes and places the window for the current items and settings, and draws. Replaces
    /// `placement::layout`; called on every relayout (settings, monitor, explorer).
    pub fn layout(&mut self, bar: &mut BarWindow, monitor: &MonitorDesc, settings: &Dock, model: Option<&Model>) -> Placed {
        self.settings = settings.clone();
        if let Some(m) = model {
            self.apps = m.apps();
        }
        if bar.hwnd() != self.bar {
            self.bind(bar);
        }
        self.dpi = monitor.dpi;
        self.rebuild_items();
        self.update_geometry(monitor.rect.width());
        self.compute_frame();
        let Some(g) = self.geom else { return Placed::NotRegistered };
        let (placed, strip) = placement::layout_with(bar, monitor, settings, &g.metrics, self.glass_piece());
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
        self.state.reset();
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
        if let Err(e) = bar.place(window_rect(strip, &g.metrics), &[self.glass_piece()]) {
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
            for kind in [SCALE, PRESS, BOUNCE] {
                self.animator.cancel(anim_id(gone.hash(), kind));
            }
            self.bouncing.remove(&gone.hash());
        }
        self.kinds = new.iter().map(Slot::kind).collect();
        self.slots = new;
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
        for slot in &self.slots {
            self.poses.push(match slot {
                Slot::Divider => Pose::REST,
                Slot::Item(it) => {
                    let h = it.hash();
                    let value = |kind, rest| self.animator.value(anim_id(h, kind)).unwrap_or(rest);
                    let mut pose = magnify::pose(g.effect, value(SCALE, 1.0), g.params.lift);
                    pose.visual *= value(PRESS, 1.0);
                    pose.lift += value(BOUNCE, 0.0) * g.params.bounce();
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
            },
        );
        self.drawn = self.slots.len();
        if let Some(l) = &self.label {
            if let (Some(rect), Some(Slot::Item(item))) = (self.frame.rects.get(l.slot), self.slots.get(l.slot)) {
                let origin = render::label_origin(*rect, l.size, self.dpi, g.metrics.window_w as f32, g.metrics.margin as f32);
                render::set_label(glass, &item.name, render::label_style(self.dpi), origin, scheme);
            }
        }
        glass.draw();
    }

    /// One frame of the clock: advance the animations and draw.
    fn on_frame(&mut self, bar: Option<&mut BarWindow>, wparam: usize, lparam: isize) {
        let running = self.animator.on_frame_message(WPARAM(wparam), LPARAM(lparam));
        if let Some(bar) = bar {
            self.render(bar.glass());
        }
        if !running && !self.state.inside {
            // Everything is at rest: forget the values (they equal the defaults).
            for it in self.slots.iter().filter_map(Slot::item) {
                self.animator.cancel(anim_id(it.hash(), SCALE));
                self.animator.cancel(anim_id(it.hash(), PRESS));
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
        if self.state.inside {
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
        let poses: Vec<Pose> = self.slots.iter().zip(&self.target_a).map(|(s, a)| match s {
            Slot::Item(_) => magnify::pose(g.effect, *a, g.params.lift),
            Slot::Divider => Pose::REST,
        }).collect();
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
        self.state.apply(m, under, &mut effects);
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
        let Some(size) = render::label_size(&item.name, render::label_style(self.dpi)) else { return };
        self.label = Some(Label { slot: i, size });
        // Rasterise now; `render` only moves it.
        if let (Some(g), Some(rect)) = (self.geom, self.frame.rects.get(i)) {
            let origin = render::label_origin(*rect, size, self.dpi, g.metrics.window_w as f32, g.metrics.margin as f32);
            render::set_label(glass, &item.name, render::label_style(self.dpi), origin, glass.look().scheme);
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
