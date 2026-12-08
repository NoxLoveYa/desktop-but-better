//! What the media popover does with the pointer and the keys (docs/media-player.md 6.2), and its one-shot tick (4.3).

use dbb_win::media::Command;

use super::ease::{self, Fade};
use super::layout::Target;
use super::model::Act;
use super::rules::{self, Pending, PENDING_MS, SEEK_STEP};
use super::Media;
use crate::media::timeline::{shown_position, tick_delay_ms};
use crate::popover::{
    VK_DOWN, VK_ESCAPE, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB,
    VK_UP,
};
use crate::popup::{Event, Reply, TimerRequest};

fn closing() -> Reply {
    Reply {
        redraw: false,
        close: true,
        timer: TimerRequest::Keep,
    }
}

impl Media {
    /// The target exists now (shuffle and repeat are absent when the app does not enable them).
    pub(super) fn present(&self, t: Target) -> bool {
        let Some(snap) = &self.snap else { return false };
        match t {
            Target::Seek => self.layout.shape.seek,
            Target::Shuffle => rules::has_shuffle(snap.session()),
            Target::Repeat => rules::has_repeat(snap.session()),
            Target::Mute | Target::Volume => self.layout.shape.volume && snap.volume.is_some(),
            Target::Row(i) | Target::RowPlay(i) => i < snap.others.len(),
            _ => true,
        }
    }

    /// The target that has the plate: the hovered one, else the focused one; not the seek bar and the slider (they draw a
    /// knob), not a disabled one.
    pub(super) fn plated(&self) -> Option<Target> {
        self.hover
            .or(self.focus)
            .filter(|t| !matches!(t, Target::Seek | Target::Volume) && self.enabled(*t))
    }

    /// The plate moved to another target: its fade starts. `true` when it did (the timer must run the frames).
    pub(super) fn sync_fade(&mut self) -> bool {
        let now = self.plated();
        if now == self.lit {
            return false;
        }
        self.lit = now;
        self.fade = now.map(|target| Fade {
            target,
            since: (self.hooks.now)().ms,
        });
        self.fade.is_some()
    }

    /// Milliseconds to the next frame of a fade that is going; `None` when none is.
    fn fade_delay(&self) -> Option<u32> {
        let now = (self.hooks.now)().ms;
        self.fade.filter(|f| f.active(now)).map(|_| ease::FRAME_MS)
    }

    /// The target takes a click: it is present and not disabled (35 %, no plate, no action).
    pub(super) fn enabled(&self, t: Target) -> bool {
        let Some(snap) = &self.snap else { return false };
        let (s, live) = (snap.session(), snap.view.live);
        self.present(t)
            && match t {
                Target::Seek => rules::seekable(s, live),
                Target::Shuffle => live,
                Target::Repeat => live,
                Target::Previous => rules::can_previous(s, live),
                Target::Next => rules::can_next(s, live),
                Target::Play => rules::can_play_pause(s, live),
                Target::Mute | Target::Volume => true,
                Target::Row(_) | Target::Open => true,
                Target::RowPlay(i) => rules::can_play_pause(&snap.others[i].session, true),
            }
    }

    /// What the pointer at screen position (`x`, `y`) can act on.
    pub(super) fn hit(&self, x: i32, y: i32) -> Option<Target> {
        self.layout
            .target_at(x - self.glass.left, y - self.glass.top)
            .filter(|t| self.enabled(*t))
    }

    /// Does what a press on `target` does; `true` when it closes the popover.
    fn press(&mut self, target: Target) -> bool {
        if target == Target::Mute {
            self.toggle_mute();
            return false;
        }
        let Some(snap) = &self.snap else { return false };
        let s = snap.session();
        let act = match target {
            Target::Seek | Target::Volume | Target::Mute => return false,
            Target::Shuffle => Act::Command(rules::shuffle_command(s)),
            Target::Repeat => Act::Command(rules::repeat_command(s)),
            Target::Previous => Act::Command(Command::Previous),
            Target::Next => Act::Command(Command::Next),
            Target::Play => Act::Command(Command::PlayPause),
            Target::Row(i) => Act::Pick(snap.others[i].session.id),
            Target::RowPlay(i) => Act::CommandFor(snap.others[i].session.id, Command::PlayPause),
            Target::Open => Act::Open {
                target: snap.open_target(),
                running: snap.source.running.clone(),
            },
        };
        let closes = target == Target::Open;
        // Only an "Open" that raised or started the app gives the foreground away (nothing to do: the user's window is
        // given back as for any close).
        self.gave_foreground |= (self.hooks.act)(act) && closes;
        closes
    }

    /// `press` when the target is enabled; `Some(close)` then.
    fn press_enabled(&mut self, target: Target) -> Option<bool> {
        self.enabled(target).then(|| self.press(target))
    }

    pub(super) fn on_event(&mut self, event: Event) -> Reply {
        // Only the event that pressed "Open" gives the foreground away (a pinned popover stays open after it).
        self.gave_foreground = false;
        let mut changed = false;
        let mut force = false;
        match event {
            Event::MouseMove { x, y } => changed |= self.mouse_move(x, y),
            Event::MouseDown { x, y, primary } => changed |= self.mouse_down(x, y, primary),
            Event::MouseUp { x, y, primary } => match self.mouse_up(x, y, primary) {
                Ok(moved) => (changed, force) = (moved.0, moved.1),
                Err(reply) => return reply,
            },
            // Nobody will release the button: the press, the seek drag and the volume drag end here, the seek is not sent.
            Event::CaptureLost => {
                changed |= self.pressed.take().is_some()
                    | self.drag.take().is_some()
                    | std::mem::take(&mut self.vdrag);
                force = true;
            }
            Event::Wheel { x, y, delta } => changed |= self.volume_wheel(x, y, delta),
            Event::Key(vk) => match self.key(vk) {
                Ok(moved) => (changed, force) = (moved, moved),
                Err(reply) => return reply,
            },
            Event::Char(c) => {
                changed |= match c {
                    's' | 'S' => self.press_enabled(Target::Shuffle).is_some(),
                    'r' | 'R' => self.press_enabled(Target::Repeat).is_some(),
                    'm' | 'M' => self.enabled(Target::Mute) && self.toggle_mute(),
                    _ => false,
                };
            }
            Event::Timer => {
                // A frame of a fade is not a tick of the timeline (the idle counter counts those).
                if std::mem::take(&mut self.tick_timer) {
                    (self.hooks.act)(Act::Tick);
                }
                let now = (self.hooks.now)();
                self.pending = self.pending.filter(|p| now.ms < p.until);
                (changed, force) = (true, true);
            }
            // Not opted in (`wants_middle`, `wants_alt_keys`): never delivered.
            Event::MiddleDown { .. }
            | Event::MiddleUp { .. }
            | Event::AltUp
            | Event::Frame { .. }
            | Event::KeyRepeat(_) => {}
        }
        if self.sync_fade() {
            (changed, force) = (true, true);
        }
        Reply {
            redraw: changed,
            close: false,
            timer: self.timer(force),
        }
    }

    /// The pointer moved: a drag follows it, the hover moves to what is under it. `true` when something changed.
    fn mouse_move(&mut self, x: i32, y: i32) -> bool {
        let mut changed = self.drag.is_some() && self.drag_to(x);
        changed |= self.vdrag && self.volume_drag_to(x);
        let hit = self.hit(x, y);
        if hit != self.hover {
            self.hover = hit;
            changed = true;
        }
        changed
    }

    /// A button went down: the target under the pointer is pressed; the seek bar and the slider start a drag.
    fn mouse_down(&mut self, x: i32, y: i32, primary: bool) -> bool {
        let before = self.pressed;
        self.pressed = self.hit(x, y).filter(|_| primary);
        let mut changed = self.pressed.is_some() || before.is_some();
        match self.pressed {
            Some(Target::Seek) => {
                self.focus = Some(Target::Seek);
                self.drag = None;
                self.drag_to(x);
                changed = true;
            }
            Some(Target::Volume) => {
                self.focus = Some(Target::Volume);
                self.vdrag = true;
                self.volume_drag_to(x);
                changed = true;
            }
            _ => {}
        }
        changed
    }

    /// A button went up: a drag ends (the seek is sent), the pressed target is clicked when the pointer is still on it.
    /// `Ok((changed, force))`, or `Err(reply)` when the click closes the popover.
    fn mouse_up(&mut self, x: i32, y: i32, primary: bool) -> Result<(bool, bool), Reply> {
        let (mut changed, mut force) = (false, false);
        if primary && self.vdrag {
            self.vdrag = false;
            changed = true;
        }
        if primary && self.drag.is_some() {
            self.finish_drag();
            (changed, force) = (true, true);
        }
        if let Some(pressed) = self.pressed.take() {
            changed = true;
            if primary && self.hit(x, y) == Some(pressed) && self.press(pressed) {
                return Err(closing());
            }
        }
        Ok((changed, force))
    }

    /// A key: `Ok(changed)` to go on with the reply built from it, `Err(reply)` to answer at once (close).
    fn key(&mut self, vk: u32) -> Result<bool, Reply> {
        if self.focus == Some(Target::Volume)
            && !matches!(vk, VK_ESCAPE | VK_TAB | VK_RETURN | VK_SPACE)
        {
            if let Some(changed) = self.volume_key(vk) {
                return Ok(changed);
            }
        }
        match vk {
            // Esc during a drag cancels it (the volume stays where the pointer put it); the popover stays.
            VK_ESCAPE if self.vdrag => Ok(std::mem::take(&mut self.vdrag)),
            VK_ESCAPE if self.drag.take().is_some() => Ok(true),
            VK_ESCAPE => Err(closing()),
            VK_TAB => Ok(self.walk((self.hooks.shift)())),
            VK_UP | VK_DOWN => Ok(self.walk_rows(vk == VK_DOWN)),
            VK_RETURN | VK_SPACE => self.press_focus(vk == VK_SPACE),
            VK_LEFT => Ok(self.seek_by(-SEEK_STEP)),
            VK_RIGHT => Ok(self.seek_by(SEEK_STEP)),
            VK_HOME => Ok(self.seek_home()),
            VK_PRIOR => Ok(self.press_enabled(Target::Previous).is_some()),
            VK_NEXT => Ok(self.press_enabled(Target::Next).is_some()),
            _ => Ok(false),
        }
    }

    /// Enter or Space: the focused control is pressed; Space with nothing (or the seek bar) focused plays or pauses.
    fn press_focus(&mut self, space: bool) -> Result<bool, Reply> {
        let target = match self.focus {
            Some(t) if !matches!(t, Target::Seek | Target::Volume) => t,
            _ if space => Target::Play,
            _ => return Ok(false),
        };
        match self.press_enabled(target) {
            Some(true) => Err(closing()),
            Some(false) => Ok(true),
            None => Ok(false),
        }
    }

    /// Tab (or Shift+Tab): seek, shuffle, previous, play, next, repeat, the speaker, the slider, the rows, the open row.
    /// Absent and disabled controls are skipped.
    fn walk(&mut self, back: bool) -> bool {
        let rows = self.snap.as_ref().map_or(0, |s| s.others.len());
        let list: Vec<Target> = [
            Target::Seek,
            Target::Shuffle,
            Target::Previous,
            Target::Play,
            Target::Next,
            Target::Repeat,
            Target::Mute,
            Target::Volume,
        ]
        .into_iter()
        .chain((0..rows).map(Target::Row))
        .chain([Target::Open])
        .filter(|t| self.enabled(*t))
        .collect();
        let len = list.len();
        if len == 0 {
            return false;
        }
        let at = self.focus.and_then(|f| list.iter().position(|t| *t == f));
        let next = match (at, back) {
            (None, false) => 0,
            (None, true) => len - 1,
            (Some(i), false) => (i + 1) % len,
            (Some(i), true) => (i + len - 1) % len,
        };
        self.focus = Some(list[next]);
        true
    }

    /// Up and Down walk the "Other players" rows (no wrap).
    fn walk_rows(&mut self, down: bool) -> bool {
        let rows = self.snap.as_ref().map_or(0, |s| s.others.len());
        if rows == 0 {
            return false;
        }
        let at = match self.focus {
            Some(Target::Row(i)) => Some(i),
            _ => None,
        };
        let next = match (at, down) {
            (None, true) => 0,
            (None, false) => rows - 1,
            (Some(i), true) => (i + 1).min(rows - 1),
            (Some(i), false) => i.saturating_sub(1),
        };
        let focus = Some(Target::Row(next));
        std::mem::replace(&mut self.focus, focus) != focus
    }

    // --- seeking ---------------------------------------------------------------------------------------------------

    /// The position to show (ticks) with its timeline: the knob while dragged, a seek not answered yet, else the
    /// extrapolated one. `None` without a timeline that has a length.
    pub(super) fn shown_ticks(&self) -> Option<(dbb_win::media::Timeline, i64)> {
        let s = self.snap.as_ref()?.session();
        let t = s.timeline?;
        if !crate::media::timeline::has_length(&t) {
            return None;
        }
        let now = (self.hooks.now)();
        let ticks = if let Some(fraction) = self.drag {
            rules::seek_ticks(&t, fraction)
        } else if let Some(p) = self.pending.filter(|p| now.ms < p.until) {
            p.ticks
        } else {
            shown_position(&t, s.status, s.rate, now.utc)
        };
        Some((t, ticks))
    }

    /// The knob goes to screen column `x`. `true` when it moved.
    fn drag_to(&mut self, x: i32) -> bool {
        let tr = self.layout.track;
        let fraction = rules::fraction_at(x - self.glass.left, tr.x, tr.w);
        self.drag.replace(fraction) != Some(fraction)
    }

    /// The knob is let go: the seek is sent.
    fn finish_drag(&mut self) {
        let Some(fraction) = self.drag.take() else {
            return;
        };
        if let Some(t) = self.snap.as_ref().and_then(|s| s.session().timeline) {
            self.send_seek(rules::seek_ticks(&t, fraction));
        }
    }

    fn send_seek(&mut self, ticks: i64) {
        let Some(from) = self.snap.as_ref().and_then(|s| s.session().timeline) else {
            return;
        };
        (self.hooks.act)(Act::Command(Command::Seek(ticks)));
        self.pending = Some(Pending {
            ticks,
            until: (self.hooks.now)().ms + PENDING_MS,
            from,
        });
    }

    /// Left and Right: `delta` ticks from the shown position (seekable only).
    fn seek_by(&mut self, delta: i64) -> bool {
        if !self.enabled(Target::Seek) {
            return false;
        }
        let Some((t, ticks)) = self.shown_ticks() else {
            return false;
        };
        self.send_seek(t.clamp_seek(ticks.saturating_add(delta)));
        true
    }

    /// Home: back to the start (seekable only).
    fn seek_home(&mut self) -> bool {
        if !self.enabled(Target::Seek) {
            return false;
        }
        let Some((t, _)) = self.shown_ticks() else {
            return false;
        };
        self.send_seek(t.clamp_seek(t.start));
        true
    }

    // --- the tick --------------------------------------------------------------------------------------------------

    /// Milliseconds until the picture changes (the next second of the elapsed time, 2 px of the fill, or the end of a
    /// pending seek); `None`: nothing moves (closed, paused, no length, a drag in progress).
    pub(super) fn tick_delay(&self) -> Option<u32> {
        if !self.open || self.hidden {
            return None;
        }
        let s = self.snap.as_ref()?.session();
        let now = (self.hooks.now)();
        let tick = match (&s.timeline, self.drag) {
            (Some(t), None) => tick_delay_ms(t, s.status, s.rate, now.utc, self.layout.track.w),
            _ => None,
        };
        let pending = self
            .pending
            .map(|p| p.until.saturating_sub(now.ms).max(1) as u32);
        match (tick, pending) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// The timer request after a change: the one-shot is armed when something moves and was not armed (or `force`: the
    /// state it was computed from changed), cancelled when nothing moves any more.
    pub(super) fn timer(&mut self, force: bool) -> TimerRequest {
        let (tick, fade) = (self.tick_delay(), self.fade_delay());
        let delay = match (tick, fade) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        match delay {
            Some(ms) if force || !self.armed => {
                self.armed = true;
                self.tick_timer = tick.is_some() && fade.is_none();
                TimerRequest::Arm(ms)
            }
            Some(_) => TimerRequest::Keep,
            None if self.armed => {
                self.armed = false;
                TimerRequest::Cancel
            }
            None => TimerRequest::Keep,
        }
    }
}
