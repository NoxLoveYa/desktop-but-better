//! The Sound popover (docs/visual-design.md 4, docs/audio-items.md 3): a mute button, a slider with the level in percent,
//! the current output (it opens a short list of the other outputs and switches the default), one slider per app that
//! plays sound, and the links to Windows' volume mixer and Sound settings.
//!
//! ```text
//! devices.rs  the outputs: sort, cap, hidden, the list's rows, the optimistic switch, fit_rows (pure)
//! apps.rs     the app rows: names, the "on <device>" tag, the order they keep, which fit (pure)
//! view.rs     what is shown, as data, and the widths it needs (pure)
//! layout.rs   the boxes, what lies under a point, the controls Tab walks (pure); slider.rs the slider maths (pure)
//! hooks.rs    what the popover reads and does outside itself (the audio services, the settings, the pages it opens)
//! input.rs    pointer; keys.rs keys; act.rs what a click or Enter does
//! paint.rs    the master row, the plates and the current output; paint_rows.rs the list, the apps and the links
//! slots.rs    the numbers of the window's quads, images and texts; images.rs what each image slot holds
//! ```
//!
//! The state comes from `dbb_win::audio` (read when the popover opens and again on every `external_changed`, which the
//! app calls when the audio worker or the mixer reports a change); what the popover changes goes through [`Hooks`].
//! Switching the default output is `audio::set_default`; the clicked output shows as the current one at once and the
//! list folds; a failed switch puts the old one back with a message row. The popover is always made folded.
//!
//! The mixer (`audio::mixer`) runs only while the popover is on screen and `top_bar.volume_apps` is on. The app rows
//! keep their order while the popover is open (`apps::merge`): a new app goes last, an app that ended leaves its row
//! until the pointer is off the section, so no row moves under the pointer.

use dbb_glass::RectF;
use dbb_win::{
    audio::{mixer::RowKey, Device, State},
    backdrop::Rect,
};

use super::{
    accent, measure, pin::Pinnable, plan as plan_of, IRect, Measurer, VK_DOWN, VK_END, VK_ESCAPE,
    VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP,
};
use crate::glass_window::{GlassWindow, Look};
use crate::menu::style::{self, faded, px, Hc};
use crate::popup::{place, Anchor, CloseReason, Content, Event, Plan, Reply, TimerRequest};
use crate::volume::{stepped, Wheel};

mod act;
mod apps;
mod hooks;
mod input;
mod keys;
mod paint_rows;
mod slots;

// What the microphone popover shares with this one (`super::microphone`): the output list's data, the glyph and icon
// uploads, the slider maths, the row text split, the box helpers and the slider drawing.
pub(super) mod devices;
pub(super) mod images;
pub(super) mod layout;
pub(super) mod paint;
pub(super) mod slider;
pub(super) mod view;

use apps::{AppRow, Names};
use devices::{show_default, Optimistic, Outcome};
use hooks::{Hooks, Prefs};
use images::Pics;
use layout::{Layout, Shape, Target, Widths};
use view::{Inputs, View};

const SETTINGS_LABEL: &str = "Sound settings…";
const APPS_HEADER: &str = "Apps";
/// The widest text the percent box has to hold.
const PERCENT_WIDEST: &str = "100%";

/// What a drag on a slider holds.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Drag {
    Master,
    App(RowKey),
}

pub struct Volume {
    state: State,
    /// The outputs as shown: `state.devices` with the optimistic switch applied.
    devices: Vec<Device>,
    prefs: Prefs,
    /// The list under the current output is open, and the hidden outputs are shown in it.
    expanded: bool,
    reveal: bool,
    /// A switch asked for and not answered yet, and the output the last switch of ours failed to reach.
    optimistic: Option<Optimistic>,
    failed: Option<String>,
    /// The app rows in the order they keep (all of them, not only the ones that fit).
    mixer: Vec<AppRow>,
    names: Names,
    /// The pointer is in the Apps section (a row that ended stays while it is).
    in_apps: bool,
    view: View,
    layout: Layout,
    anchor: Anchor,
    work: Rect,
    /// The glass rectangle on the screen.
    glass: Rect,
    dpi: u32,
    hc: Hc,
    hover: Option<Target>,
    focus: Option<Target>,
    /// A slider is held: moves set its volume.
    dragging: Option<Drag>,
    /// The target a press went down on (a click needs the release on it).
    pressed: Option<Target>,
    /// The wheel's added-up delta (the part of a notch that was turned), for the master slider and for one app.
    wheel: Wheel,
    app_wheel: (Wheel, Option<RowKey>),
    pics: Pics,
    /// Between `opened` and `closed`.
    open: bool,
    hooks: Hooks,
    measure: Measurer,
}

fn closing() -> Reply {
    Reply {
        redraw: false,
        close: true,
        timer: TimerRequest::Keep,
    }
}

fn redraw(changed: bool) -> Reply {
    Reply {
        redraw: changed,
        close: false,
        timer: TimerRequest::Keep,
    }
}

impl Volume {
    /// The popover under `anchor` on the monitor with work area `work`, showing the system's state now.
    pub fn new(anchor: Anchor, work: Rect, dpi: u32) -> Self {
        Self::with(anchor, work, dpi, Hooks::live(), measure)
    }

    fn with(anchor: Anchor, work: Rect, dpi: u32, hooks: Hooks, measure: Measurer) -> Self {
        let state = (hooks.read)();
        let layout = Layout::new(dpi, Widths::default(), &Shape::default());
        let glass = place::place(
            anchor,
            (layout.w, layout.h),
            work,
            px(style::ANCHOR_GAP, dpi),
        );
        let mut v = Self {
            devices: state.devices.clone(),
            state,
            prefs: (hooks.prefs)(),
            expanded: false,
            reveal: false,
            optimistic: None,
            failed: None,
            mixer: Vec::new(),
            names: Names::new(hooks.indirect),
            in_apps: false,
            view: View::default(),
            layout,
            anchor,
            work,
            glass,
            dpi,
            hc: style::system_hc(),
            hover: None,
            focus: None,
            dragging: None,
            pressed: None,
            wheel: Wheel::default(),
            app_wheel: (Wheel::default(), None),
            pics: Pics::default(),
            open: false,
            hooks,
            measure,
        };
        v.refresh_mixer();
        v.rebuild();
        v
    }

    /// The switch is possible: `IPolicyConfig` is there and `top_bar.volume_switch` is on.
    fn can_switch(&self) -> bool {
        self.state.can_switch && self.prefs.switch
    }

    /// The id of the current output.
    fn current_id(&self) -> Option<&str> {
        self.devices
            .iter()
            .find(|d| d.is_default)
            .map(|d| d.id.as_str())
    }

    /// The view and the layout for the state in hand, with as many rows as fit the work area.
    fn compose(&self) -> (View, Layout) {
        let failed = self.failed.as_deref().map(|id| {
            let name = self.devices.iter().find(|d| d.id == id);
            devices::failed_text(name.map(apps::short_name).as_deref())
        });
        let inputs = Inputs {
            devices: &self.devices,
            hidden: &self.prefs.hidden,
            can_switch: self.can_switch(),
            failed: failed.as_deref(),
            expanded: self.expanded,
            reveal: self.reveal,
            apps: self.prefs.apps.then_some(&self.mixer[..]),
        };
        let full = view::view_of(&inputs, usize::MAX, usize::MAX);
        let widths = view::widths_of(&full, self.measure, self.dpi);
        let layout_of = |v: &View| Layout::new(self.dpi, widths, &view::shape_of(v));
        let budget = self.work.height() - px(style::ANCHOR_GAP, self.dpi);
        let (d, a) = devices::fit_rows(
            budget,
            view::listed(&inputs),
            self.mixer.len().min(apps::MAX_APPS),
            |d, a| layout_of(&view::view_of(&inputs, d, a)).h,
        );
        let view = view::view_of(&inputs, d, a);
        let layout = layout_of(&view);
        (view, layout)
    }

    /// Makes the view, the layout and the glass rectangle again (something shown changed size or content).
    fn rebuild(&mut self) {
        let (view, layout) = self.compose();
        let moved = layout != self.layout;
        self.view = view;
        self.layout = layout;
        self.glass = place::place(
            self.anchor,
            (self.layout.w, self.layout.h),
            self.work,
            px(style::ANCHOR_GAP, self.dpi),
        );
        if moved && self.dragging.is_none() {
            self.hover = None;
            self.pressed = None;
        }
        let ring = self.layout.ring();
        if self.focus.is_some_and(|f| !ring.contains(&f)) {
            // The focused row went (an output unplugged, hidden): the focus goes to the current output.
            let in_list = matches!(self.focus, Some(Target::List(_) | Target::ListButton(_)));
            self.focus = (in_list && ring.contains(&Target::Current)).then_some(Target::Current);
        }
    }

    /// Reads the mixer again into the rows (keeping their order). `true` when they changed.
    fn refresh_mixer(&mut self) -> bool {
        if !self.prefs.apps {
            return false;
        }
        let rows = (self.hooks.mixer_read)().rows;
        let current = self.current_id().map(str::to_string);
        let fresh = apps::rows_of(&rows, current.as_deref(), &self.devices, &mut self.names);
        let keys = |v: &[AppRow]| v.iter().map(|r| r.key.clone()).collect::<Vec<_>>();
        let held = self.in_apps || self.dragging.is_some();
        let order = apps::merge(&keys(&self.mixer), &keys(&fresh), held);
        let next = apps::freeze(&order, &fresh, &self.mixer);
        std::mem::replace(&mut self.mixer, next) != self.mixer
    }

    /// Reads the system again; the reply says what to do. The list of devices or apps changing makes the popover
    /// another size.
    fn reread(&mut self) -> Reply {
        let new = (self.hooks.read)();
        if !new.available {
            // The last output device went away: there is nothing left to control.
            return closing();
        }
        let mut changed = new != self.state;
        let default_moved = new.devices.iter().find(|d| d.is_default).map(|d| &d.id)
            != self
                .state
                .devices
                .iter()
                .find(|d| d.is_default)
                .map(|d| &d.id);
        match devices::settle(&mut self.optimistic, &new) {
            Outcome::Failed(id) => {
                self.failed = Some(id);
                changed = true;
            }
            Outcome::Done => changed |= self.failed.take().is_some(),
            Outcome::None | Outcome::Waiting => {
                if default_moved {
                    changed |= self.failed.take().is_some();
                }
            }
        }
        self.state = new;
        let to = self.optimistic.as_ref().map(|o| o.to.as_str());
        self.devices = show_default(&self.state.devices, to);
        changed |= self.refresh_mixer();
        if changed {
            self.rebuild();
        }
        redraw(changed)
    }
}

impl Content for Volume {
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
        let changed = match event {
            Event::MouseMove { x, y } => self.on_move(x, y),
            Event::MouseDown { x, y, primary } => self.on_down(x, y, primary),
            Event::MouseUp { x, y, primary } => match self.on_up(x, y, primary) {
                Ok(changed) => changed,
                Err(reply) => return reply,
            },
            // Nobody will release the button: the press and the slider drag end here.
            Event::CaptureLost => self.pressed.take().is_some() | self.dragging.take().is_some(),
            Event::Key(vk) => match self.key(vk) {
                Ok(changed) => changed,
                Err(reply) => return reply,
            },
            Event::Wheel { x, y, delta } => self.on_wheel(x, y, delta),
            Event::Char(c) => self.on_char(c),
            // The middle button arrives as a non-primary press and Alt is not asked for: nothing else comes.
            Event::Timer
            | Event::MiddleDown { .. }
            | Event::MiddleUp { .. }
            | Event::AltUp
            | Event::Frame { .. }
            | Event::KeyRepeat(_) => false,
        };
        redraw(changed)
    }

    fn external_changed(&mut self) -> Reply {
        // A drag owns the value while it lasts: the echo of our own change would only make the thumb jitter.
        if self.dragging.is_some() {
            return Reply::IDLE;
        }
        self.reread()
    }

    /// The app pumped the shared icon cache: the icons that arrived are drawn.
    fn time_changed(&mut self) -> Reply {
        redraw(true)
    }

    /// On screen: the mixer runs from now on (when the Apps section is on).
    fn opened(&mut self) -> TimerRequest {
        self.open = true;
        if self.prefs.apps {
            (self.hooks.mixer_start)();
        }
        TimerRequest::Keep
    }

    /// Off the screen under a fullscreen app (pinned): the mixer stops; back on screen, it runs again.
    fn visibility(&mut self, shown: bool) -> TimerRequest {
        if self.open && self.prefs.apps {
            if shown {
                (self.hooks.mixer_start)();
            } else {
                (self.hooks.mixer_stop)();
            }
        }
        TimerRequest::Keep
    }

    fn closed(&mut self, _: CloseReason) {
        if std::mem::take(&mut self.open) && self.prefs.apps {
            (self.hooks.mixer_stop)();
        }
        self.dragging = None;
    }
}

impl Pinnable for Volume {
    fn id(&self) -> &'static str {
        "volume"
    }

    fn pin_rect(&self) -> IRect {
        self.layout.pin
    }
}

#[cfg(test)]
mod tests;
