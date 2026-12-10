//! The Microphone popover (docs/visual-design.md 4, docs/audio-items.md 5.4): a mute button, a slider with the input level
//! in percent, the current input (it opens a short list of the other inputs and switches the default), the apps that
//! capture now with a button that stops counting one, and the links to Sound settings and the microphone's privacy page.
//!
//! ```text
//! users.rs    the "In use" rows: one per app, names, icon targets, what the ignore button needs (pure)
//! view.rs     what is shown, as data, and the widths it needs (pure)
//! layout.rs   the boxes, what lies under a point, the controls Tab walks (pure)
//! hooks.rs    what the popover reads and does outside itself (the microphone service, the settings, the pages it opens)
//! input.rs    pointer; keys.rs keys; act.rs what a click or Enter does
//! paint.rs    the master row, the plates and the current input; paint_rows.rs the list, the apps and the links
//! slots.rs    the numbers of the window's quads, images and texts
//! ```
//!
//! The outputs' list rules (sort, cap, hidden, the optimistic switch) and the slider maths are the Sound popover's
//! (`super::volume`). The state comes from `dbb_win::audio::mic` (read when the popover opens and again on every
//! `external_changed`, which the app calls when the microphone worker reports a change). The service publishes the level
//! only while the popover is open (`want_level`): an app's gain control moves it many times a second during a call.
//!
//! The ignore button puts an app's image name on `top_bar.microphone_ignore` (the file and the service); the worker's
//! answer redraws the row dimmed and last, with the restore button. A switch of the default input is optimistic like the
//! Sound popover's: the clicked input shows as current at once, and a failed switch puts the old one back with a message.

use dbb_glass::RectF;
use dbb_win::{
    audio::{label_of, mic::MicState, Device, State},
    backdrop::Rect,
};

use super::{
    accent, measure, pin::Pinnable, plan as plan_of, IRect, Measurer, VK_DOWN, VK_ESCAPE,
    VK_RETURN, VK_SPACE, VK_TAB, VK_UP,
};
use crate::glass_window::{GlassWindow, Look};
use crate::menu::style::{self, faded, px, Hc};
use crate::popup::{place, Anchor, CloseReason, Content, Event, Plan, Reply, TimerRequest};
use crate::volume::{stepped, Wheel};

mod act;
mod hooks;
mod input;
mod keys;
mod layout;
mod paint;
mod paint_rows;
mod slots;
mod users;
mod view;

use super::volume::devices::{
    failed_text as output_failed_text, fit_rows, settle, show_default, Optimistic, Outcome,
};
use super::volume::images::Pics;
use hooks::{Hooks, Prefs};
use layout::{Layout, Shape, Target, Widths};
use users::{position_of, rows_of, UserRow};
use view::{listed, shape_of, view_of, widths_of, Inputs, View};

const SOUND_LABEL: &str = "Sound settings…";
const PRIVACY_LABEL: &str = "Microphone privacy…";
/// The widest text the percent box has to hold.
const PERCENT_WIDEST: &str = "100%";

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

/// The text of the failure row: the input's name is its main text.
pub fn failed_text(name: Option<&str>) -> String {
    match name {
        Some(_) => output_failed_text(name),
        None => "Couldn't switch the input. Sound settings…".to_string(),
    }
}

/// The main text of an input's row.
fn short_name(d: &Device) -> String {
    label_of(Some(&d.desc), d.adapter.as_deref(), &d.name).0
}

/// What the output list's rules (`super::volume::devices`) read of the service: the devices and the switch.
fn as_output_state(s: &MicState) -> State {
    State {
        available: s.available,
        devices: s.devices.clone(),
        can_switch: s.can_switch,
        switch: s.switch.clone(),
        ..State::default()
    }
}

pub struct Microphone {
    state: MicState,
    /// The inputs as shown: `state.devices` with the optimistic switch applied.
    devices: Vec<Device>,
    prefs: Prefs,
    /// The list under the current input is open, and the hidden inputs are shown in it.
    expanded: bool,
    reveal: bool,
    /// A switch asked for and not answered yet, and the input the last switch of ours failed to reach.
    optimistic: Option<Optimistic>,
    failed: Option<String>,
    /// The apps that capture, all of them (the view shows the first few).
    users: Vec<UserRow>,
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
    /// The level slider is held: moves set the level.
    dragging: bool,
    /// The target a press went down on (a click needs the release on it).
    pressed: Option<Target>,
    /// The wheel's added-up delta.
    wheel: Wheel,
    pics: Pics,
    /// Between `opened` and `closed`.
    open: bool,
    hooks: Hooks,
    measure: Measurer,
}

impl Microphone {
    /// The popover under `anchor` on the monitor with work area `work`, showing the service's state now.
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
        let mut m = Self {
            devices: state.devices.clone(),
            users: rows_of(&state, hooks.name_of),
            state,
            prefs: (hooks.prefs)(),
            expanded: false,
            reveal: false,
            optimistic: None,
            failed: None,
            view: View::default(),
            layout,
            anchor,
            work,
            glass,
            dpi,
            hc: style::system_hc(),
            hover: None,
            focus: None,
            dragging: false,
            pressed: None,
            wheel: Wheel::default(),
            pics: Pics::default(),
            open: false,
            hooks,
            measure,
        };
        m.rebuild();
        m
    }

    /// The switch is possible: `IPolicyConfig` is there and `top_bar.volume_switch` is on.
    fn can_switch(&self) -> bool {
        self.state.can_switch && self.prefs.switch
    }

    /// The view and the layout for the state in hand, with as many rows as fit the work area.
    fn compose(&self) -> (View, Layout) {
        let failed = self.failed.as_deref().map(|id| {
            let name = self.devices.iter().find(|d| d.id == id);
            failed_text(name.map(short_name).as_deref())
        });
        let inputs = Inputs {
            devices: &self.devices,
            hidden: &self.prefs.hidden,
            can_switch: self.can_switch(),
            failed: failed.as_deref(),
            expanded: self.expanded,
            reveal: self.reveal,
            users: &self.users,
        };
        let full = view_of(&inputs, usize::MAX, usize::MAX);
        let widths = widths_of(&full, self.measure, self.dpi);
        let layout_of = |v: &View| Layout::new(self.dpi, widths, &shape_of(v));
        let budget = self.work.height() - px(style::ANCHOR_GAP, self.dpi);
        let (d, u) = fit_rows(
            budget,
            listed(&inputs),
            self.users.len().min(slots::MAX_USERS),
            |d, u| layout_of(&view_of(&inputs, d, u)).h,
        );
        let view = view_of(&inputs, d, u);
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
        if moved && !self.dragging {
            self.hover = None;
            self.pressed = None;
        }
        let ring = self.layout.ring();
        if self.focus.is_some_and(|f| !ring.contains(&f)) {
            // The focused row went (an input unplugged, hidden): the focus goes to the current input.
            let in_list = matches!(self.focus, Some(Target::List(_) | Target::ListButton(_)));
            self.focus = (in_list && ring.contains(&Target::Current)).then_some(Target::Current);
        }
    }

    /// The group of the app row the focus is on.
    fn focused_user(&self) -> Option<String> {
        match self.focus {
            Some(Target::User(i) | Target::UserButton(i)) => {
                self.view.users.get(i).map(|u| u.group.clone())
            }
            _ => None,
        }
    }

    /// Reads the apps that capture again into the rows. `true` when they changed.
    fn refresh_users(&mut self) -> bool {
        let fresh = rows_of(&self.state, self.hooks.name_of);
        std::mem::replace(&mut self.users, fresh) != self.users
    }

    /// Reads the service again; the reply says what to do. The list of inputs or apps changing makes the popover another
    /// size.
    fn reread(&mut self) -> Reply {
        let new = (self.hooks.read)();
        if !new.available {
            // The last input device went away (or the item is off): there is nothing left to control.
            return closing();
        }
        let mut changed = new != self.state;
        let current = |s: &MicState| {
            s.devices
                .iter()
                .find(|d| d.is_default)
                .map(|d| d.id.clone())
        };
        let default_moved = current(&new) != current(&self.state);
        match settle(&mut self.optimistic, &as_output_state(&new)) {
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
        let focused = self.focused_user();
        self.state = new;
        let to = self.optimistic.as_ref().map(|o| o.to.as_str());
        self.devices = show_default(&self.state.devices, to);
        changed |= self.refresh_users();
        if changed {
            self.rebuild();
            if let Some(group) = focused {
                self.focus = position_of(&self.view.users, &group).map(Target::User);
            }
        }
        redraw(changed)
    }
}

impl Content for Microphone {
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
            Event::CaptureLost => {
                self.pressed.take().is_some() | std::mem::take(&mut self.dragging)
            }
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
        // A drag owns the level while it lasts: the echo of our own change would only make the thumb jitter.
        if self.dragging {
            return Reply::IDLE;
        }
        self.reread()
    }

    /// The app pumped the shared icon cache: the icons that arrived are drawn.
    fn time_changed(&mut self) -> Reply {
        redraw(true)
    }

    /// On screen: the service publishes the level from now on.
    fn opened(&mut self) -> TimerRequest {
        self.open = true;
        (self.hooks.want_level)(true);
        TimerRequest::Keep
    }

    /// Off the screen under a fullscreen app (pinned): nobody sees the level; back on screen, it is published again.
    fn visibility(&mut self, shown: bool) -> TimerRequest {
        if self.open {
            (self.hooks.want_level)(shown);
        }
        TimerRequest::Keep
    }

    fn closed(&mut self, _: CloseReason) {
        if std::mem::take(&mut self.open) {
            (self.hooks.want_level)(false);
        }
        self.dragging = false;
    }
}

impl Pinnable for Microphone {
    fn id(&self) -> &'static str {
        "microphone"
    }

    fn pin_rect(&self) -> IRect {
        self.layout.pin
    }
}

#[cfg(test)]
mod tests;
