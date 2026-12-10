//! The panel's input: keys, text, the mouse, the wheel, the timer and the frame clock become calls on the session
//! (`docs/start-launcher.md` 8.3), the drag of a pin, and the replies the host wants.

use std::sync::Arc;

use dbb_launcher::session::Outcome;
use dbb_launcher::view::Focus;

use super::content::{Panel, Press};
use super::link::{self, same_arc, Data};
use super::outcome::merge;
use crate::popup::{Event, Reply, TimerRequest};

const VK_ESCAPE: u32 = 0x1B;
const VK_RETURN: u32 = 0x0D;
const VK_V: u32 = 0x56;
/// Wheel units per notch (`WHEEL_DELTA`).
const WHEEL_NOTCH: i32 = 120;
/// Rows a notch scrolls.
const ROWS_PER_NOTCH: i32 = 3;

impl Panel {
    pub(super) fn on_event(&mut self, event: Event) -> Reply {
        if self.motion.closing() {
            return self.while_closing(event);
        }
        // On its way to another monitor the panel hears the keyboard (nothing typed is lost) but not the mouse: its
        // controls are not where they were.
        if self.motion.in_transit()
            && matches!(
                event,
                Event::MouseMove { .. }
                    | Event::MouseDown { .. }
                    | Event::MouseUp { .. }
                    | Event::Wheel { .. }
            )
        {
            return Reply::IDLE;
        }
        if matches!(event, Event::Key(_) | Event::KeyRepeat(_) | Event::Char(_)) {
            crate::trace::launcher::input();
        }
        match event {
            Event::Key(vk) => self.key(vk, false),
            Event::KeyRepeat(vk) => self.key(vk, true),
            Event::Char(c) => self.typed(&c.to_string()),
            Event::MouseMove { x, y } => self.mouse_move(x, y),
            Event::MouseDown { x, y, primary } => self.mouse_down(x, y, primary),
            Event::MouseUp { x, y, primary } => self.mouse_up(x, y, primary),
            Event::Wheel { delta, .. } => self.wheel(delta),
            Event::Frame { now } => self.frame(now),
            Event::Timer => self.timer(),
            Event::CaptureLost => self.capture_lost(),
            Event::MiddleDown { .. } | Event::MiddleUp { .. } | Event::AltUp => Reply::IDLE,
        }
    }

    /// The close motion runs: only its frames and the timer count; the panel takes no more input.
    fn while_closing(&mut self, event: Event) -> Reply {
        match event {
            Event::Frame { now } => self.frame(now),
            Event::Timer => Reply {
                timer: TimerRequest::Cancel,
                ..Reply::IDLE
            },
            _ => Reply::IDLE,
        }
    }

    fn key(&mut self, vk: u32, repeat: bool) -> Reply {
        let now = self.now();
        let (ctrl, shift) = ((self.ports.ctrl_down)(), (self.ports.shift_down)());
        self.touch(now);
        // Esc first ends a drag in progress, and the pin order stays.
        if vk == VK_ESCAPE && !repeat && self.drag.cancel() {
            self.pressed = None;
            return self.settle(Outcome {
                redraw: true,
                ..Outcome::default()
            });
        }
        if ctrl && vk == VK_V && self.session.view().menu.is_none() {
            if !repeat {
                // Read on a worker: a clipboard owner can hang. The text comes back through `external_changed`.
                (self.ports.paste)(link::paste_slot());
            }
            return self.settle(Outcome::default());
        }
        // Only a call that takes the clock moves `last_clock`: `settle` restarts the session's timer from it.
        self.last_clock = now;
        // An Enter the type-ahead replayed must not run, end or open anything on a command row (§3.7 rule 4).
        let o = if vk == VK_RETURN && !repeat && (self.ports.replayed)() {
            self.session.replayed_enter(ctrl, shift, now)
        } else {
            self.session.key(vk, ctrl, shift, repeat, now)
        };
        self.settle(o)
    }

    /// Typed or pasted text.
    pub(super) fn typed(&mut self, text: &str) -> Reply {
        let now = self.now();
        self.touch(now);
        self.last_clock = now;
        let o = self.session.text(text, &self.ports.decompose, now);
        self.settle(o)
    }

    fn outside(&self, x: i32, y: i32) -> bool {
        !self.geo.glass().contains(x, y)
    }

    fn mouse_move(&mut self, x: i32, y: i32) -> Reply {
        if self.drag.pressed().is_some() {
            let over = self.tile_at(x, y);
            let tiles = self.session.view().tiles.len();
            let redraw = self.drag.moved(x, y, over, tiles);
            return Reply {
                redraw,
                ..Reply::IDLE
            };
        }
        if self.outside(x, y) {
            return Reply::IDLE;
        }
        let o = if self.session.view().menu.is_some() {
            self.session.menu_hover(self.geo.menu_hit(x, y))
        } else {
            self.session.hover(self.geo.hit(x, y))
        };
        self.settle(o)
    }

    fn mouse_down(&mut self, x: i32, y: i32, primary: bool) -> Reply {
        let now = self.now();
        self.touch(now);
        // The window is the maximum glass: a press below a shorter glass is still outside it. It closes as Esc does,
        // with the close motion.
        if self.outside(x, y) {
            return Reply {
                redraw: true,
                close: self.begin_close(),
                ..Reply::IDLE
            };
        }
        if self.session.view().menu.is_some() {
            return self.menu_down(x, y, primary, now);
        }
        let Some(focus) = self.geo.hit(x, y) else {
            return Reply::IDLE;
        };
        if !primary {
            self.last_clock = now;
            let o = self.session.click(focus, true, now);
            return self.settle(o);
        }
        if let Focus::Tile(i) = focus {
            if let Some(rect) = self.geo.tile_rect(i) {
                self.drag.press(i, x, y, rect);
            }
        }
        self.pressed = Some(Press::Control(focus));
        Reply {
            redraw: true,
            ..Reply::IDLE
        }
    }

    /// A press while a menu is open: on an item it waits for the release; anywhere else the menu closes.
    fn menu_down(&mut self, x: i32, y: i32, primary: bool, now: u64) -> Reply {
        match self.geo.menu_hit(x, y).filter(|_| primary) {
            Some(item) => {
                self.pressed = Some(Press::Menu(item));
                Reply {
                    redraw: true,
                    ..Reply::IDLE
                }
            }
            None => {
                let at = self.geo.hit(x, y).unwrap_or(Focus::Field);
                self.last_clock = now;
                let o = self.session.click(at, false, now);
                self.settle(o)
            }
        }
    }

    fn mouse_up(&mut self, x: i32, y: i32, primary: bool) -> Reply {
        if !primary {
            return Reply::IDLE;
        }
        let was = self.pressed.take();
        // Read before `release` ends it: a tile dropped on its own place was dragged, so it is never a click.
        let dragged = self.drag.dragging();
        if let Some((from, to)) = self.drag.release() {
            let o = self.session.move_pin(from, to);
            return self.settle(Outcome { redraw: true, ..o });
        }
        if dragged {
            return Reply {
                redraw: true,
                ..Reply::IDLE
            };
        }
        let o = match was {
            Some(Press::Menu(i)) if self.geo.menu_hit(x, y) == Some(i) => {
                self.session.menu_click(i)
            }
            Some(Press::Control(f)) if self.geo.hit(x, y) == Some(f) => {
                let now = self.now();
                self.last_clock = now;
                self.session.click(f, false, now)
            }
            Some(_) => Outcome {
                redraw: true,
                ..Outcome::default()
            },
            None => return Reply::IDLE,
        };
        self.settle(o)
    }

    fn wheel(&mut self, delta: i32) -> Reply {
        if self.session.view().menu.is_some() {
            return Reply::IDLE;
        }
        self.wheel += delta;
        let notches = self.wheel / WHEEL_NOTCH;
        self.wheel %= WHEEL_NOTCH;
        if notches == 0 {
            return Reply::IDLE;
        }
        let o = self.session.scroll(-notches * ROWS_PER_NOTCH);
        self.settle(o)
    }

    /// The mouse capture or the focus went while a press or a drag was on: its release will not come.
    fn capture_lost(&mut self) -> Reply {
        let dragging = self.drag.cancel();
        let pressed = self.pressed.take().is_some();
        Reply {
            redraw: dragging || pressed,
            ..Reply::IDLE
        }
    }

    /// A tick of the frame clock: the open or close motion and the slides of a drag move on. The close motion's last
    /// tick closes the panel.
    fn frame(&mut self, now: i64) -> Reply {
        let moved = self.motion.tick(now);
        let sliding = self.drag.tick(now);
        if self.motion.closing() && self.motion.gone() {
            return Reply {
                close: true,
                ..Reply::IDLE
            };
        }
        // The close run of a move to another monitor is over: the window goes there and the open run starts.
        let arrived = self.arrive_if_away();
        Reply {
            redraw: moved || sliding || arrived,
            ..Reply::IDLE
        }
    }

    /// The popup's timer fired (the host killed it): the session's deadline and the caret's blink are due or not.
    fn timer(&mut self) -> Reply {
        let now = self.now();
        let fired = self.wake.fired(now);
        if fired.blink {
            self.blink_step(now);
        }
        let o = if fired.session {
            self.last_clock = now;
            self.session.timer(now)
        } else {
            Outcome::default()
        };
        self.settle(o)
    }

    /// The launcher's data changed or the clipboard answered (`Content::external_changed`).
    pub(super) fn on_external(&mut self) -> Reply {
        if self.motion.closing() {
            // The panel takes no more input while it fades: a paste that arrives now is not typed, and the data is
            // not needed by a panel that is going.
            link::take_paste();
            link::take_data();
            return Reply::IDLE;
        }
        // The app saw the cursor on another monitor: the panel follows it (its own reply: a move is no session call).
        let followed = link::take_follow().map(|at| self.follow(at));
        let mut o = Outcome::default();
        if let Some(text) = link::take_paste() {
            let now = self.now();
            self.touch(now);
            self.last_clock = now;
            o = merge(o, self.session.text(&text, &self.ports.decompose, now));
        }
        if let Some(data) = link::take_data() {
            o = merge(o, self.apply_data(data));
        }
        for (key, text) in link::take_failures() {
            o = merge(o, self.session.end_failed(&key, text));
        }
        let mut reply = self.settle(o);
        if let Some(moved) = followed {
            reply.redraw |= moved.redraw;
        }
        reply
    }

    /// The session takes what differs from what it has.
    fn apply_data(&mut self, data: Data) -> Outcome {
        let old = self.set_applied(data.clone());
        let mut o = Outcome::default();
        if !Arc::ptr_eq(&old.catalog, &data.catalog) {
            o = merge(o, self.session.set_catalog(Arc::clone(&data.catalog)));
        }
        if old.pins != data.pins {
            // A drag or a press on a tile holds tile numbers of the old list: it ends, and its release does nothing.
            // A press on another control or on a menu item holds no tile number: it stays.
            let on_tile = matches!(self.pressed, Some(Press::Control(Focus::Tile(_))));
            let held = self.drag.cancel() | (on_tile && self.pressed.take().is_some());
            o = merge(o, self.session.set_pins(data.pins.clone()));
            o.redraw |= held;
        }
        if old.recent != data.recent {
            o = merge(o, self.session.set_recent(data.recent.clone()));
        }
        if let Some((generation, hits)) = data
            .files
            .as_ref()
            .filter(|f| old.files.as_ref() != Some(f))
        {
            o = merge(o, self.session.set_files(*generation, hits.clone()));
        }
        if old.facts != data.facts {
            o = merge(o, self.session.set_facts(data.facts));
        }
        merge(o, self.apply_command_data(&old, &data))
    }

    /// The windows, the programs of the kill mode and the run words that differ from what the session has.
    fn apply_command_data(&mut self, old: &Data, data: &Data) -> Outcome {
        let mut o = Outcome::default();
        if old.windows != data.windows {
            o = merge(o, self.session.set_windows(data.windows.clone()));
        }
        if let Some(procs) = data
            .procs
            .as_ref()
            .filter(|p| old.procs.as_ref() != Some(p))
        {
            o = merge(o, self.session.set_procs(procs.clone()));
        }
        if let Some(words) = data
            .run_words
            .as_ref()
            .filter(|_| !same_arc(&old.run_words, &data.run_words))
        {
            o = merge(o, self.session.set_run_words(Arc::clone(words)));
        }
        o
    }
}

#[cfg(test)]
mod commands_tests;
#[cfg(test)]
mod tests;
