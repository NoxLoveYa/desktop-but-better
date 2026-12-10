//! `impl View`: the mouse, the drag to reorder, the hover label, clicks and menus.

use dbb_config::Pin;
use windows::Win32::{
    Foundation::HWND,
    UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT, VK_ESCAPE},
};

use super::shared::{launch_done, Drag, Label, Shared};
use super::{anim_id, run_start, View, DRAG, PRESS, SHIFT};
use crate::actions::reorder_app;
use crate::anim::{Anim, Curve, PRESS_DURATION, REORDER_DURATION};
use crate::apps::{
    click::{self, Button, ClickAction, ClickInput, LiveWindow},
    launch, Hwnd,
};
use crate::bar::window::BarWindow;
use crate::dock::items::{self, Item, Slot, Special};
use crate::dock::layout::{self};
use crate::dock::menus::{self, Anchor, Request};
use crate::dock::render::{self, LABEL_SLOT};
use crate::dock::reorder::{self, Strip};
use crate::dock::start_gate::{self};
use crate::dock::{input, wm};
use crate::glass_window::GlassWindow;
use crate::popover::window_list::{self, Snapshot};
use dbb_config::MultiWindowClick;

impl View {
    // --- mouse ---------------------------------------------------------------------------------------------------

    pub(super) fn on_mouse(&mut self, sh: &mut Shared, bar: &mut BarWindow, m: input::Mouse) {
        let Some(g) = self.geom else { return };
        if m.kind != input::Kind::Leave {
            self.cursor_dx = m.x - g.metrics.window_w as f32 / 2.0;
        }
        let under = input::hit(&self.frame, &self.kinds, m.x);
        let mut effects = std::mem::take(&mut self.effects);
        effects.clear();
        // With fewer than two pinned icons there is nothing to reorder: a press stays a click.
        let pinned = self.pinned_count();
        let rule = input::DragRule {
            threshold: reorder::threshold(self.dpi),
            first: items::lead(&self.slots),
            pinned: if pinned >= 2 { pinned } else { 0 },
        };
        self.state.apply_with(m, under, rule, &mut effects);
        for e in effects.drain(..) {
            self.effect(sh, bar, e, m);
        }
        self.effects = effects;
        self.retarget();
        self.update_input(bar);
        if !self.animator.is_animating() {
            self.render(bar.glass());
        }
        // The cursor is on the dock or it left; a drag began or ended.
        self.sync_over(bar);
        self.sync_hold(bar);
    }

    pub(super) fn effect(
        &mut self,
        sh: &mut Shared,
        bar: &mut BarWindow,
        e: input::Effect,
        m: input::Mouse,
    ) {
        use input::Effect;
        match e {
            Effect::Enter => {}
            // The pointer left the dock: the preview, if any, waits the grace for it to reach the preview.
            Effect::Leave => self.preview_hover(sh, None),
            // The preview first: its label rule is in force when the label is drawn.
            Effect::Hover(i) => {
                self.preview_hover(sh, i);
                self.set_hover(bar.glass(), i);
            }
            Effect::Press { item, down } => {
                if let Some(it) = self.slots.get(item).and_then(Slot::item) {
                    self.animator
                        .start(anim_id(it.hash(), PRESS), Anim::press(down));
                }
            }
            Effect::Click {
                item,
                button,
                shift,
                ctrl,
            } => self.click(sh, bar, item, button, shift, ctrl),
            Effect::Context(i) => {
                sh.preview.close();
                self.context(sh, bar, i, m)
            }
            Effect::DragStart(i) => {
                sh.preview.close();
                self.drag_start(i)
            }
            Effect::DragMove => self.drag_move(m.x),
            Effect::DragEnd { drop, .. } => {
                // A new order is saved: the items change for every dock (the others follow in `DockUi`).
                if let Some(pins) = self.end_drag(drop) {
                    sh.set_pins(pins);
                    self.sync_items(sh);
                    self.ensure_images(sh, bar.glass());
                }
            }
        }
    }

    // --- reordering ----------------------------------------------------------------------------------------------

    /// The slots before the divider that are pinned items (the Start button in front of them is not one).
    pub(super) fn pinned_count(&self) -> usize {
        self.slots
            .iter()
            .skip(items::lead(&self.slots))
            .take_while(|s| s.item().is_some_and(|i| i.pinned))
            .count()
    }

    pub(super) fn pinned_keys(&self) -> Vec<String> {
        self.slots
            .iter()
            .skip(items::lead(&self.slots))
            .map_while(|s| s.item().filter(|i| i.pinned))
            .map(|i| i.key.clone())
            .collect()
    }

    /// The pinned icons at rest in window pixels.
    pub(super) fn strip(&self) -> Option<Strip> {
        let g = self.geom?;
        let rest = layout::rest(&g.params, &self.kinds);
        let origin = g.metrics.window_w as f32 / 2.0 - rest.total / 2.0;
        Some(Strip {
            first_left: origin
                + rest
                    .left
                    .get(items::lead(&self.slots))
                    .copied()
                    .unwrap_or(0.0),
            pitch: g.params.icon + g.params.gap,
            icon: g.params.icon,
            count: self.pinned_count(),
        })
    }

    /// The press on slot `slot` (a pinned icon) became a drag: the icon lifts, the others stay put until it moves. The
    /// drag counts pinned icons only: its `item` is the place among them, the Start button in front not counted.
    pub(super) fn drag_start(&mut self, slot: usize) {
        let Some(item) = slot.checked_sub(items::lead(&self.slots)) else {
            return;
        };
        let keys = self.pinned_keys();
        let Some(key) = keys.get(item) else { return };
        // The pins of the settings must give these very items, or the drop could not write them back.
        let saved: Vec<String> = items::pin_slots(&self.settings.pinned)
            .into_iter()
            .map(|(_, k)| k)
            .collect();
        if saved != keys {
            self.state.cancel_drag();
            return;
        }
        self.animator.start(
            anim_id(items::key_hash(key), PRESS),
            Anim::tween_to(reorder::DRAG_SCALE, PRESS_DURATION, Curve::EaseOut),
        );
        self.drag = Some(Drag {
            item,
            to: item,
            dx: 0.0,
            targets: vec![0.0; keys.len()],
            keys,
        });
        // The dragged icon follows the cursor outside the animator: a run keeps the frame clock going, so the draws come
        // from the clock and its frame limit, not from every mouse message (`on_mouse` draws only while nothing runs).
        self.animator.start(DRAG, Anim::Hold);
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
            self.animator.start(
                id,
                Anim::Tween {
                    from: Some(from),
                    to: *target,
                    duration: REORDER_DURATION,
                    curve: Curve::EaseOut,
                },
            );
        }
    }

    /// Ends the drag. With `drop` and a new place the order is written to `dock.pinned` (once, whatever the number of
    /// docks) and returned: the caller rebuilds the items in it. Every pinned icon then slides from where it is to its
    /// place (the new order's), and the dragged one settles. Without (Esc, the cursor left, the pins changed)
    /// everything slides back.
    pub(super) fn end_drag(&mut self, drop: bool) -> Option<Vec<Pin>> {
        let d = self.drag.take()?;
        self.arm_escape(false);
        let moved = if drop && d.to != d.item {
            self.strip()
        } else {
            None
        };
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
                (
                    self.animator.value(id).unwrap_or(0.0),
                    offsets.get(j).copied().unwrap_or(0.0),
                )
            };
            self.animator.start(
                id,
                Anim::Tween {
                    from: Some(now - delta),
                    to: 0.0,
                    duration: REORDER_DURATION,
                    curve: Curve::EaseOut,
                },
            );
        }
        if let Some(key) = d.keys.get(d.item) {
            self.animator
                .start(anim_id(items::key_hash(key), PRESS), Anim::press(false));
        }
        // After the settling tweens started, so the clock is not given back and taken again.
        self.animator.cancel(DRAG);
        new_pins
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
    pub(super) fn cancel_drag(&mut self, bar: &mut BarWindow) {
        if self.state.cancel_drag().is_none() {
            return;
        }
        self.end_drag(false);
        self.retarget();
        self.update_input(bar);
        if !self.animator.is_animating() {
            self.render(bar.glass());
        }
        self.sync_hold(bar);
    }

    /// Registers (or frees) Esc as a global hot key: a drag with the mouse never has the keyboard focus (the dock does
    /// not take it), so this is how Esc reaches us. It exists only while an icon is dragged.
    fn arm_escape(&self, on: bool) {
        let hwnd = Some(HWND(self.app_hwnd as *mut _));
        // SAFETY: plain calls with our own window and a fixed id; a failed registration (another program holds Esc)
        // only means Esc does not cancel, and freeing a hot key that is not registered is an error value.
        unsafe {
            if on {
                if let Err(e) =
                    RegisterHotKey(hwnd, wm::HOTKEY_ESC, MOD_NOREPEAT, u32::from(VK_ESCAPE.0))
                {
                    log::debug!("dock: Esc hot key: {e}");
                }
            } else {
                let _ = UnregisterHotKey(hwnd, wm::HOTKEY_ESC);
            }
        }
    }

    /// The label follows the hovered icon; its text is rasterised here, not in the frame tick.
    pub(super) fn set_hover(&mut self, glass: &mut GlassWindow, hovered: Option<usize>) {
        self.label = None;
        render::clear_label(glass);
        // No label while Start is open: it would be drawn behind it (docs/shell-design.md 6.4). `--show-label` is a dev aid and follows too.
        if !start_gate::label_allowed(self.settings.label, start_gate::start_open()) {
            return;
        }
        let Some(i) = hovered else { return };
        let Some(Slot::Item(item)) = self.slots.get(i) else {
            return;
        };
        // No label under an open preview: the preview has the titles.
        if !self.label_allowed_for(item.hash()) {
            return;
        }
        let look = render::label_look(&self.settings, self.dpi);
        let Some(size) = render::label_size(&item.name, look.style) else {
            return;
        };
        self.label = Some(Label { slot: i, size });
        // Rasterise now; `render` only moves it.
        if let (Some(g), Some(rect)) = (self.geom, self.frame.rects.get(i)) {
            let origin = render::label_origin(
                *rect,
                size,
                &look,
                g.metrics.window_w as f32,
                g.metrics.margin as f32,
            );
            render::set_label(glass, &item.name, &look, origin, size, glass.look().scheme);
        }
        debug_assert_eq!(LABEL_SLOT, 0);
    }

    /// A click on icon `i` with `button` and the modifier keys of its release: the table of `apps::click` (launch,
    /// activate, minimise, a new instance, as administrator, cycle, the window list; docs/window-switching.md 2.3).
    /// It acts on the button-up: nothing waits for a second click, and the hover preview is closed **after** the app was
    /// told (its teardown is no delay for the raise or the minimise); only a window list closes it first (a click list
    /// must not meet its snapshot).
    fn click(
        &mut self,
        sh: &mut Shared,
        bar: &mut BarWindow,
        i: usize,
        button: Button,
        shift: bool,
        ctrl: bool,
    ) {
        let Some(item) = self.slots.get(i).and_then(Slot::item) else {
            sh.preview.close();
            return;
        };
        // Start has its own rules: the left button opens it, the others do nothing.
        if item.is_start() {
            sh.preview.close();
            if let (Button::Left, Some(action)) = (button, item.start_action(false)) {
                run_start(action, self.monitor);
            }
            return;
        }
        // A stack or the bin: only the left button does anything, and no app is launched or activated.
        if matches!(item.special, Special::Stack(_) | Special::Bin) {
            sh.preview.close();
            if button == Button::Left {
                self.special_click(sh, bar, i);
            }
            return;
        }
        let action = action_of(item, button, shift, ctrl, self.settings.multi_window_click);
        log::debug!("dock click on {}: {action:?}", item.name);
        if let ClickAction::OpenList { windows, front } = action {
            sh.preview.close();
            self.open_list(bar, i, &windows, front);
            return;
        }
        if let ClickAction::Activate { hwnd, .. } = action {
            // An open Start holds the foreground: it is closed first, and the window comes forward when it has left.
            menus::activate(hwnd, self.monitor);
            sh.preview.close();
            return;
        }
        let target = item.target.clone().unwrap_or_default();
        let id = target.app_id();
        launch::run(
            &action,
            &target,
            launch_done(id, self.app_hwnd, target.app_ids()),
        );
        sh.preview.close();
    }

    /// Asks for the window list of icon `i`, above it. The dock stays up (an auto-hiding one) until the popup closes.
    fn open_list(
        &mut self,
        bar: &mut BarWindow,
        i: usize,
        windows: &[LiveWindow],
        front: Option<Hwnd>,
    ) {
        let (Some(item), Some(anchor)) = (
            self.slots.get(i).and_then(Slot::item),
            self.icon_anchor(bar, i),
        ) else {
            return;
        };
        let Some(app) = item.app.as_ref() else {
            return;
        };
        let snapshot = Snapshot::new(
            &item.name,
            app.id.clone(),
            item.target.clone(),
            windows,
            front,
        );
        self.menu_held = true;
        window_list::submit(snapshot, anchor);
    }

    /// Right click: a menu request for the icon, or for the empty dock. The menus are W14's.
    fn context(&mut self, sh: &mut Shared, bar: &mut BarWindow, i: Option<usize>, m: input::Mouse) {
        // The Start button has no menu of ours: the real taskbar's right click is the power user menu.
        if let Some(action) = i
            .and_then(|i| self.slots.get(i))
            .and_then(Slot::item)
            .and_then(|it| it.start_action(true))
        {
            run_start(action, self.monitor);
            return;
        }
        // A stack or the bin: their own menus (`dock::ui::Request`).
        if self.special_context(sh, bar, i) {
            return;
        }
        let window = bar.glass().rect();
        let at = |x: f32, y: f32| Anchor {
            x: window.left + x.round() as i32,
            y: window.top + y.round() as i32,
        };
        let request = match i.and_then(|i| {
            self.slots
                .get(i)
                .and_then(Slot::item)
                .zip(self.frame.rects.get(i))
        }) {
            Some((item, r)) => Request::Item {
                app: item.app.clone(),
                pinned: item.pinned,
                name: item.name.clone(),
                target: item.target.clone(),
                anchor: at(r.x + r.w / 2.0, r.y),
            },
            None => Request::Empty {
                anchor: at(m.x, m.y),
            },
        };
        // The menu holds an auto-hiding dock open until its popup closes (`wm::POPUP_CLOSED`).
        self.menu_held = true;
        menus::request(request, self.monitor);
    }
}

/// What a click on `item` does: the table of `apps::click` over the state read now (the windows probed, the one in
/// front). `mode` is `dock.multi_window_click`.
pub(super) fn action_of(
    item: &Item,
    button: Button,
    shift: bool,
    ctrl: bool,
    mode: MultiWindowClick,
) -> ClickAction {
    let has_path = item.target.as_ref().is_some_and(|t| t.has_path());
    click::decide(&ClickInput::read(
        item.app.as_ref(),
        button,
        shift,
        ctrl,
        has_path,
        mode,
    ))
}

#[cfg(test)]
mod tests;
