//! `impl Host`: building, showing, pinning and closing a popup's windows.

use std::time::Instant;

use dbb_win::backdrop::Rect;
use windows::Win32::{
    Foundation::HWND,
    UI::{Input::KeyboardAndMouse::SetCapture, WindowsAndMessaging::GetForegroundWindow},
};

use super::{
    dispatch::{foreground_now, holds_capture, hwnd, release_capture_of, restore_foreground},
    handle::{cancel_tracking, forget_messages_of},
    options::{glass_step, start_alt_keys, stop_alt_keys, GlassStep},
    pin::{self, Mode},
    pool, screen,
    text::CaretTracker,
    window::{
        feed, input_proc, park_windows, rounded_spans, set_glass_visible, store_closed,
        take_parked, Gone,
    },
    CloseReason, Content, Context, Host, Plan, Timer, TimerRequest, CLASS_INPUT, HANDOVER,
};
use crate::glass_window::{GlassWindow, PopupSpec};

mod motion;
mod pinning;

/// The windows of a popup and the size each keeps (`Host::make_windows`).
type Made = (Vec<GlassWindow>, Vec<(i32, i32)>);

impl Host {
    /// `handover`: the window the previous popup left to return to (its pick opened this one), taken by `open`.
    /// `fullscreen`: a pinned popup on one of these devices starts hidden (nothing is shown over the fullscreen app).
    pub(super) fn build(
        ctx: &Context<'_>,
        mut content: Box<dyn Content>,
        handover: Option<isize>,
        mode: Mode,
        fullscreen: &[String],
    ) -> Result<Self, String> {
        let plans = content.plan();
        let first = plans
            .first()
            .ok_or("popup: the content has no window")?
            .outer();
        let n = content.max_levels().max(plans.len()).max(1);
        let active = !mode.is_pinned();
        // The window of each level, in buckets (`pool`): a level that is not planned yet has the first one's size.
        let wanted: Vec<Rect> = (0..n)
            .map(|i| pool::bucketed(plans.get(i).map_or(first, Plan::outer)))
            .collect();
        let sizes: Vec<(i32, i32)> = wanted.iter().map(|r| pool::size_of(*r)).collect();
        // Windows of closed popups first: each has a source whose session is already paid for.
        let parked = take_parked(&sizes, Self::device_of(&plans).as_deref());
        let (windows, floors) = Self::make_windows(ctx, &wanted, &sizes, parked, active)?;
        // The window the previous popup left to return to (its pick opened this one), else the foreground now. A pinned
        // popup takes nothing, so has nothing to return.
        let previous = if active {
            handover.unwrap_or_else(foreground_now)
        } else {
            0
        };
        let mut host = Host {
            content,
            visible: vec![false; n],
            windows,
            floors,
            plans: Vec::new(),
            look: ctx.look,
            previous,
            timer: Timer::default(),
            captured: false,
            mode,
            hidden: false,
            tracking: false,
            veiled: false,
            pacer: None,
            no_clock: false,
            caret: CaretTracker::default(),
        };
        host.hidden =
            mode.is_pinned() && Host::device_of(&plans).is_some_and(|d| fullscreen.contains(&d));
        // Before the first message of the windows can come: the first window's key messages already follow the option.
        if active && host.content.wants_alt_keys() {
            start_alt_keys(host.windows[0].input_hwnd());
        }
        host.sync(plans);
        let timer = host.content.opened();
        host.apply_timer(timer);
        host.follow_content();
        if host.hidden {
            // Opened under a fullscreen app: nothing is on screen, so nothing runs for it.
            let timer = host.content.visibility(false);
            host.apply_timer(timer);
            host.follow_content();
        }
        if mode.captures_at_open(host.content.holds_mouse()) {
            host.capture();
        }
        Ok(host)
    }

    /// The window of each level (`wanted`, `sizes`): a parked one when there is one, else a new one. With the size each
    /// keeps (`floors`). When a window cannot be made, what was taken waits for the next popup instead of being lost.
    fn make_windows(
        ctx: &Context<'_>,
        wanted: &[Rect],
        sizes: &[(i32, i32)],
        mut parked: Vec<Option<GlassWindow>>,
        active: bool,
    ) -> Result<Made, String> {
        let n = wanted.len();
        let mut windows = Vec::with_capacity(n);
        let mut floors = Vec::with_capacity(n);
        for (i, rect) in wanted.iter().enumerate() {
            // A pinned popup never activates until it is clicked (`engage`).
            let activatable = i == 0 && active;
            // A parked window whose source ended meanwhile (the capture closed) has nothing to keep: a new one takes its place.
            let window = match parked[i].take().filter(GlassWindow::has_source) {
                Some(mut window) => {
                    window.set_activatable(activatable);
                    // A window that is a little larger than the popup needs keeps its size (no new session).
                    let have = pool::size_of(window.rect());
                    floors.push(if pool::fits(have, sizes[i]) {
                        have
                    } else {
                        (0, 0)
                    });
                    Ok(window)
                }
                None => {
                    floors.push((0, 0));
                    GlassWindow::new_popup(
                        ctx.host,
                        &PopupSpec {
                            input_class: CLASS_INPUT,
                            input_proc,
                            activatable,
                        },
                        *rect,
                    )
                }
            };
            match window {
                Ok(window) => windows.push(window),
                Err(e) => {
                    // What was taken waits for the next popup instead of being lost.
                    park_windows(
                        windows
                            .into_iter()
                            .chain(parked.into_iter().flatten())
                            .collect(),
                        &|_| false,
                        None,
                    );
                    return Err(e);
                }
            }
        }
        Ok((windows, floors))
    }

    /// The first window owns the mouse; released by `release` or `close`.
    fn capture(&mut self) {
        // SAFETY: our window.
        unsafe { SetCapture(hwnd(self.windows[0].input_hwnd())) };
        self.captured = true;
    }

    /// The popup holds the mouse capture all its life (`Content::holds_mouse`).
    pub(super) fn holds_mouse(&self) -> bool {
        self.content.holds_mouse()
    }

    /// This popup's first window has the mouse capture now (not just "it was taken once").
    pub(super) fn has_capture(&self) -> bool {
        holds_capture(self.windows[0].input_hwnd())
    }

    /// Lets go of the capture, only if it is still this popup's: another window may hold it by now (a menu, a drag).
    fn release(&mut self) {
        if self.captured {
            release_capture_of(self.windows[0].input_hwnd());
            self.captured = false;
        }
    }

    /// One of the popup's windows is `window` (an input window or a visible one).
    pub(super) fn owns(&self, window: isize) -> bool {
        window != 0
            && self
                .windows
                .iter()
                .any(|w| w.hwnd() == window || w.input_hwnd() == window)
    }

    /// The monitor (`\\.\DISPLAY1`) the popup is on, by the middle of its first glass. `None`: on no monitor.
    pub(super) fn device(&self) -> Option<String> {
        Self::device_of(&self.plans)
    }

    fn device_of(plans: &[Plan]) -> Option<String> {
        let glass = plans.first()?.glass;
        screen::device_at(
            (glass.left + glass.right) / 2,
            (glass.top + glass.bottom) / 2,
        )
    }

    /// A pinned popup goes off the screen (a fullscreen app on its monitor) or comes back.
    pub(super) fn set_hidden(&mut self, hidden: bool) {
        if self.hidden == hidden {
            return;
        }
        self.hidden = hidden;
        // Before the windows come back, so a content that was told to stop is asked for its data again first.
        let timer = self.content.visibility(!hidden);
        self.apply_timer(timer);
        if hidden {
            for (window, visible) in self.windows.iter_mut().zip(&mut self.visible) {
                if *visible {
                    window.hide_popup();
                    *visible = false;
                }
            }
            self.release();
            self.tracking = false;
        } else {
            // Back where it is, in the plans it had.
            let plans = std::mem::take(&mut self.plans);
            self.sync(plans);
        }
        self.follow_content();
    }

    /// Puts the windows where `plans` says, paints them and shows the ones that are new. Hides the ones past the end.
    pub(super) fn sync(&mut self, plans: Vec<Plan>) {
        if self.hidden {
            // Nothing is on screen (a fullscreen app): drawn when it comes back (`set_hidden`).
            self.plans = plans;
            return;
        }
        let n = plans.len().min(self.windows.len());
        let refracts = self.content.refracts();
        let was_veiled = self.veiled;
        self.veiled = self.content.glass_hidden();
        for (i, plan) in plans.iter().take(n).enumerate() {
            // The window is the glass and its film grown to whole buckets: a new size of the glass inside the bucket
            // changes nothing under the source (no new session, no new swap chain).
            let outer = pool::bucketed(plan.outer());
            let size = pool::window_size(pool::size_of(outer), self.floors[i]);
            self.floors[i] = size;
            let outer = Rect {
                right: outer.left + size.0,
                bottom: outer.top + size.1,
                ..outer
            };
            let moved = self.plans.get(i) != Some(plan);
            let window = &mut self.windows[i];
            window.set_look(self.look);
            if let Err(e) = window.move_to(outer) {
                log::warn!("popup: move_to: {e}");
            }
            // The monitor (and the fullscreen app on it) of a window that is new or moved; before the draw, so a source
            // for the right monitor starts when the window shows.
            if moved {
                feed(window, plan.glass, refracts);
            }
            let spans = rounded_spans(
                plan.glass.width(),
                plan.glass.height(),
                plan.radius,
                plan.margin,
            );
            if let Err(e) = window.set_input(&spans) {
                log::warn!("popup: set_input: {e}");
            }
            let step = glass_step(was_veiled, self.veiled, self.visible[i]);
            if matches!(step, GlassStep::Draw | GlassStep::Reveal) {
                // The look in use: with the scheme of the backdrop while refraction follows it.
                let look = *window.look();
                self.content.paint(i, window, plan.glass_in_window(), &look);
                window.draw();
            }
            match step {
                GlassStep::Reveal => set_glass_visible(window, true),
                GlassStep::Hide => set_glass_visible(window, false),
                GlassStep::Draw | GlassStep::Skip => {}
            }
            if !self.visible[i] && !self.hidden {
                let activate = i == 0 && !self.mode.is_pinned();
                let taken = window.show_popup(activate);
                if !taken {
                    log::warn!("popup: the foreground was not given to the popup, not even by the whole ladder (plain call, attach, keys); keyboard input will not reach it");
                }
                self.visible[i] = true;
                if activate {
                    self.content.foreground_result(taken);
                }
            }
        }
        for i in n..self.windows.len() {
            if self.visible[i] {
                self.windows[i].hide_popup();
                self.visible[i] = false;
            }
        }
        self.plans = plans;
        // After every redraw the content says where it is typing (`Content::caret`).
        self.place_caret();
    }

    /// The facts changed: every window takes the monitor it is on, the fullscreen state and the setting again.
    pub(super) fn feed_all(&mut self) {
        let refracts = self.content.refracts();
        for (i, window) in self.windows.iter_mut().enumerate() {
            if let Some(plan) = self.plans.get(i).or(self.plans.first()) {
                feed(window, plan.glass, refracts);
            }
        }
        self.after_backdrop();
    }

    /// A source woke the thread, a deadline passed or the facts changed: when that moved the scheme a window is drawn
    /// with (the backdrop's luma, or back to the app's after a fall back to option B) the content is drawn again.
    pub(super) fn after_backdrop(&mut self) {
        // Every window's flag is taken (not `any`, which stops at the first).
        let mut changed = false;
        for window in &mut self.windows {
            changed |= window.take_look_changed();
        }
        if changed {
            self.repaint();
        }
    }

    /// The content again for the plans it has, with the look each window is drawn with now. Nothing moves.
    fn repaint(&mut self) {
        // A popup that is off the screen or whose glass is hidden draws when it shows.
        if self.hidden || self.veiled {
            return;
        }
        for (i, plan) in self.plans.iter().enumerate().take(self.windows.len()) {
            if !self.visible[i] {
                continue;
            }
            let window = &mut self.windows[i];
            let look = *window.look();
            self.content.paint(i, window, plan.glass_in_window(), &look);
            window.draw();
        }
    }

    /// The earliest deadline of the refraction of this popup's windows.
    pub(super) fn backdrop_deadline(&self) -> Option<Instant> {
        self.windows
            .iter()
            .filter_map(GlassWindow::backdrop_deadline)
            .min()
    }

    pub(super) fn over_glass(&self, x: i32, y: i32) -> bool {
        self.plans.iter().any(|p| {
            x >= p.glass.left && x < p.glass.right && y >= p.glass.top && y < p.glass.bottom
        })
    }

    /// One of the popup's own windows is the foreground window.
    pub(super) fn foreground_is_ours(&self) -> bool {
        // SAFETY: a plain call.
        let fg = unsafe { GetForegroundWindow() }.0 as isize;
        fg != 0
            && self
                .windows
                .iter()
                .any(|w| w.hwnd() == fg || w.input_hwnd() == fg)
    }

    /// The window the timer runs on.
    pub(super) fn timer_window(&self) -> HWND {
        hwnd(self.windows[0].input_hwnd())
    }

    pub(super) fn apply_timer(&mut self, request: TimerRequest) {
        let window = self.timer_window();
        match request {
            TimerRequest::Keep => {}
            TimerRequest::Cancel => self.timer.kill(window),
            TimerRequest::Arm(ms) => self.timer.arm(window, ms),
        }
    }

    /// Releases everything, returns the foreground and tells the content. The host is already out of `HOST`.
    pub(super) fn close(mut self, reason: CloseReason) {
        let window = self.timer_window();
        self.timer.kill(window);
        self.end_motion_and_text();
        self.release();
        stop_alt_keys(self.windows[0].input_hwnd());
        // A pick that opens another popup at once keeps the foreground away from the user's window (it would flip
        // there and straight back): the next popup takes over the window to return to.
        let handed_over = reason == CloseReason::Content && self.content.hands_over();
        if handed_over {
            HANDOVER.with(|h| h.set(Some((self.previous, Instant::now()))));
        }
        // Back to the window the user had, but only if nobody else took the foreground since (a click on another
        // program is the user's choice and stays). A pinned popup that was not clicked never took it.
        // SAFETY: a plain call.
        let nobody_in_front = unsafe { GetForegroundWindow() }.0.is_null();
        // A pick that hands the foreground to an app (its tray menu) is not given back: the app takes it itself, and a
        // restore here would run between its grant and its `SetForegroundWindow`, or after it.
        let to_app = reason == CloseReason::Content && self.content.gives_foreground();
        // The user went to another program (a press on its window, the activation left us): never given back, however
        // little of the foreground change is visible yet.
        let away = reason == CloseReason::Away;
        let announce = self.content.announces_close();
        if pin::should_restore(
            self.previous,
            handed_over,
            to_app,
            away,
            self.foreground_is_ours(),
            nobody_in_front,
        ) {
            restore_foreground(self.previous);
        }
        let mut content = std::mem::replace(&mut self.content, Box::new(Gone));
        // A source that was waiting for a frame leaves its deadline behind: the app sets its timer again (a menu that
        // closes before its first frame cancels the start with its windows, and no timer stays armed for it).
        let waiting = self.backdrop_deadline().is_some();
        let device = self.device();
        let windows = std::mem::take(&mut self.windows);
        let visible = std::mem::take(&mut self.visible);
        if self.tracking {
            if let Some(first) = windows.first() {
                cancel_tracking(first.input_hwnd());
            }
        }
        // Our windows come off the screen first (a plain hide each), then the pick is reported: a content that hands the
        // foreground to an app (its grant and its posts) must come last, with nothing of ours left that could take it back.
        // Nothing slow stands between the click and the app hearing of it: the pool, the hook threads and the destroying of
        // windows follow the report.
        let closed = pool::close_and_report(
            windows,
            &|i| visible.get(i).copied().unwrap_or(false),
            |ids| {
                forget_messages_of(ids);
                content.closed(reason);
            },
        );
        // The windows that hold a session wait for the next popup; the others go.
        let parked = store_closed(closed, device);
        if waiting || parked {
            // The app sets its one deadline timer again: a parked window is released after `pool::KEEP`.
            crate::msgs::post_backdrop();
        }
        if announce {
            crate::msgs::post_popup_closed();
        }
    }
}
