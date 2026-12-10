//! The dock extras' side of [`DockUi`] (`docs/dock-extras.md` 2, 4, 5): the folder stacks, the Recycle Bin and the drop
//! target. Everything the app has to route to the dock for them is a method here; the messages and timers are
//! `msgs::dock_extras` (`WM_APP_STACK`, `WM_APP_BIN_NOTIFY`, `WM_APP_BIN`, `WM_APP_DROP`, `TIMER_STACK_SETTLE`,
//! `TIMER_BIN_SETTLE`). Nothing here runs unless one of them arrives.
//!
//! The one thing the dock cannot do itself is opening a popover (it runs inside the app's handlers, with `App` borrowed, and
//! the composition host lives there): the stack's popover is **asked for** with [`ask_popover`] and `WM_APP_STACK` wakes
//! the app, whose handler takes the anchor with [`DockUi::on_stack`] and submits `popover::Request::Stack`. The menus go
//! through `dock::menus` as for any icon.

use std::cell::Cell;
use std::path::PathBuf;

use windows::Win32::Foundation::HANDLE;

use super::{each, DockUi};
use crate::bar::window::BarWindow;
use crate::dock::drop;
use crate::dock::stack::{Observed, Stacks};
use crate::msgs::{self, dock_extras::WM_APP_STACK};
use crate::popup;
use crate::{popover, recycle};
use dbb_win::ole::{DropEvent, ZoneKind};

thread_local! {
    /// Where the stack popover that was just submitted opens (above the stack's icon), until the app takes it.
    static OPEN: Cell<Option<popup::Anchor>> = const { Cell::new(None) };
}

/// Asks the app to open the stack popover above `anchor` (the snapshot is submitted already) and wakes it.
pub(super) fn ask_popover(anchor: popup::Anchor) {
    OPEN.set(Some(anchor));
    msgs::post(WM_APP_STACK, 0, 0);
}

/// What the docks share for the extras.
#[derive(Default)]
pub(super) struct Extras {
    pub(super) stacks: Stacks,
    /// The Recycle Bin's state; `Some` while `dock.recycle_bin` is on.
    pub(super) bin: Option<recycle::State>,
    /// The delete thread for the actions that work with the bin off; started on the first one, kept to the end.
    pub(super) recycler: Option<recycle::Recycler>,
    /// OLE is up on this thread (`DockUi::set_ole`): the docks may register their drop targets.
    pub(super) drop_enabled: bool,
}

impl DockUi {
    /// Brings the bin in line with `dock.recycle_bin`: on, it registers for the shell's notifications and asks for the
    /// first query; off, all of it ends. Called by [`DockUi::prepare`].
    pub(super) fn sync_extras(&mut self) {
        let want = self.shared.settings.recycle_bin;
        let extras = &mut self.shared.extras;
        match (want, extras.bin.is_some()) {
            (true, false) => extras.bin = Some(recycle::State::start(self.app_hwnd)),
            (false, true) => extras.bin = None,
            _ => {}
        }
    }

    /// The app called `OleInitialize` (`on`: it worked): the docks register their drop targets from their next layout.
    /// Without OLE there is no drop target and no drag out; everything else works.
    pub fn set_ole(&mut self, on: bool) {
        self.shared.extras.drop_enabled = on;
    }

    // --- the drop target -----------------------------------------------------------------------------------------

    /// `WM_APP_DROP`: what the drop targets reported since the last turn. A drag over a dock's window or trigger brings an
    /// auto-hiding dock up and lets it go when the drag leaves; files dropped on the bin go to the Recycle Bin.
    pub fn on_drop(&mut self, bars: &mut [BarWindow]) {
        for tagged in drop::take() {
            match tagged.event {
                DropEvent::Enter => self.drag_over(bars, tagged.window, true),
                DropEvent::Leave => self.drag_over(bars, tagged.window, false),
                DropEvent::Over { .. } => {}
                DropEvent::Drop {
                    kind: ZoneKind::Bin,
                    paths,
                } => self.bin_recycle(paths),
                DropEvent::Drop { .. } => {}
            }
        }
        self.sync_timer();
    }

    /// A drag entered or left the drop target of `window` (a dock's input window or a trigger window).
    fn drag_over(&mut self, bars: &mut [BarWindow], window: isize, over: bool) {
        each(&mut self.views, bars, |v, b| v.drag(b, window, over));
    }

    // --- the Recycle Bin -----------------------------------------------------------------------------------------

    /// `WM_APP_BIN_NOTIFY`: the shell says something changed in the bin (`wparam`, `lparam` as posted).
    pub fn on_bin_notify(&mut self, wparam: usize, lparam: isize) {
        if let Some(bin) = &mut self.shared.extras.bin {
            bin.on_notify(wparam, lparam);
        }
    }

    /// `WM_APP_BIN_KEY`: Explorer rewrote the bin's icon key.
    pub fn on_bin_key(&mut self) {
        if let Some(bin) = &mut self.shared.extras.bin {
            bin.on_icon_key();
        }
    }

    /// The session was unlocked (`WM_WTSSESSION_CHANGE`): an extra trigger for the bin's state.
    pub fn on_unlock(&mut self) {
        if let Some(bin) = &mut self.shared.extras.bin {
            bin.on_unlock();
        }
    }

    /// `TIMER_BIN_SETTLE`: quiet after the last notification: one query.
    pub fn on_bin_timer(&mut self) {
        if let Some(bin) = &mut self.shared.extras.bin {
            bin.on_timer();
        }
    }

    /// `WM_APP_BIN`: the worker has a new state. The bin's icon is drawn again when it turned full or empty.
    pub fn on_bin(&mut self, bars: &mut [BarWindow]) {
        let Some(update) = self
            .shared
            .extras
            .bin
            .as_mut()
            .map(recycle::State::on_events)
        else {
            return;
        };
        if update.icon {
            let sh = &mut self.shared;
            each(&mut self.views, bars, |v, b| v.bin_icon_changed(sh, b));
        }
    }

    /// Moves `paths` to the Recycle Bin (a drop on the bin, a stack's "Move to Recycle Bin" or Delete): Windows' own
    /// dialogs. With `dock.recycle_bin` on, the bin's worker does it and the icon follows; with it off, a [`recycle::Recycler`]
    /// started on the first request does it, so the actions work without the bin's icon.
    pub fn bin_recycle(&mut self, paths: Vec<PathBuf>) {
        let extras = &mut self.shared.extras;
        if let Some(bin) = &extras.bin {
            bin.recycle(paths);
            return;
        }
        if extras.recycler.is_none() {
            extras.recycler = recycle::Recycler::start();
        }
        if let Some(recycler) = &extras.recycler {
            recycler.recycle(self.app_hwnd, paths);
        }
    }

    /// "Empty Recycle Bin" of the bin's menu: Windows' own confirmation, progress and sound.
    pub fn bin_empty(&mut self) {
        if let Some(bin) = &self.shared.extras.bin {
            bin.empty();
        }
    }

    // --- the folder stacks ---------------------------------------------------------------------------------------

    /// `WM_APP_STACK`: a listing is waiting, a thumbnail came, or a click on a stack asked for its popover. The listing goes
    /// to the popover. `Some(anchor)`: the app opens the popover above `anchor` (`popover::submit` of
    /// `Request::Stack { anchor }`; the snapshot it opens with is kept by `popover::stack::submit`) and then calls
    /// [`DockUi::stack_opened`].
    pub fn on_stack(&mut self, bars: &mut [BarWindow]) -> Option<popup::Anchor> {
        self.shared.extras.stacks.on_answers();
        // Thumbnails of the popover's own cache arrive on this message too.
        if popover::stack::is_open() {
            popup::content_changed();
        }
        self.stack_seen(bars, false);
        OPEN.take()
    }

    /// The app has just tried to open a stack's popover (the anchor [`DockUi::on_stack`] gave): a popover that is not there
    /// never came, and the dock is let go.
    pub fn stack_opened(&mut self, bars: &mut [BarWindow]) {
        self.stack_seen(bars, true);
    }

    /// Looks at the popover; when its session ended the dock's hold on its menu goes.
    pub(super) fn stack_seen(&mut self, bars: &mut [BarWindow], attempted: bool) {
        if self.shared.extras.stacks.observe(attempted) == Observed::Closed
            && !popup::is_open()
            && !popover::has_pending()
        {
            self.menu_closed(bars);
        }
    }

    /// The change notification of the open stack's folder, for the app's wait set; `None` while no popover is open. The
    /// handle changes with each open: ask again after every call of [`DockUi::on_stack`], [`DockUi::stack_opened`] and the
    /// popup's close.
    pub fn stack_wait_handle(&self) -> Option<HANDLE> {
        self.shared
            .extras
            .stacks
            .wait_handle()
            .map(|h| HANDLE(h as *mut _))
    }

    /// The wait set signalled the stack's folder: re-armed, and one new listing after `TIMER_STACK_SETTLE`.
    pub fn on_stack_change(&mut self) {
        self.shared.extras.stacks.on_change();
    }

    /// `TIMER_STACK_SETTLE`: 200 ms of quiet after the last change: one new listing.
    pub fn on_stack_timer(&mut self) {
        self.shared.extras.stacks.on_timer();
    }

    /// A popup closed (`wm::POPUP_CLOSED`): a stack popover that was open is over, and its watch goes with it.
    pub(super) fn extras_popup_closed(&mut self) {
        self.shared.extras.stacks.observe(false);
    }
}
