//! The dock extras in the app (`docs/dock-extras.md` 9.4): OLE, the jump list options, the stack popover and what its
//! picks do, and the hot corners. The dock's own parts (the bin, the drop target, the stack's state) are routed straight
//! to `DockUi` by `proc::extras_message`; the wait set entry of the open stack's folder is `run::wait_set`.
//!
//! Nothing here polls: every entry is a message, a timer or a signal that exists only while its feature has something to
//! say.

use std::path::PathBuf;

use windows::Win32::{
    Foundation::HWND,
    System::Ole::{OleInitialize, OleUninitialize},
};

use crate::corners::{self, actions, Fired, Outcome, Screen};
use crate::dock::menus::{set_jump_options, JumpOptions};
use crate::menus::Pending;
use crate::monitors::MonitorDesc;
use crate::msgs;
use crate::popover::{
    self,
    stack::{Action, Pick},
};
use crate::popup::Anchor;
use crate::reentry::Tag;

use super::{with_app, App, APP};

/// `OleInitialize` on the UI thread, after `CompHost::new` (which called `RoInitialize`): the drop targets and the drag
/// out need it (docs/dock-extras.md 2.2). `false`: it failed, said once, and the drop target and the drag out are off for
/// the run; everything else works.
pub(super) fn init_ole() -> bool {
    // SAFETY: a plain call on the thread that runs the message loop; balanced by [`end_ole`] when it worked.
    match unsafe { OleInitialize(None) } {
        Ok(()) => true,
        Err(e) => {
            log::warn!("OleInitialize: {e}; no drop target and no drag out for this run");
            false
        }
    }
}

/// `OleUninitialize` (when [`init_ole`] worked), after every window that held a drop target is gone and the clipboard
/// holds what a stack's "Copy" put there.
pub(super) fn end_ole(on: bool) {
    if on {
        dbb_win::shell_item::flush_clipboard();
        // SAFETY: pairs with the successful `OleInitialize` of [`init_ole`], on the same thread.
        unsafe { OleUninitialize() };
    }
}

/// The monitors as the corners see them: `hidden` lists the devices with a fullscreen app that hides the bars.
fn screens_of(monitors: &[MonitorDesc], hidden: &[String]) -> Vec<Screen> {
    monitors
        .iter()
        .map(|m| Screen {
            rect: m.rect,
            fullscreen: hidden.contains(&m.device),
        })
        .collect()
}

/// `WM_APP_DRAG_OUT`: the stack popover closed with a pick (or several). The drag and the shell's menu run a loop of their
/// own, so they run here with no borrow of the app (`docs/dock-extras.md` 4.5, K6); the others are jobs of the app.
pub(super) fn on_stack_picks(tag: Tag) {
    while let Some(Pick { action, path }) = popover::stack::take_pick() {
        match action {
            Action::DragOut(_) => drag_out(path),
            Action::Menu {
                at, shell: true, ..
            } => shell_menu(path, at),
            action => {
                with_app(tag, move |a| a.on_stack_pick(action, path));
            }
        }
    }
}

/// The window that owns a drag: the first dock's input window (the shell's drag image and the drop target of our own
/// bin live on this thread), else the app window.
fn owner() -> HWND {
    let dock = APP
        .with(|serial| serial.peek(|a| a.docks.first().map(|d| d.hwnds()[1])))
        .flatten();
    HWND(dock.unwrap_or_else(msgs::app_hwnd) as *mut _)
}

/// The drag of one file, the button still held. Blocks in OLE's loop until the drop.
fn drag_out(path: PathBuf) {
    if let Err(e) = dbb_win::ole::drag_paths(owner(), std::slice::from_ref(&path)) {
        log::warn!("folder stack: cannot drag an item: {e}");
    }
}

/// The shell's own context menu of `path` at the screen point `at` (Shift + right click). It blocks in the menu's loop;
/// the app window forwards the menu's messages (`app_proc`).
fn shell_menu(path: PathBuf, at: (i32, i32)) {
    let owner = HWND(msgs::app_hwnd() as *mut _);
    if let Err(e) = dbb_win::shell_item::context_menu(owner, &path, at) {
        log::warn!("folder stack: {e}");
    }
}

impl App {
    // --- the folder stacks ---------------------------------------------------------------------------------------

    /// `WM_APP_STACK`: a listing came, a thumbnail came, or a click on a stack asked for its popover. The popover opens
    /// above the stack's icon, and the dock is told how it went (a popover that did not come lets the dock go).
    pub(super) fn on_stack(&mut self) {
        let Some(anchor) = self.dock_ui.on_stack(&mut self.docks) else {
            return;
        };
        // A window the user asked for: a hover preview under it goes.
        self.dock_ui.hover_close(&mut self.docks);
        self.open_popover(popover::Request::Stack { anchor });
        self.dock_ui.stack_opened(&mut self.docks);
    }

    /// What a pick of the closed stack popover asks for, except the drag and the shell's menu ([`on_stack_picks`]).
    pub(super) fn on_stack_pick(&mut self, action: Action, path: PathBuf) {
        match action {
            Action::Open(_) | Action::OpenFolder => crate::menus::open_path(&path),
            Action::Trash(_) => self.dock_ui.bin_recycle(vec![path]),
            Action::Menu { at, .. } => crate::menus::submit(Pending::StackItem {
                anchor: Anchor::Point { x: at.0, y: at.1 },
                path,
            }),
            // Run outside the app's cell.
            Action::DragOut(_) => {}
        }
    }

    /// The user picked row `id` of the open menu.
    pub(super) fn on_menu_pick(&mut self, id: u32) {
        let Some(ctx) = crate::menus::take_active() else {
            return;
        };
        match crate::menus::resolve(id, &ctx, &self.settings) {
            // The bin is the dock's: its worker deletes and empties, then queries.
            crate::menus::Outcome::ItemTrash(path) => self.dock_ui.bin_recycle(vec![path]),
            crate::menus::Outcome::EmptyBin => self.dock_ui.bin_empty(),
            outcome => crate::menus::perform(outcome),
        }
    }

    // --- jump lists ----------------------------------------------------------------------------------------------

    /// `dock.jump_lists` and `dock.jump_list_items` go to the icon menu's jump list worker (at start and when they change).
    pub(super) fn sync_jump_options(&self) {
        set_jump_options(JumpOptions {
            enabled: self.settings.dock.jump_lists,
            items: self.settings.dock.jump_list_items,
        });
    }

    // --- hot corners ---------------------------------------------------------------------------------------------

    /// The corner windows follow `hot_corners.*` and the monitors (at start, on a settings change and on a monitor change).
    pub(super) fn sync_corners(&mut self) {
        let screens = screens_of(&self.monitors, &self.fullscreen_devices());
        self.corners.apply(&self.settings.hot_corners, &screens);
        self.corners.raise_all();
    }

    /// A fullscreen app came or went on a monitor: its corner windows hide or come back (only a change does anything).
    pub(super) fn sync_corner_fullscreen(&mut self) {
        let hidden = self.fullscreen_devices();
        for (i, m) in self.monitors.iter().enumerate() {
            self.corners.set_fullscreen(i, hidden.contains(&m.device));
        }
    }

    /// `WM_APP_CORNER`: a corner window's visit, dwell, leave or button.
    pub(super) fn on_corner(&mut self, hwnd: isize, lparam: isize) {
        let popup_open = crate::popup::is_open();
        match self
            .corners
            .on_message(hwnd, lparam, self.switch.locked(), popup_open)
        {
            Outcome::Nothing => {}
            Outcome::Fire(fired) => self.run_corner(&fired),
            // The press on the corner pixel goes on to the bar that has input there (its input window then closes a panel
            // that holds no mouse capture, `on_input`); where none has, it is lost (D4), but it is still a click away from
            // that panel: the corner window never activates, so nothing else would close it.
            Outcome::Press(press) => {
                if !corners::hand_over(hwnd, &press) {
                    log::debug!(
                        "hot corner: no bar of ours at {:?}; the press is lost",
                        press.point
                    );
                    if crate::glass_window::is_press(press.msg) {
                        crate::popup::dismiss_unheld();
                    }
                }
            }
        }
    }

    fn run_corner(&self, fired: &Fired) {
        let screens = screens_of(&self.monitors, &self.fullscreen_devices());
        if let Some(ctx) = corner_context(&screens, fired.monitor, self.settings.launcher.enabled) {
            actions::run(fired, &ctx);
        }
    }
}

/// What a corner's action needs: the corner's monitor, and whether a fullscreen app runs on **any** monitor. A synthetic
/// Win key (decision D3) goes to the foreground window wherever it is, so a game on another monitor must stop it too.
fn corner_context(
    screens: &[Screen],
    monitor: usize,
    launcher_enabled: bool,
) -> Option<actions::Context> {
    let screen = screens.get(monitor)?;
    Some(actions::Context {
        monitor: screen.rect,
        launcher_enabled,
        fullscreen: screens.iter().any(|s| s.fullscreen),
    })
}

#[cfg(test)]
mod tests;
