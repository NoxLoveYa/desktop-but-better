//! One bar as a `GlassWindow` (docs/shell-design.md 4.1) plus its app-bar registration: the visible click-through window
//! that carries the DWM glass and the wgpu overlay, and an input window of the same rectangle shaped like the glass
//! (`dbb_win::hit_test`). The glass, the overlay and the redraw-on-change are the window's (`glass_window`); this type
//! adds what only a bar has: the screen edge it reserves, the guard's knowledge of it, the monitor it belongs to.
//!
//! Window procedures here never touch the app state (see `msgs`): they forward to explorer (`ABM_ACTIVATE`,
//! `ABM_WINDOWPOSCHANGED`, both only for a registered bar, the second once after the moves stop; `appbar::notice`) or
//! post a message to the app window.

use dbb_win::{comp::CompHost, hit_test::Span};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        UI::WindowsAndMessaging::{
            DefWindowProcW, WM_ACTIVATE, WM_DPICHANGED, WM_TIMER, WM_WINDOWPOSCHANGED,
        },
    },
};

use super::{input_spans, render, Edge, Piece, Rect};
use crate::appbar::{self, AppBar, ABN_FULLSCREENAPP, ABN_POSCHANGED};
use crate::glass_window::{default_proc, GlassWindow, Look, Spec};
use crate::msgs::{self, WM_APP_ABN};

const CLASS_TOP_BAR: PCWSTR = w!("DesktopButBetter.TopBar");
const CLASS_DOCK: PCWSTR = w!("DesktopButBetter.Dock");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    TopBar,
    Dock,
}

impl Kind {
    fn spec(self) -> Spec {
        match self {
            Kind::TopBar => Spec {
                class: CLASS_TOP_BAR,
                proc: bar_proc,
            },
            Kind::Dock => Spec {
                class: CLASS_DOCK,
                proc: bar_proc,
            },
        }
    }

    pub fn edge(self) -> Edge {
        match self {
            Kind::TopBar => Edge::Top,
            Kind::Dock => Edge::Bottom,
        }
    }
}

unsafe extern "system" fn bar_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_APP_ABN => {
            match wp.0 as u32 {
                ABN_POSCHANGED | ABN_FULLSCREENAPP => {
                    msgs::post_appbar(wp.0 as u32, lp.0, hwnd.0 as isize)
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            // The suggested rectangle is ignored: the bar places itself from its monitor (4.1).
            msgs::post_monitors();
            LRESULT(0)
        }
        WM_ACTIVATE => {
            appbar::activate(hwnd);
            // SAFETY: forwarding the message this procedure was called with.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        // Arms the one delayed `ABM_WINDOWPOSCHANGED` of a registered bar (none for any other); never a call per move.
        WM_WINDOWPOSCHANGED => {
            appbar::window_pos_changed(hwnd);
            // SAFETY: as above.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_TIMER if wp.0 == appbar::TIMER_POS => {
            appbar::pos_timer(hwnd);
            LRESULT(0)
        }
        // Never activates, paints nothing.
        // SAFETY: forwarding the message this procedure was called with.
        _ => unsafe { default_proc(hwnd, msg, wp, lp) },
    }
}

/// A top bar or the dock: the glass window and its app-bar registration.
pub struct BarWindow {
    kind: Kind,
    /// The monitor device (`\\.\DISPLAY1`) the bar sits on.
    pub device: String,
    /// The app-bar registration, removed before the window goes (the field order is the drop order).
    pub appbar: AppBar,
    glass: GlassWindow,
    pieces: Vec<Piece>,
    /// `place` ran at least once: the window has its rectangle and its glass.
    placed: bool,
    /// The guard knows this bar's HWND (`DBB_APPBAR_ADD` sent).
    pub announced: bool,
    /// The bar wants an app-bar reservation (`dock.space = reserve`; top bars always).
    pub reserves: bool,
}

impl BarWindow {
    /// Makes the pair hidden at `rect` (the real place comes from the first `place`).
    pub fn create(kind: Kind, device: &str, host: &CompHost, rect: Rect) -> Result<Self, String> {
        let glass = GlassWindow::new(host, &kind.spec(), rect)?;
        let appbar = AppBar::new(HWND(glass.hwnd() as *mut _), kind.edge());
        Ok(Self {
            kind,
            device: device.to_string(),
            appbar,
            glass,
            pieces: Vec::new(),
            placed: false,
            announced: false,
            reserves: true,
        })
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// The bar window the app-bar API and the guard know.
    pub fn hwnd(&self) -> isize {
        self.glass.hwnd()
    }

    /// The windows are on the screen (shown once the GPU side could draw them).
    pub fn is_shown(&self) -> bool {
        self.glass.is_shown()
    }

    /// Both windows, for the fullscreen watchers' ignore list.
    pub fn hwnds(&self) -> [isize; 2] {
        self.glass.hwnds()
    }

    /// The glass window, for the content of the bar (icons, text, per-frame glass): W7a and W7b draw through it.
    #[allow(dead_code)] // first caller: the dock and top bar content (W7a, W7b)
    pub fn glass(&mut self) -> &mut GlassWindow {
        &mut self.glass
    }

    /// The look in use now: the app's, with the scheme refraction's luma rule chose while it is live.
    pub fn look(&self) -> &Look {
        self.glass.look()
    }

    /// Puts the pair at `rect` with `pieces` (window pixels) of glass, shapes the input region like them and draws
    /// whatever changed. Only what changed is touched. The first call shows the windows without activating them.
    pub fn place(&mut self, rect: Rect, pieces: &[Piece]) -> Result<(), String> {
        self.glass.move_to(rect)?;
        if self.pieces != pieces {
            self.pieces = pieces.to_vec();
        }
        render::set_pieces(&mut self.glass, &self.pieces);
        self.glass.set_input(&input_spans(&self.pieces))?;
        self.placed = true;
        crate::trace::timed("glass draw (dock)", || self.glass.draw());
        self.glass.show();
        Ok(())
    }

    /// The top bar: the pair at `rect`, with no glass or with glass pieces: the flat full-width `background` strip
    /// (`top_bar.background`) and the `plates` behind single elements (`top_bar.item_background.*`), and the input window
    /// takes the mouse only on `areas` (window pixels), never on the glass; everywhere else the mouse goes to what is
    /// under the bar. Without a piece the window has no glass and no refraction source. Draws whatever changed and shows
    /// the windows on the first call.
    pub fn place_flat(
        &mut self,
        rect: Rect,
        background: Option<Piece>,
        plates: &[Piece],
        areas: &[Rect],
    ) -> Result<(), String> {
        self.glass.move_to(rect)?;
        self.pieces.clear();
        self.pieces.extend(background);
        self.pieces.extend_from_slice(plates);
        render::set_top_bar_pieces(&mut self.glass, background, plates);
        let spans: Vec<Span> = areas
            .iter()
            .filter(|r| r.width() > 0 && r.height() > 0)
            .map(|r| (r.left, r.top, r.right, r.bottom))
            .collect();
        self.glass.set_input(&spans)?;
        self.placed = true;
        crate::trace::timed("glass draw (top bar)", || self.glass.draw());
        self.glass.show();
        Ok(())
    }

    /// A new look (settings or system change): redraws when it differs from the one in use. Before the first `place`
    /// the look is only remembered (nothing is drawn into a window that has no place yet).
    pub fn set_look(&mut self, look: Look) {
        self.glass.set_look(look);
        if self.placed {
            self.glass.draw();
        }
    }

    /// The system changed under the glass (theme, transparency, high contrast, a lost GPU): takes `look`, draws again
    /// from the model, and builds the GPU side again if it failed or was lost.
    pub fn apply_system(&mut self, look: Look) {
        self.glass.set_look(look);
        if self.placed {
            self.glass.refresh();
        }
    }

    /// Topmost (normal) or at the bottom of the z-order (a fullscreen app runs on this monitor, 4.4). Never
    /// activates.
    pub fn set_topmost(&mut self, topmost: bool) {
        self.glass.set_topmost(topmost);
    }
}

impl Drop for BarWindow {
    fn drop(&mut self) {
        // The reservation first; then the glass window drops its trees and destroys its windows.
        self.appbar.remove();
    }
}
