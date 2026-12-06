//! The hover preview on the dock's side (docs/window-switching.md 2.4b): the rules of `hover_preview::Machine` fed by
//! the pointer, its one timer, the preview's own signals and everything that ends it, and the two things a view shows for
//! it: no name label on the icon whose preview is open, and an auto-hiding dock that stays up meanwhile.
//!
//! The machine lives in [`Shared`] (one preview for all docks). A view feeds it from its pointer effects; what it
//! answers is applied at once for a close (a click that follows must not meet the preview's snapshot) and parked for an
//! open, which needs the bar's window ([`DockUi::run_preview`]).

use std::time::Instant;

use windows::Win32::{
    Foundation::HWND,
    UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT, VK_ESCAPE},
    UI::WindowsAndMessaging::{KillTimer, SetTimer},
};

use super::shared::Shared;
use super::{each, DockUi, View, TIMER_SLACK};
use crate::apps::{click, focus};
use crate::bar::window::BarWindow;
use crate::dock::hover_preview::{self, Action, Icon, Machine};
use crate::dock::items::Slot;
use crate::dock::wm;
use crate::popover::window_list::{
    self,
    preview::{self, Signal},
    Snapshot,
};
use crate::popup;
use dbb_win::backdrop::Rect;

/// The hover preview's state, shared by the docks.
#[derive(Default)]
pub(super) struct Preview {
    pub(super) machine: Machine,
    /// The icon to ask a preview for: set where the machine says so, taken by [`DockUi::run_preview`].
    to_open: Option<Icon>,
}

impl Preview {
    /// Does what the machine answered. A close happens now; an open waits for the dock (it needs the bar's window).
    pub(super) fn apply(&mut self, action: Option<Action>) {
        match action {
            Some(Action::Close) => {
                self.to_open = None;
                popup::close_pinned(preview::ID);
            }
            Some(Action::Open(icon)) => self.to_open = Some(icon),
            None => {}
        }
    }

    /// A click, a menu, a drag, the dock going away, Esc or a display change: the preview, or the wait for it, is over.
    pub(super) fn close(&mut self) {
        let action = self.machine.close(Instant::now());
        self.apply(action);
    }
}

impl View {
    /// The pointer is on slot `slot` (`None`: on no icon, or it left the dock). Feeds the machine, and takes from it which
    /// icon of this dock has a preview (its label hides at once, in the same turn).
    pub(super) fn preview_hover(&mut self, sh: &mut Shared, slot: Option<usize>) {
        let target = slot.and_then(|i| self.preview_target(i));
        let action = sh.preview.machine.hover(Instant::now(), target);
        sh.preview.apply(action);
        self.preview_hash = sh
            .preview
            .machine
            .open_icon()
            .filter(|i| i.bar == self.bar)
            .map(|i| i.hash);
    }

    /// The icon in slot `slot` when its app has a window to show (the click path's probe) and the setting allows it.
    pub(super) fn preview_target(&self, slot: usize) -> Option<Icon> {
        // Nothing is probed while the setting is off.
        if !self.settings.hover_previews {
            return None;
        }
        let item = self.slots.get(slot).and_then(Slot::item)?;
        let app = item.app.as_ref().filter(|_| !item.start)?;
        let (windows, _, _) = click::settle(&app.windows, focus::probe, focus::front_root());
        hover_preview::target(
            true,
            Icon {
                bar: self.bar,
                hash: item.hash(),
            },
            windows.len(),
            self.drag.is_some(),
        )
    }

    /// Asks for the preview of `icon` above it, from the windows the app has now. `false`: there is nothing to show (the
    /// icon or its windows are gone).
    fn preview_submit(&self, bar: &mut BarWindow, icon: Icon) -> bool {
        let Some((i, item)) = self.slots.iter().enumerate().find_map(|(i, s)| {
            s.item()
                .filter(|it| it.hash() == icon.hash)
                .map(|it| (i, it))
        }) else {
            return false;
        };
        let Some(app) = item.app.as_ref() else {
            return false;
        };
        let (windows, _, front) = click::settle(&app.windows, focus::probe, focus::front_root());
        let Some(anchor) = self.icon_anchor(bar, i) else {
            return false;
        };
        if windows.is_empty() {
            return false;
        }
        let snapshot = Snapshot::new(
            &item.name,
            app.id.clone(),
            item.target.clone(),
            &windows,
            front,
        );
        window_list::submit_preview(snapshot, anchor);
        true
    }

    /// The middle of the top edge of icon `i`, in screen pixels: where a list or a preview is placed above it.
    pub(super) fn icon_anchor(&self, bar: &mut BarWindow, i: usize) -> Option<popup::Anchor> {
        let r = self.frame.rects.get(i)?;
        let origin = bar.glass().rect();
        let (x, y) = (
            origin.left + (r.x + r.w / 2.0).round() as i32,
            origin.top + r.y.round() as i32,
        );
        Some(popup::Anchor::Above(Rect {
            left: x,
            top: y,
            right: x + 1,
            bottom: y + 1,
        }))
    }

    /// The preview of this dock's icon `hash` opened or closed (`None`): the label of that icon goes or comes back, and an
    /// auto-hiding dock is held up while the preview is open.
    fn set_preview(&mut self, bar: &mut BarWindow, hash: Option<u64>) {
        self.preview_hash = hash;
        self.set_hover(bar.glass(), self.state.hover);
        if !self.animator.is_animating() {
            self.render(bar.glass());
        }
        self.sync_hold(bar);
    }

    /// The label of `item_hash` shows (not while that icon's preview is open).
    pub(super) fn label_allowed_for(&self, item_hash: u64) -> bool {
        let open = self.preview_hash.map(|hash| Icon {
            bar: self.bar,
            hash,
        });
        hover_preview::label_shown(open, self.bar, item_hash)
    }

    /// The dock is on its way off the screen (it hides or slides to another monitor): its preview would stay behind.
    fn preview_dock_gone(&self) -> bool {
        self.slide.is_some() || self.ah.is_some_and(|m| !m.is_settled_shown())
    }
}

impl DockUi {
    /// After the pointer, the timer, a signal of the preview or a close: opens what the machine asked for, brings the views,
    /// the timer and the Esc hot key in line with it.
    pub(super) fn run_preview(&mut self, bars: &mut [crate::bar::window::BarWindow]) {
        if let Some(icon) = self.shared.preview.to_open.take() {
            let mut shown = false;
            each(&mut self.views, bars, |v, b| {
                if v.bar == icon.bar {
                    shown = v.preview_submit(b, icon);
                }
            });
            if !shown {
                self.shared.preview.machine.failed();
            }
        }
        let open = self.shared.preview.machine.open_icon();
        each(&mut self.views, bars, |v, b| {
            let want = open.filter(|i| i.bar == v.bar).map(|i| i.hash);
            if v.preview_hash != want {
                v.set_preview(b, want);
            }
        });
        self.sync_esc();
        self.sync_preview_timer();
    }

    /// Closes the hover preview, or the wait for it: a menu opened, the display changed, Esc, the setting went off.
    pub fn hover_close(&mut self, bars: &mut [BarWindow]) {
        self.shared.preview.close();
        self.run_preview(bars);
    }

    /// `dock.hover_previews` changed: the docks take it; off, an open preview closes.
    pub fn set_hover_previews(&mut self, bars: &mut [BarWindow], on: bool) {
        self.shared.settings.hover_previews = on;
        for v in &mut self.views {
            v.settings.hover_previews = on;
        }
        if !on {
            self.hover_close(bars);
        }
    }

    /// The preview told the dock something (`wm::PREVIEW`).
    pub(super) fn on_preview_signal(&mut self, bars: &mut [BarWindow], code: usize) {
        let now = Instant::now();
        match Signal::from_code(code) {
            Some(Signal::Entered) => self.shared.preview.machine.preview_entered(now),
            Some(Signal::Left) => self.shared.preview.machine.preview_left(now),
            Some(Signal::Closed) => self.shared.preview.machine.closed_by_preview(now),
            None => {}
        }
        self.run_preview(bars);
    }

    /// The delay or the grace ran out (`wm::PREVIEW_TIMER`).
    pub(super) fn on_preview_timer(&mut self, bars: &mut [BarWindow]) {
        // SAFETY: our own window and timer id.
        let _ = unsafe { KillTimer(Some(HWND(self.app_hwnd as *mut _)), wm::TIMER_PREVIEW) };
        self.preview_timer_at = None;
        let action = self
            .shared
            .preview
            .machine
            .timer(Instant::now() + TIMER_SLACK);
        self.shared.preview.apply(action);
        self.run_preview(bars);
    }

    /// An open preview whose dock hides or slides away closes with it. Nothing is read while none is open.
    pub(super) fn preview_dock_check(&mut self, bars: &mut [BarWindow]) {
        let Some(icon) = self.shared.preview.machine.open_icon() else {
            return;
        };
        let mut gone = false;
        each(&mut self.views, bars, |v, _| {
            gone |= v.bar == icon.bar && v.preview_dock_gone();
        });
        if gone {
            self.hover_close(bars);
        }
    }

    /// A dock window is going away: nothing of the preview may outlive it.
    pub(super) fn preview_forget(&mut self) {
        self.shared.preview.close();
        self.sync_esc();
        self.sync_preview_timer();
    }

    /// The one timer is set for the machine's deadline, or killed when it has none (nothing runs at rest).
    fn sync_preview_timer(&mut self) {
        let next = self.shared.preview.machine.deadline();
        if next == self.preview_timer_at {
            return;
        }
        self.preview_timer_at = next;
        let hwnd = Some(HWND(self.app_hwnd as *mut _));
        match next {
            Some(at) => {
                let ms = at
                    .saturating_duration_since(Instant::now())
                    .as_millis()
                    .clamp(1, u128::from(u32::MAX)) as u32;
                // SAFETY: our own window and timer id; setting the same id again restarts it.
                unsafe { SetTimer(hwnd, wm::TIMER_PREVIEW, ms, None) };
            }
            // SAFETY: as above; killing a timer that is not set fails, which is fine.
            None => unsafe {
                let _ = KillTimer(hwnd, wm::TIMER_PREVIEW);
            },
        }
    }

    /// Esc is a global hot key only while the pointer is on the open preview: it never has the keyboard focus (it must
    /// not take it from the user's window), so this is how Esc reaches us.
    fn sync_esc(&mut self) {
        let want = self.shared.preview.machine.wants_esc();
        if want == self.esc_armed {
            return;
        }
        self.esc_armed = want;
        let hwnd = Some(HWND(self.app_hwnd as *mut _));
        // SAFETY: plain calls with our own window and a fixed id; a failed registration (another program holds Esc) only
        // means Esc does not close the preview, and freeing a hot key that is not registered is an error value.
        unsafe {
            if want {
                if let Err(e) = RegisterHotKey(
                    hwnd,
                    wm::HOTKEY_ESC_PREVIEW,
                    MOD_NOREPEAT,
                    u32::from(VK_ESCAPE.0),
                ) {
                    log::debug!("dock: preview Esc hot key: {e}");
                }
            } else {
                let _ = UnregisterHotKey(hwnd, wm::HOTKEY_ESC_PREVIEW);
            }
        }
    }
}
