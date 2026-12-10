//! The dock extras' side of [`DockUi`] (`docs/dock-extras.md` 2, 4, 5): the folder stacks, the Recycle Bin and the drop
//! target. Everything the app has to route to the dock for them is a method here; the messages and timers are
//! `msgs::dock_extras` (`WM_APP_STACK`, `WM_APP_BIN_NOTIFY`, `WM_APP_BIN`, `WM_APP_DROP`, `TIMER_STACK_SETTLE`,
//! `TIMER_BIN_SETTLE`). Nothing here runs unless one of them arrives.
//!
//! What the dock cannot do itself (it runs inside the app's handlers, with `App` borrowed) it **asks** for: [`Request`]s
//! wait in a queue and `WM_APP_STACK` wakes the app, whose handler takes them with [`DockUi::on_stack`].

use std::cell::RefCell;
use std::path::PathBuf;

use windows::Win32::Foundation::HANDLE;

use super::{each, DockUi};
use crate::bar::window::BarWindow;
use crate::dock::menus::Anchor;
use crate::dock::stack::{Observed, Stacks};
use crate::dock::drop;
use crate::msgs::{self, dock_extras::WM_APP_STACK};
use crate::popup;
use crate::{popover, recycle};
use dbb_win::ole::{DropEvent, ZoneKind};

/// What the dock extras ask of the app on its next turn of the loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    /// Open the popover of the stack that was just submitted (`popover::stack::submit` is done), above `anchor`.
    OpenStackPopover { anchor: popup::Anchor },
    /// Right click on stack `dock.stacks[index]`: its menu.
    StackMenu { index: usize, anchor: Anchor },
    /// Right click on the bin: its menu. `items`: what the bin held when last read (0: "Empty Recycle Bin" is off); a new
    /// query has been asked for.
    BinMenu { anchor: Anchor, items: i64 },
}

thread_local! {
    static OUTBOX: RefCell<Vec<Request>> = const { RefCell::new(Vec::new()) };
}

/// Queues `request` and wakes the app window ([`DockUi::on_stack`] takes it).
pub(super) fn ask(request: Request) {
    OUTBOX.with(|o| o.borrow_mut().push(request));
    msgs::post(WM_APP_STACK, 0, 0);
}

fn take_requests() -> Vec<Request> {
    OUTBOX.with(|o| std::mem::take(&mut *o.borrow_mut()))
}

/// What the docks share for the extras.
#[derive(Default)]
pub(super) struct Extras {
    pub(super) stacks: Stacks,
    /// The Recycle Bin's state; `Some` while `dock.recycle_bin` is on.
    pub(super) bin: Option<recycle::State>,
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
    #[allow(dead_code)] // first caller: X9
    pub fn set_ole(&mut self, on: bool) {
        self.shared.extras.drop_enabled = on;
    }

    // --- the drop target -----------------------------------------------------------------------------------------

    /// `WM_APP_DROP`: what the drop targets reported since the last turn. A drag over a dock's window or trigger brings an
    /// auto-hiding dock up and lets it go when the drag leaves; files dropped on the bin go to the Recycle Bin.
    #[allow(dead_code)] // first caller: X9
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
    #[allow(dead_code)] // first caller: X9
    pub fn on_bin_notify(&mut self, wparam: usize, lparam: isize) {
        if let Some(bin) = &mut self.shared.extras.bin {
            bin.on_notify(wparam, lparam);
        }
    }

    /// `TIMER_BIN_SETTLE`: quiet after the last notification: one query.
    #[allow(dead_code)] // first caller: X9
    pub fn on_bin_timer(&mut self) {
        if let Some(bin) = &mut self.shared.extras.bin {
            bin.on_timer();
        }
    }

    /// `WM_APP_BIN`: the worker has a new state. The bin's icon is drawn again when it turned full or empty.
    #[allow(dead_code)] // first caller: X9
    pub fn on_bin(&mut self, bars: &mut [BarWindow]) {
        let Some(update) = self.shared.extras.bin.as_mut().map(recycle::State::on_events) else {
            return;
        };
        if update.icon {
            let sh = &mut self.shared;
            each(&mut self.views, bars, |v, b| v.bin_icon_changed(sh, b));
        }
    }

    /// The session was unlocked (`WM_WTSSESSION_CHANGE`): an extra trigger for the bin's state.
    #[allow(dead_code)] // first caller: X9
    pub fn on_unlock(&mut self) {
        if let Some(bin) = &mut self.shared.extras.bin {
            bin.ask();
        }
    }

    /// Moves `paths` to the Recycle Bin (a drop on the bin, a stack's "Move to Recycle Bin" or Delete): Windows' own
    /// dialogs. Nothing happens when `dock.recycle_bin` is off.
    #[allow(dead_code)] // first caller: X9
    pub fn bin_recycle(&mut self, paths: Vec<PathBuf>) {
        if let Some(bin) = &self.shared.extras.bin {
            bin.recycle(paths);
        }
    }

    /// "Empty Recycle Bin" of the bin's menu: Windows' own confirmation, progress and sound.
    #[allow(dead_code)] // first caller: X9
    pub fn bin_empty(&mut self) {
        if let Some(bin) = &self.shared.extras.bin {
            bin.empty();
        }
    }

    // --- the folder stacks ---------------------------------------------------------------------------------------

    /// `WM_APP_STACK`: a listing is waiting, a thumbnail came, or the dock asked for something. The listing goes to the
    /// popover, and the requests come back: the app opens the popover, the menus (`Request`).
    #[allow(dead_code)] // first caller: X9
    pub fn on_stack(&mut self, bars: &mut [BarWindow]) -> Vec<Request> {
        self.shared.extras.stacks.on_answers();
        // Thumbnails of the popover's own cache arrive on this message too.
        if popover::stack::is_open() {
            popup::content_changed();
        }
        self.stack_seen(bars, false);
        take_requests()
    }

    /// The app has just tried to open a stack's popover (after `popover::open` of the request [`Request::OpenStackPopover`]
    /// became): a popover that is not there never came, and the dock is let go.
    #[allow(dead_code)] // first caller: X9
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
    #[allow(dead_code)] // first caller: X9
    pub fn stack_wait_handle(&self) -> Option<HANDLE> {
        self.shared
            .extras
            .stacks
            .wait_handle()
            .map(|h| HANDLE(h as *mut _))
    }

    /// The wait set signalled the stack's folder: re-armed, and one new listing after `TIMER_STACK_SETTLE`.
    #[allow(dead_code)] // first caller: X9
    pub fn on_stack_change(&mut self) {
        self.shared.extras.stacks.on_change();
    }

    /// `TIMER_STACK_SETTLE`: 200 ms of quiet after the last change: one new listing.
    #[allow(dead_code)] // first caller: X9
    pub fn on_stack_timer(&mut self) {
        self.shared.extras.stacks.on_timer();
    }

    /// A popup closed (`wm::POPUP_CLOSED`): a stack popover that was open is over, and its watch goes with it.
    pub(super) fn stack_popup_closed(&mut self) {
        self.shared.extras.stacks.observe(false);
    }
}
