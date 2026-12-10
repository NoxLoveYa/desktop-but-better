//! What every dock shares, and the small types the docks pass around.

use std::sync::Mutex;

use dbb_config::{Dock, DockMonitor, HoverEffect, Pin};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::PostMessageW,
};

use super::window_exists;
use crate::apps::icons::IconCache;
use crate::apps::pending;
use crate::apps::{AppId, AppInfo};
use crate::bar::Rect;
use crate::dock::dodge;
use crate::dock::items::{self, Slot};
use crate::dock::layout::{self};
use crate::dock::{wm, Geometry};
use crate::monitors::MonitorDesc;
use std::cell::RefCell;
use std::rc::Rc;

/// The hovered icon's label.
pub(super) struct Label {
    pub(super) slot: usize,
    pub(super) size: [f32; 2],
}

/// The label's look or its on/off switch differs between two settings.
pub(super) fn label_changed(a: &Dock, b: &Dock) -> bool {
    (
        a.label,
        a.label_weight,
        a.label_px,
        a.label_shadow,
        a.label_style,
        a.label_offset_px,
    ) != (
        b.label,
        b.label_weight,
        b.label_px,
        b.label_shadow,
        b.label_style,
        b.label_offset_px,
    )
}

/// A pinned icon being dragged to another place (`reorder`).
pub(super) struct Drag {
    /// Its slot.
    pub(super) item: usize,
    /// The place it would drop at now.
    pub(super) to: usize,
    /// How far it is from its place, from the cursor.
    pub(super) dx: f32,
    /// The offsets the other pinned icons slide to for `to` (one per pinned slot).
    pub(super) targets: Vec<f32>,
    /// Keys of the pinned items when the drag began: the drop reorders `dock.pinned` only while it still gives these.
    pub(super) keys: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SlidePhase {
    /// Down off the monitor the dock is on.
    Out,
    /// Up onto the monitor it moved to.
    In,
}

/// The dock's move to another monitor (docs/visual-design.md 6): slide down off the old one, move the reservation and
/// the window to the new one below its edge, slide up. A frame message at a time (`step_slide`).
pub(super) struct Slide {
    pub(super) phase: SlidePhase,
    /// The device the dock was on.
    pub(super) from: String,
    pub(super) to: MonitorDesc,
}

/// Why a slide ends where the dock stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SlideEnd {
    /// The dock is no longer in `follow` (the dock count is not the slide's to change).
    ModeChanged,
    /// A layout came for another monitor than the one the slide expects.
    MonitorChanged,
    /// The target monitor is gone (unplugged).
    TargetGone,
}

impl SlideEnd {
    pub(super) fn cause(self) -> &'static str {
        match self {
            Self::ModeChanged => "the dock monitor mode changed",
            Self::MonitorChanged => "the layout is for another monitor",
            Self::TargetGone => "the target monitor is gone",
        }
    }
}

/// What a slide is checked against.
#[derive(Clone, Copy)]
pub(super) enum SlideCheck<'a> {
    /// A layout for the monitor `device`: the slide expects the old one while it slides out, the new one after.
    Layout(&'a str),
    /// A step below the old monitor's edge: the current monitors; the target must still be among them.
    Step(&'a [MonitorDesc]),
}

/// Whether a slide from `from` to `to` in `phase` ends now, and why. The mode is checked first.
pub(super) fn slide_end(
    mode: DockMonitor,
    phase: SlidePhase,
    from: &str,
    to: &str,
    check: SlideCheck,
) -> Option<SlideEnd> {
    if mode != DockMonitor::Follow {
        return Some(SlideEnd::ModeChanged);
    }
    match check {
        SlideCheck::Layout(device) => {
            let expected = if phase == SlidePhase::Out { from } else { to };
            (device != expected).then_some(SlideEnd::MonitorChanged)
        }
        SlideCheck::Step(monitors) => (phase == SlidePhase::Out
            && !monitors.iter().any(|m| m.device == to))
        .then_some(SlideEnd::TargetGone),
    }
}

/// Launches that succeeded and wait for the UI thread to tell the tracker.
pub(super) static LAUNCHED: Mutex<Vec<AppId>> = Mutex::new(Vec::new());

pub(super) fn take_launched() -> Vec<AppId> {
    std::mem::take(&mut *LAUNCHED.lock().unwrap_or_else(|e| e.into_inner()))
}

/// The closure for `launch::run`: runs on the launch thread, posts [`wm::LAUNCHED`] after a success. The media popover's
/// "Open <app>" uses it too (`app`: the app window).
pub(crate) fn launch_done(
    id: Option<AppId>,
    app: isize,
    ids: Vec<AppId>,
) -> impl FnOnce(Result<(), String>) + Send + 'static {
    move |result| match result {
        Ok(()) => {
            if let Some(id) = id {
                LAUNCHED.lock().unwrap_or_else(|e| e.into_inner()).push(id);
                // SAFETY: a plain call; a window that is gone makes it fail, which is fine.
                let _ = unsafe {
                    PostMessageW(
                        Some(HWND(app as *mut _)),
                        wm::LAUNCHED,
                        WPARAM(0),
                        LPARAM(0),
                    )
                };
            }
        }
        Err(e) => {
            log::warn!("launch failed: {e}");
            // Nothing was started: no window will come to be raised.
            pending::cancel(&ids);
        }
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

/// What every dock shares, computed once: the app's icon cache, the settings the items come from, the running apps and the
/// items built from them.
pub(super) struct Shared {
    pub(super) icons: Rc<RefCell<IconCache>>,
    pub(super) settings: Dock,
    /// The accent colour (`accent.color`), straight RGB.
    pub(super) accent: [f32; 3],
    /// The running apps, from the model.
    pub(super) apps: Vec<AppInfo>,
    /// The Start button (when `dock.start_button`), pinned apps, divider, running apps.
    pub(super) slots: Vec<Slot>,
    /// A drag was dropped in a new order: the other docks have not seen it yet.
    pub(super) reordered: bool,
    /// A slide ended before its time (mode change, target gone): where follow thinks the dock is may be wrong.
    pub(super) slide_cut: bool,
    /// The foreground window and the front window of every monitor as `app.rs` last read them (`dodge::read`): what an
    /// auto-hiding dock judges its cover by.
    pub(super) front: dodge::Fronts,
    /// The rectangles of the monitors as the last layout got them: what the reveal trigger of an auto-hiding dock
    /// looks at for a monitor below it (`autohide::monitor_below`). The app owns the list; no enumeration here.
    pub(super) monitors: Vec<Rect>,
    /// The hover preview's rules and the open it has not done yet (`preview`).
    pub(super) preview: super::preview::Preview,
    /// The folder stacks, the Recycle Bin and the drop target (`extras`).
    pub(super) extras: super::extras::Extras,
}

impl Shared {
    /// The monitors of the layout that starts now (the list is only rebuilt when a rectangle differs).
    pub(super) fn set_monitors(&mut self, monitors: &[MonitorDesc]) {
        if !self
            .monitors
            .iter()
            .copied()
            .eq(monitors.iter().map(|m| m.rect))
        {
            self.monitors = monitors.iter().map(|m| m.rect).collect();
        }
    }

    pub(super) fn rebuild(&mut self) {
        let apps = items::with_start(
            items::build(
                &self.settings.pinned,
                &self.apps,
                self.settings.show_running,
            ),
            self.settings.start_button,
        );
        // The stacks and the bin follow the apps, after a divider of their own (`docs/dock-extras.md` 2.1).
        self.slots = items::with_trailing(
            apps,
            &self.settings.stacks,
            self.settings.recycle_bin,
        );
    }

    /// A new reading of the fronts: `true` when the docks have to judge it again. A `Keep` foreground says nothing about
    /// the focus (the last real reading stays, and with it the verdict a dock switched into the mode later starts from),
    /// but its front windows of the monitors are news (a window closed from a dock menu while a menu of ours has the
    /// focus), and the same reading twice changes nothing.
    pub(super) fn take_front(&mut self, front: dodge::Fronts) -> bool {
        self.take_front_with(front, window_exists)
    }

    /// [`take_front`](Self::take_front) with the test for "this window still exists" given (the tests have no window).
    /// The stored foreground is dropped, as a `Clear` focus that is nowhere, when its window is gone: it was closed
    /// while a window of ours had the focus, and its frame must not go on covering a dock.
    pub(super) fn take_front_with(
        &mut self,
        front: dodge::Fronts,
        exists: impl Fn(isize) -> bool,
    ) -> bool {
        if front.foreground == dodge::Front::Keep {
            // Before the first real reading the docks have nothing to judge.
            if self.front.foreground == dodge::Front::Keep {
                return false;
            }
            let mut changed = false;
            if self.front.window != 0 && !exists(self.front.window) {
                self.front.foreground = dodge::Front::Clear;
                self.front.window = 0;
                self.front.clear_at = None;
                changed = true;
            }
            if front.behind != self.front.behind {
                self.front.behind = front.behind;
                changed = true;
            }
            return changed;
        }
        if front == self.front {
            return false;
        }
        self.front = front;
        true
    }

    /// The drop of a drag: `pins` are the order that was saved.
    pub(super) fn set_pins(&mut self, pins: Vec<Pin>) {
        self.settings.pinned = pins;
        self.rebuild();
        self.reordered = true;
    }
}
