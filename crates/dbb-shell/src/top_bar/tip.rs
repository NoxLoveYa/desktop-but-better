//! The tip of a tray icon in the top bar: the text the app gave the icon, in a small label under it after the pointer
//! rested on the icon (docs/visual-design.md 4). It is the system's tooltip control in tracking mode (one window, made on
//! first use on the UI thread, hidden between tips): it never takes the activation or the mouse, and it needs no window of
//! ours. The look is the system's, not our glass: a glass label would be a window of its own on every bar.
//!
//! [`left_of`] (where the label goes) is pure; the rest is the control's messages.

use std::cell::Cell;
use std::time::{Duration, Instant};

use windows::{
    core::PWSTR,
    Win32::{
        Foundation::{HWND, LPARAM, RECT, WPARAM},
        Graphics::Gdi::{
            CreateFontIndirectW, DeleteObject, DrawTextW, GetDC, ReleaseDC, SelectObject,
            DT_CALCRECT, DT_NOPREFIX, DT_WORDBREAK, HGDIOBJ,
        },
        UI::{
            Controls::{
                InitCommonControlsEx, ICC_WIN95_CLASSES, INITCOMMONCONTROLSEX, TOOLTIPS_CLASSW,
                TTF_ABSOLUTE, TTF_TRACK, TTM_ADDTOOLW, TTM_GETMARGIN, TTM_SETMAXTIPWIDTH,
                TTM_SETTOOLINFOW, TTM_TRACKACTIVATE, TTM_TRACKPOSITION, TTS_ALWAYSTIP,
                TTS_NOPREFIX, TTTOOLINFOW,
            },
            HiDpi::SystemParametersInfoForDpi,
            WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, SendMessageW, CW_USEDEFAULT, NONCLIENTMETRICSW,
                SPI_GETNONCLIENTMETRICS, WM_GETFONT, WM_SETFONT, WS_EX_TOPMOST, WS_POPUP,
            },
        },
    },
};

/// The widest a tip gets before it wraps, in pixels at 96 dpi.
const MAX_WIDTH: i32 = 480;
/// The tool's id: there is one tool, the tip.
const TOOL_ID: usize = 1;

thread_local! {
    /// The tooltip window (0: not made yet) and whether a tip is shown. UI thread only.
    static TIP: Cell<isize> = const { Cell::new(0) };
    static SHOWN: Cell<bool> = const { Cell::new(false) };
    /// The system refused the control or its tool: no tip is tried again (one log line, then silence).
    static FAILED: Cell<bool> = const { Cell::new(false) };
    /// The dpi the control's font and width are made for (0: none yet) and the font (a `HFONT`; 0: the control's own).
    static LOOK: Cell<(u32, isize)> = const { Cell::new((0, 0)) };
}

/// The left edge of a label `w` wide centred on `cx`, kept inside `[min, max]` (the work area of the monitor): the label
/// of an icon near the edge of the screen slides in instead of going off it.
pub fn left_of(cx: i32, w: i32, min: i32, max: i32) -> i32 {
    let left = cx - w / 2;
    if w >= max - min {
        return min;
    }
    left.clamp(min, max - w)
}

/// `TTTOOLINFOW`'s size without `lpReserved` (comctl32 version 6's addition): the exe has no version 6 manifest, so the
/// version 5 control rejects the full size (`TTM_ADDTOOLW` fails without a word). The version 6 control takes this size too.
const TOOLINFO_SIZE: u32 = std::mem::offset_of!(TTTOOLINFOW, lpReserved) as u32;

fn tool(owner: HWND, text: Option<&mut Vec<u16>>) -> TTTOOLINFOW {
    TTTOOLINFOW {
        cbSize: TOOLINFO_SIZE,
        uFlags: TTF_TRACK | TTF_ABSOLUTE,
        hwnd: owner,
        uId: TOOL_ID,
        lpszText: text.map_or(PWSTR::null(), |t| PWSTR(t.as_mut_ptr())),
        ..Default::default()
    }
}

/// The tooltip control, made on first use. `None` when the system refuses it (no tip then).
fn control(owner: HWND) -> Option<HWND> {
    let made = TIP.with(Cell::get);
    if made != 0 {
        return Some(HWND(made as *mut _));
    }
    if FAILED.with(Cell::get) {
        return None;
    }
    // SAFETY: plain calls on a window made here, for `owner`'s thread; the tool's text is copied by the control.
    unsafe {
        let init = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_WIN95_CLASSES,
        };
        let _ = InitCommonControlsEx(&init);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST,
            TOOLTIPS_CLASSW,
            None,
            WS_POPUP | WINDOW_STYLE_TT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            Some(owner),
            None,
            None,
            None,
        )
        .inspect_err(|e| {
            FAILED.with(|f| f.set(true));
            log::warn!("top bar tip: no tooltip control ({e}); icons show no tip");
        })
        .ok()?;
        let mut empty = vec![0u16; 1];
        let info = tool(owner, Some(&mut empty));
        if SendMessageW(
            hwnd,
            TTM_ADDTOOLW,
            None,
            Some(LPARAM(&info as *const _ as isize)),
        )
        .0 == 0
        {
            // A control without its tool shows nothing: it goes, and the tips with it.
            FAILED.with(|f| f.set(true));
            log::warn!("top bar tip: the tooltip control refused its tool (TTM_ADDTOOLW); icons show no tip");
            let _ = DestroyWindow(hwnd);
            return None;
        }
        TIP.with(|t| t.set(hwnd.0 as isize));
        Some(hwnd)
    }
}

/// The system's status font at `dpi`, made again (and the width of a tip, which scales with it) when the dpi differs from
/// the one the control has.
fn fit_to_dpi(hwnd: HWND, dpi: u32) {
    let dpi = dpi.max(96);
    let (have, old) = LOOK.with(Cell::get);
    if have == dpi {
        return;
    }
    let mut metrics = NONCLIENTMETRICSW {
        cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    // SAFETY: plain calls; `metrics` is a live local of the size it says, the font is the control's until it is replaced.
    unsafe {
        let got = SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            metrics.cbSize,
            Some(&mut metrics as *mut _ as *mut core::ffi::c_void),
            0,
            dpi,
        );
        let made = if got.is_ok() {
            CreateFontIndirectW(&metrics.lfStatusFont).0 as isize
        } else {
            0
        };
        // A font that could not be made leaves the old one in the control (and in `LOOK`): it is neither deleted nor lost.
        let font = if made != 0 { made } else { old };
        if made != 0 {
            SendMessageW(
                hwnd,
                WM_SETFONT,
                Some(WPARAM(made as usize)),
                Some(LPARAM(0)),
            );
        }
        SendMessageW(
            hwnd,
            TTM_SETMAXTIPWIDTH,
            None,
            Some(LPARAM(scaled(MAX_WIDTH, dpi) as isize)),
        );
        if made != 0 && old != 0 {
            let _ = DeleteObject(HGDIOBJ(old as *mut _));
        }
        LOOK.with(|l| l.set((dpi, font)));
    }
}

/// `px` (at 96 dpi) at `dpi`.
fn scaled(px: i32, dpi: u32) -> i32 {
    (i64::from(px) * i64::from(dpi.max(96)) / 96) as i32
}

/// The style bits of the control as `WINDOW_STYLE` (the control's own flags are plain numbers).
const WINDOW_STYLE_TT: windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE =
    windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX);

/// The width of the label for `text` (a nul-ended UTF-16 string): the text as the control wraps it, plus its margins and
/// borders. Measured here with GDI, not with `TTM_GETBUBBLESIZE`: version 5 of the control reads its *current* tool in that
/// message and dereferences null while no tip is active (crash in `comctl32!TTGetTipSize`, dump of 2026-12-06 01:39).
fn bubble_width(hwnd: HWND, text: &[u16], dpi: u32) -> i32 {
    let mut margin = RECT::default();
    let mut area = RECT {
        left: 0,
        top: 0,
        right: scaled(MAX_WIDTH, dpi),
        bottom: 0,
    };
    // SAFETY: plain calls; the DC is released, the font is selected for the measure and put back, `margin`/`area` are live
    // locals, and `wide` is a copy of the text without its nul.
    unsafe {
        SendMessageW(
            hwnd,
            TTM_GETMARGIN,
            None,
            Some(LPARAM(&mut margin as *mut _ as isize)),
        );
        let font = match LOOK.with(Cell::get).1 {
            0 => SendMessageW(hwnd, WM_GETFONT, None, None).0,
            made => made,
        };
        let dc = GetDC(Some(hwnd));
        if dc.is_invalid() {
            return scaled(MAX_WIDTH, dpi);
        }
        let old = (font != 0).then(|| SelectObject(dc, HGDIOBJ(font as *mut _)));
        let mut wide = text.strip_suffix(&[0]).unwrap_or(text).to_vec();
        DrawTextW(
            dc,
            &mut wide,
            &mut area,
            DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX,
        );
        if let Some(old) = old {
            SelectObject(dc, old);
        }
        ReleaseDC(Some(hwnd), dc);
    }
    width_of(area.right - area.left, margin.left + margin.right)
}

/// The label for text `text` wide with `margins` (left plus right) in all: the control adds a one pixel border each side.
fn width_of(text: i32, margins: i32) -> i32 {
    text.max(0) + margins.max(0) + 2
}

/// Shows `text` under the point `(cx, y)` (screen pixels), centred on `cx` and kept inside `[min_x, max_x]`; a tip that is
/// shown already is replaced. `owner`: the app window; `dpi`: the bar's, for the font and the width.
pub fn show(owner: HWND, text: &str, cx: i32, y: i32, min_x: i32, max_x: i32, dpi: u32) {
    let Some(hwnd) = control(owner) else { return };
    fit_to_dpi(hwnd, dpi);
    let mut wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let info = tool(owner, Some(&mut wide));
    let at = &info as *const _ as isize;
    let mut marks = Marks::new();
    // SAFETY: plain messages to our own control; `info` and `wide` outlive the calls, and the control copies the text.
    unsafe {
        SendMessageW(hwnd, TTM_SETTOOLINFOW, None, Some(LPARAM(at)));
        marks.mark("set text");
        let w = bubble_width(hwnd, &wide, dpi);
        marks.mark("measure");
        let x = left_of(cx, w, min_x, max_x);
        // `MAKELONG(x, y)`: two signed 16-bit words, negative on a monitor left of or above the primary.
        let pos = (i32::from(y as i16) << 16 | (x as i16 as u16 as i32)) as isize;
        SendMessageW(hwnd, TTM_TRACKPOSITION, None, Some(LPARAM(pos)));
        marks.mark("track position");
        SendMessageW(hwnd, TTM_TRACKACTIVATE, Some(WPARAM(1)), Some(LPARAM(at)));
        marks.mark("track activate");
    }
    marks.end("show");
    SHOWN.with(|s| s.set(true));
}

/// A tip that took this long to show or hide gets its steps in the log ([`Marks::end`]).
const SLOW_TIP: Duration = Duration::from_millis(20);

/// The time of one `show` or `hide` split by the control's messages: the version 5 control fades a tip in with a blocking
/// animation (suspected, not confirmed: the marks of the next live run name the step that holds the UI thread).
struct Marks {
    started: Instant,
    last: Instant,
    steps: Vec<(&'static str, Duration)>,
}

impl Marks {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            started: now,
            last: now,
            steps: Vec::with_capacity(4),
        }
    }

    /// The time since the previous mark belongs to `name`.
    fn mark(&mut self, name: &'static str) {
        let now = Instant::now();
        self.steps
            .push((name, now.saturating_duration_since(self.last)));
        self.last = now;
    }

    /// One warning with the steps when the whole took [`SLOW_TIP`] or more.
    fn end(&self, what: &str) {
        let total = self.started.elapsed();
        if total >= SLOW_TIP {
            let steps: Vec<String> = self
                .steps
                .iter()
                .map(|(n, d)| format!("{n} {:.1} ms", d.as_secs_f64() * 1000.0))
                .collect();
            log::warn!(
                "top bar tip: {what} took {} ms: {}",
                total.as_millis(),
                steps.join(", ")
            );
        }
    }
}

/// Takes the tip down, if one is shown. `owner`: the app window.
pub fn hide(owner: HWND) {
    if !SHOWN.with(|s| s.replace(false)) {
        return;
    }
    let made = TIP.with(Cell::get);
    if made == 0 {
        return;
    }
    let info = tool(owner, None);
    let mut marks = Marks::new();
    // SAFETY: a plain message to our own control; `info` outlives the call.
    unsafe {
        SendMessageW(
            HWND(made as *mut _),
            TTM_TRACKACTIVATE,
            Some(WPARAM(0)),
            Some(LPARAM(&info as *const _ as isize)),
        );
    }
    marks.mark("track deactivate");
    marks.end("hide");
}

#[cfg(test)]
mod tests;
