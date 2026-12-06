//! The media popover (docs/media-player.md 6): the app's name and the pin, the cover, the title, artist and album, the seek
//! bar with the times, the transport row, the "Other players" and the "Open <app>" row.
//!
//! ```text
//! layout.rs   the boxes at any scale, what lies under the pointer
//! rules.rs    what a session allows (disabled states), the seek arithmetic
//! model.rs    what is read from `crate::media` and what is asked of it (`Hooks`, replaced in the tests)
//! input.rs    pointer, keys, the seek drag, the one-shot tick
//! paint.rs    the glass, the plate, the header, the cover, the texts and the seek bar
//! controls.rs the transport row, the "Other players" list, the open row
//! images.rs   what each image slot holds; the cover, the app icon or the note in a box
//! slots.rs    the slots of the window's content model
//! ```
//!
//! Nothing runs while the popover is closed. Open, it follows `WM_APP_MEDIA` through `external_changed` (the app calls
//! `popup::content_changed` when something shown changed) and has one timer: a one-shot re-armed with the model's
//! `tick_delay_ms`, only while the shown session plays, has a timeline and no seek drag is in progress (docs 4.3). The
//! popover asks the worker for the timeline and the large cover while it is open and for nothing when it closes, or while
//! a pinned one is off the screen under a fullscreen app (`Content::visibility`, which also stops the tick).

use dbb_glass::RectF;
use dbb_win::backdrop::Rect;

use super::{fit_dpi, pin::Pinnable, plan as plan_of, IRect};
use crate::glass_window::{GlassWindow, Look};
use crate::menu::style::{self, px, Hc};
use crate::popup::{place, Anchor, CloseReason, Content, Event, Plan, Reply, TimerRequest};

mod controls;
mod ease;
mod images;
mod input;
mod layout;
mod model;
mod paint;
mod rules;
mod slots;
mod volume;

use ease::Fade;
use layout::{Layout, Shape, Target, COVER};
use model::{Act, Hooks, Snap};
use rules::Pending;

pub struct Media {
    snap: Option<Snap>,
    layout: Layout,
    anchor: Anchor,
    work: Rect,
    /// The glass rectangle on the screen.
    glass: Rect,
    /// The scale in use, and the one the popover was asked for (`dpi` shrinks to fit the work area when rows are added).
    dpi: u32,
    base_dpi: u32,
    hc: Hc,
    hover: Option<Target>,
    focus: Option<Target>,
    /// The target a press went down on (a click needs the release on it).
    pressed: Option<Target>,
    /// The seek knob is held: the part of the track (0.0 to 1.0) it is at.
    drag: Option<f32>,
    /// The volume slider is held (it follows the pointer, which the popup has captured).
    vdrag: bool,
    /// Adds up the small steps of a precision wheel over the volume row.
    wheel: crate::volume::Wheel,
    /// The plate under the lit target is fading in (`ease`); the target the last paint had the plate under.
    fade: Option<Fade>,
    lit: Option<Target>,
    /// The armed one-shot is due for the timeline tick (not only for a fade frame).
    tick_timer: bool,
    pending: Option<Pending>,
    /// The event in hand pressed "Open <app>": the app is raised or started and the popup must not give the foreground back
    /// to the window the user had ([`Content::gives_foreground`]).
    gave_foreground: bool,
    /// Between `opened` and `closed`.
    open: bool,
    /// Pinned and off the screen (a fullscreen app on its monitor, `Content::visibility`): no timeline, no cover, no tick.
    hidden: bool,
    /// The one-shot timer is armed.
    armed: bool,
    /// What each image slot holds.
    pics: Vec<Option<images::Pic>>,
    hooks: Hooks,
}

/// The scale to use, the layout and the glass rectangle for `shape`.
fn geometry(anchor: Anchor, work: Rect, base: u32, shape: Shape) -> (u32, Layout, Rect) {
    let first = Layout::new(base, shape);
    let dpi = fit_dpi(base, (first.w, first.h), work);
    let layout = if dpi == base {
        first
    } else {
        Layout::new(dpi, shape)
    };
    let glass = place::place(
        anchor,
        (layout.w, layout.h),
        work,
        px(style::ANCHOR_GAP, dpi),
    );
    (dpi, layout, glass)
}

impl Media {
    /// The popover under `anchor` on the monitor with work area `work`, showing what plays now.
    pub fn new(anchor: Anchor, work: Rect, dpi: u32) -> Self {
        Self::with(anchor, work, dpi, Hooks::live())
    }

    fn with(anchor: Anchor, work: Rect, dpi: u32, hooks: Hooks) -> Self {
        let snap = (hooks.read)();
        let (used, layout, glass) = geometry(anchor, work, dpi, Shape::of(snap.as_ref()));
        Self {
            snap,
            layout,
            anchor,
            work,
            glass,
            dpi: used,
            base_dpi: dpi,
            hc: style::system_hc(),
            hover: None,
            focus: None,
            pressed: None,
            drag: None,
            vdrag: false,
            wheel: crate::volume::Wheel::default(),
            fade: None,
            lit: None,
            tick_timer: false,
            pending: None,
            gave_foreground: false,
            open: false,
            hidden: false,
            armed: false,
            pics: Vec::new(),
            hooks,
        }
    }

    /// The large cover's box in physical pixels at the scale in use.
    fn cover_px(&self) -> u32 {
        px(COVER, self.dpi).max(1) as u32
    }

    /// Reads the model again and says what to do: close when nothing is shown, redraw when something shown changed.
    fn reread(&mut self) -> Reply {
        let Some(new) = (self.hooks.read)() else {
            // Nothing is shown any more: there is nothing left to control.
            return Reply {
                redraw: false,
                close: true,
                timer: TimerRequest::Keep,
            };
        };
        if self.snap.as_ref() == Some(&new) {
            return Reply::IDLE;
        }
        let old = self.snap.replace(new);
        self.after_change(old.as_ref());
        Reply {
            redraw: true,
            close: false,
            timer: self.timer(true),
        }
    }

    /// What follows from a new state: a drag or a pending seek on another session or track ends, the focus leaves what is
    /// gone, the volume watcher follows the shown app, and the popover takes the size its shape asks for (the number of
    /// rows, the cover's aspect, the rows of text, the seek band and the volume row that are there).
    fn after_change(&mut self, old: Option<&Snap>) {
        let id = |s: Option<&Snap>| s.map(|s| s.session().id);
        if id(old) != id(self.snap.as_ref()) {
            self.drag = None;
            self.vdrag = false;
            self.pending = None;
            self.hover = None;
            self.pressed = None;
        }
        // The target is the session's app and the window model's view of it (`Source::running`): either one moves it.
        let volume = |s: Option<&Snap>| s.map(Snap::volume_target);
        if id(old) != id(self.snap.as_ref()) || volume(old) != volume(self.snap.as_ref()) {
            self.watch_volume();
        }
        let timeline = self.snap.as_ref().and_then(|s| s.session().timeline);
        if self.pending.is_some_and(|p| timeline != Some(p.from)) {
            self.pending = None;
        }
        let shape = Shape::of(self.snap.as_ref());
        if shape != self.layout.shape {
            let (dpi, layout, glass) = geometry(self.anchor, self.work, self.base_dpi, shape);
            let scaled = dpi != self.dpi;
            (self.dpi, self.layout, self.glass) = (dpi, layout, glass);
            self.hover = None;
            self.pressed = None;
            if scaled && self.open && !self.hidden {
                (self.hooks.act)(Act::CoverPx(Some(self.cover_px())));
            }
        }
        if !shape.seek {
            self.drag = None;
        }
        if !shape.volume {
            self.vdrag = false;
        }
        if self.focus.is_some_and(|t| !self.present(t)) {
            self.focus = None;
        }
        self.sync_fade();
    }

    /// Points the volume watcher at the shown app while the popover is on screen (`None` when nothing is shown).
    fn watch_volume(&mut self) {
        if self.open && !self.hidden {
            let target = self.snap.as_ref().map(Snap::volume_target);
            (self.hooks.act)(Act::Volume(target));
        }
    }
}

impl Content for Media {
    fn max_levels(&self) -> usize {
        1
    }

    fn plan(&mut self) -> Vec<Plan> {
        vec![plan_of(self.glass, self.dpi)]
    }

    fn paint(&mut self, level: usize, win: &mut GlassWindow, glass: RectF, look: &Look) {
        if level == 0 {
            self.paint_all(win, glass, look);
        }
    }

    fn event(&mut self, event: Event) -> Reply {
        self.on_event(event)
    }

    /// The media state changed: the popover follows (a track change redraws in place) and closes when nothing is shown.
    fn external_changed(&mut self) -> Reply {
        self.reread()
    }

    /// The app pumped the shared icon cache (`App::on_icons`; a real time change comes the same way): the icons that
    /// arrived are drawn.
    fn time_changed(&mut self) -> Reply {
        Reply {
            redraw: true,
            close: false,
            timer: TimerRequest::Keep,
        }
    }

    /// "Open <app>" raised or started the app: it keeps the foreground (a restore to the user's window would undo the raise).
    fn gives_foreground(&self) -> bool {
        self.gave_foreground
    }

    /// On screen: the worker reads the timeline and the large cover from now on, and the tick starts when it applies.
    fn opened(&mut self) -> TimerRequest {
        self.open = true;
        (self.hooks.act)(Act::Timeline(true));
        (self.hooks.act)(Act::CoverPx(Some(self.cover_px())));
        self.watch_volume();
        self.timer(true)
    }

    /// Off the screen under a fullscreen app: the worker stops reading the timeline and the large cover and the tick
    /// stops; back on screen, both start again (the position is extrapolated from the timeline, so it is right at once).
    fn visibility(&mut self, shown: bool) -> TimerRequest {
        if !self.open || self.hidden == !shown {
            return TimerRequest::Keep;
        }
        self.hidden = !shown;
        (self.hooks.act)(Act::Timeline(shown));
        (self.hooks.act)(Act::CoverPx(shown.then(|| self.cover_px())));
        if shown {
            self.watch_volume();
        } else {
            (self.hooks.act)(Act::Volume(None));
        }
        self.timer(true)
    }

    fn closed(&mut self, _: CloseReason) {
        // The host asked `gives_foreground` before it told us: the flag is of this close only.
        self.gave_foreground = false;
        if std::mem::take(&mut self.open) {
            (self.hooks.act)(Act::Timeline(false));
            (self.hooks.act)(Act::CoverPx(None));
            (self.hooks.act)(Act::Volume(None));
        }
        self.armed = false;
        self.vdrag = false;
    }
}

impl Pinnable for Media {
    fn id(&self) -> &'static str {
        "media"
    }

    fn pin_rect(&self) -> IRect {
        self.layout.pin
    }

    /// A pinned popover stays open after an "Open": the foreground it left to the app is not a close's.
    fn kept_open(&mut self) {
        self.gave_foreground = false;
    }
}

#[cfg(test)]
mod tests;
