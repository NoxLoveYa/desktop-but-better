//! `impl View`: the dock as a drop target (`docs/dock-extras.md` 2.2, 5.4): the registration on the dock's input window and
//! its trigger, the zones written at each layout, and the drag that reveals an auto-hiding dock.

use std::sync::atomic::{AtomicBool, Ordering};

use dbb_win::ole::{self, DropZones};
use windows::Win32::Foundation::HWND;

use super::shared::Shared;
use super::View;
use crate::bar::window::BarWindow;
use crate::dock::items::Special;
use crate::dock::{drop, layout};

impl View {
    /// The zones of the input window now, in screen pixels: the Recycle Bin's slot of the dock at rest (`drop::input_zones`).
    /// Empty before the dock is placed and without a bin.
    pub(super) fn drop_zones(&self) -> DropZones {
        let (Some(g), Some(glass)) = (self.geom, self.rest_glass()) else {
            return DropZones::default();
        };
        let rest = layout::rest(&g.params, &self.kinds);
        drop::input_zones(Some(glass), &rest, g.params.gap, self.bin_slot())
    }

    /// Registers (or revokes) the drop targets of the input window and the trigger, and writes the zones the input window
    /// answers from. Called with every layout; only a change is applied.
    pub(super) fn sync_drop(&mut self, sh: &Shared, bar: &BarWindow) {
        let on = sh.extras.drop_enabled;
        if !on {
            self.input_drop = None;
        } else if self.input_drop.is_none() {
            let window = bar.hwnds()[1];
            match ole::register_drop(
                HWND(window as *mut _),
                self.zones.clone(),
                drop::notify(window),
            ) {
                Ok(reg) => self.input_drop = Some(reg),
                Err(e) => warn_once(&e),
            }
        }
        if on {
            let zones = self.drop_zones();
            if *self.zones.borrow() != zones {
                *self.zones.borrow_mut() = zones;
            }
        }
        if let Some(t) = self.trigger.as_mut() {
            let window = t.hwnd();
            t.set_drop(on.then(|| drop::notify(window)));
        }
    }

    /// A drag entered (`over`) or left the drop target of `window`. Which window it was: slot 0 the input window, slot 1 the
    /// trigger; `false` for a window that is none of this dock's.
    pub(super) fn set_drag(&mut self, window: isize, over: bool) -> bool {
        let which = if window as u32 == self.input_hwnd {
            0
        } else if self
            .trigger
            .as_ref()
            .is_some_and(|t| t.hwnd() as u32 == window as u32)
        {
            1
        } else {
            return false;
        };
        self.drag_over[which] = over;
        true
    }

    /// A drag passes over this dock's window or trigger: an auto-hiding dock comes up as for a cursor that entered, and
    /// lets go when the drag leaves (the machine's `over`).
    pub(super) fn drag(&mut self, bar: &mut BarWindow, window: isize, over: bool) {
        if self.set_drag(window, over) {
            self.sync_over(bar);
        }
    }

    /// The cursor or a drag is on the dock or its trigger: what the autohide rule takes as `over`.
    pub(super) fn is_over(&self) -> bool {
        self.trigger_over || self.state.inside || self.drag_over.iter().any(|&d| d)
    }

    /// The bin's slot of this dock, when it has one.
    pub(super) fn bin_slot(&self) -> Option<usize> {
        self.slots
            .iter()
            .position(|s| s.item().is_some_and(|i| i.special == Special::Bin))
    }
}

/// A drop target that cannot be registered is a `warn` once (OLE is not up on this thread, or the window refuses); the
/// drag and drop of this run is off for that window.
fn warn_once(e: &str) {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    if LOGGED.swap(true, Ordering::Relaxed) {
        log::debug!("dock drop target: {e}");
    } else {
        log::warn!("dock drop target: {e}; dropping on the bin is off");
    }
}
