//! One bar as a window pair (docs/shell-design.md 4.1): the visible click-through window that carries the glass, and
//! an input window of the same rectangle whose window region is the glass shape (`dbb_win::hit_test`). W4a draws one
//! solid debug sprite per glass piece through the composition glass tree; W4b replaces the sprites with the real
//! glass and the wgpu overlay without changing this type's surface.
//!
//! Window procedures here never touch the app state (see `msgs`): they forward to explorer (`ABM_ACTIVATE`,
//! `ABM_WINDOWPOSCHANGED`) or post a message to the app window.

use std::sync::Once;

use dbb_glass::RectF;
use dbb_win::{
    comp::{CompHost, GlassLook, GlassSprite, GlassTarget, Veil, REQUIRED_EX_STYLE},
    hit_test::{apply_region, HitTest},
    window::set_window_rect,
};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, LoadCursorW, RegisterClassExW, SetLayeredWindowAttributes,
            SetWindowPos, ShowWindow, HWND_BOTTOM, HWND_TOPMOST, IDC_ARROW, LWA_ALPHA, SWP_NOACTIVATE, SWP_NOMOVE,
            SWP_NOSIZE, SW_SHOWNOACTIVATE, WM_ACTIVATE, WM_DPICHANGED, WM_ERASEBKGND, WM_MOUSEACTIVATE,
            WM_WINDOWPOSCHANGED, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
            WS_EX_TRANSPARENT, WS_POPUP,
        },
    },
};

use super::{input_spans, Edge, Piece, Rect};
use crate::appbar::{self, AppBar, ABN_FULLSCREENAPP, ABN_POSCHANGED};
use crate::msgs::{self, WM_APP_ABN};

const CLASS_TOP_BAR: PCWSTR = w!("DesktopButBetter.TopBar");
const CLASS_DOCK: PCWSTR = w!("DesktopButBetter.Dock");
const CLASS_INPUT: PCWSTR = w!("DesktopButBetter.Input");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    TopBar,
    Dock,
}

impl Kind {
    fn class(self) -> PCWSTR {
        match self {
            Kind::TopBar => CLASS_TOP_BAR,
            Kind::Dock => CLASS_DOCK,
        }
    }

    pub fn edge(self) -> Edge {
        match self {
            Kind::TopBar => Edge::Top,
            Kind::Dock => Edge::Bottom,
        }
    }

    /// The solid colour of the debug sprite (premultiplied by the compositor): blue islands, orange dock.
    fn debug_colour(self) -> [f32; 4] {
        match self {
            Kind::TopBar => [0.16, 0.42, 0.85, 0.92],
            Kind::Dock => [0.92, 0.50, 0.12, 0.92],
        }
    }
}

unsafe extern "system" fn bar_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(3), // MA_NOACTIVATE
        WM_ERASEBKGND => LRESULT(1),
        WM_APP_ABN => {
            match wp.0 as u32 {
                ABN_POSCHANGED | ABN_FULLSCREENAPP => msgs::post_appbar(wp.0 as u32, lp.0, hwnd.0 as isize),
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
        WM_WINDOWPOSCHANGED => {
            appbar::window_pos_changed(hwnd);
            // SAFETY: as above.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        // SAFETY: as above.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

unsafe extern "system" fn input_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(3), // MA_NOACTIVATE
        WM_ERASEBKGND => LRESULT(1),
        // SAFETY: forwarding the message this procedure was called with.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn register_classes() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: plain calls; the class names are literals and the procedures are `extern "system"`.
        unsafe {
            let instance = GetModuleHandleW(None).unwrap_or_default();
            let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
            for (name, proc) in [
                (CLASS_TOP_BAR, bar_proc as unsafe extern "system" fn(_, _, _, _) -> _),
                (CLASS_DOCK, bar_proc),
                (CLASS_INPUT, input_proc),
            ] {
                let class = WNDCLASSEXW {
                    cbSize: size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(proc),
                    hInstance: instance.into(),
                    hCursor: cursor,
                    lpszClassName: name,
                    ..Default::default()
                };
                if RegisterClassExW(&class) == 0 {
                    log::error!("RegisterClassExW failed for a bar window class");
                }
            }
        }
    });
}

fn create_window(class: PCWSTR, ex: windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE, rect: Rect) -> Result<HWND, String> {
    // SAFETY: plain calls with literals and values; the window is destroyed by `BarWindow::drop`.
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e}"))?;
        CreateWindowExW(
            ex,
            class,
            w!("desktop-but-better"),
            WS_POPUP,
            rect.left,
            rect.top,
            rect.width().max(1),
            rect.height().max(1),
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| format!("CreateWindowExW: {e}"))
    }
}

fn debug_look(colour: [f32; 4]) -> GlassLook {
    GlassLook {
        extra_sigma_px: 0.0,
        saturation: 1.0,
        veil: Veil { amount: 0.0, base: [0.0; 3], slope: 0.0 },
        opacity: 1.0,
        fallback: colour,
    }
}

/// A top bar or the dock: the window pair, its glass pieces and its app-bar registration.
pub struct BarWindow {
    kind: Kind,
    /// The monitor device (`\\.\DISPLAY1`) the bar sits on.
    pub device: String,
    visible: HWND,
    input: HWND,
    hit: HitTest,
    // Dropped before the windows (`Drop` below): the glass tree must not outlive its window.
    sprites: Vec<GlassSprite>,
    target: Option<GlassTarget>,
    rect: Rect,
    pieces: Vec<Piece>,
    region_for: Option<(Vec<Piece>, (i32, i32))>,
    shown: bool,
    topmost: bool,
    pub appbar: AppBar,
    /// The guard knows this bar's HWND (`DBB_APPBAR_ADD` sent).
    pub announced: bool,
    /// The bar wants an app-bar reservation (`dock.space = reserve`; top bars always).
    pub reserves: bool,
}

impl BarWindow {
    /// Makes the pair hidden at `rect` (the real place comes from the first `place`).
    pub fn create(kind: Kind, device: &str, host: &CompHost, rect: Rect) -> Result<Self, String> {
        register_classes();
        let ex = REQUIRED_EX_STYLE | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
        let visible = create_window(kind.class(), ex | WS_EX_LAYERED | WS_EX_TRANSPARENT, rect)?;
        let input = match create_window(CLASS_INPUT, ex, rect) {
            Ok(h) => h,
            Err(e) => {
                // SAFETY: the window was made above and is destroyed once.
                let _ = unsafe { DestroyWindow(visible) };
                return Err(e);
            }
        };
        let mut bar = Self {
            kind,
            device: device.to_string(),
            visible,
            input,
            hit: HitTest::new(input),
            sprites: Vec::new(),
            target: None,
            rect,
            pieces: Vec::new(),
            region_for: None,
            shown: false,
            topmost: true,
            appbar: AppBar::new(visible, kind.edge()),
            announced: false,
            reserves: true,
        };
        // SAFETY: our window; the layered window needs its alpha set before it is shown.
        if let Err(e) = unsafe { SetLayeredWindowAttributes(visible, Default::default(), 255, LWA_ALPHA) } {
            return Err(format!("SetLayeredWindowAttributes: {e}"));
        }
        bar.target = Some(
            GlassTarget::new(host, visible, [rect.width() as f32, rect.height() as f32]).map_err(|e| e.to_string())?,
        );
        Ok(bar)
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// The bar window the app-bar API and the guard know.
    pub fn hwnd(&self) -> isize {
        self.visible.0 as isize
    }

    /// Both windows, for the fullscreen watchers' ignore list.
    pub fn hwnds(&self) -> [isize; 2] {
        [self.visible.0 as isize, self.input.0 as isize]
    }

    /// Puts the pair at `rect` with `pieces` (window pixels) of glass and shapes the input region like them. Only
    /// what changed is touched. The first call shows the windows without activating them.
    pub fn place(&mut self, rect: Rect, pieces: &[Piece]) -> Result<(), String> {
        let size_changed = rect.width() != self.rect.width() || rect.height() != self.rect.height();
        if rect != self.rect {
            set_window_rect(self.visible, rect.left, rect.top, Some((rect.width().max(1) as u32, rect.height().max(1) as u32)))?;
            self.hit.follow((rect.left, rect.top, rect.right, rect.bottom))?;
            self.rect = rect;
        }
        let target = self.target.as_ref().ok_or("no glass target")?;
        if size_changed {
            target.set_size([rect.width() as f32, rect.height() as f32]).map_err(|e| e.to_string())?;
        }
        if self.pieces != pieces || size_changed {
            while self.sprites.len() > pieces.len() {
                if let Some(s) = self.sprites.pop() {
                    let _ = target.remove_sprite(&s);
                }
            }
            while self.sprites.len() < pieces.len() {
                let mut s = target.add_sprite(&debug_look(self.kind.debug_colour())).map_err(|e| e.to_string())?;
                s.set_fallback(true).map_err(|e| e.to_string())?;
                self.sprites.push(s);
            }
            for (s, p) in self.sprites.iter_mut().zip(pieces) {
                let r = p.rect;
                s.set_rect(RectF { x: r.left as f32, y: r.top as f32, w: r.width() as f32, h: r.height() as f32 }, p.radius as f32)
                    .map_err(|e| e.to_string())?;
            }
            target.commit().map_err(|e| e.to_string())?;
            self.pieces = pieces.to_vec();
        }
        let region = (self.pieces.clone(), (rect.width(), rect.height()));
        if self.region_for.as_ref() != Some(&region) {
            apply_region(self.input, &input_spans(&self.pieces), (0, 0))?;
            self.region_for = Some(region);
        }
        if !self.shown {
            // SAFETY: our windows; `SW_SHOWNOACTIVATE` never takes the foreground.
            unsafe {
                let _ = ShowWindow(self.visible, SW_SHOWNOACTIVATE);
                let _ = ShowWindow(self.input, SW_SHOWNOACTIVATE);
            }
            self.shown = true;
        }
        Ok(())
    }

    /// Topmost (normal) or at the bottom of the z-order (a fullscreen app runs on this monitor, 4.4). Never
    /// activates.
    pub fn set_topmost(&mut self, topmost: bool) {
        if self.topmost == topmost {
            return;
        }
        let after = if topmost { HWND_TOPMOST } else { HWND_BOTTOM };
        for h in [self.visible, self.input] {
            // SAFETY: our windows; no move, no size, no activation.
            let _ = unsafe { SetWindowPos(h, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        }
        self.topmost = topmost;
    }
}

impl Drop for BarWindow {
    fn drop(&mut self) {
        self.appbar.remove();
        self.sprites.clear();
        self.target = None;
        // SAFETY: our windows, destroyed once, after the glass tree that targets one of them.
        unsafe {
            let _ = DestroyWindow(self.input);
            let _ = DestroyWindow(self.visible);
        }
    }
}
