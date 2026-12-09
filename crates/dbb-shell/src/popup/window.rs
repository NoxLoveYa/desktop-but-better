//! Parking closed windows, the content stand-in, the input region and the input window procedure.

use std::time::Instant;

use dbb_glass::Shape;
use dbb_win::{
    backdrop::Rect,
    hit_test::{glass_spans, Span},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    Graphics::Gdi::ClientToScreen,
    UI::WindowsAndMessaging::{
        DefWindowProcW, GetWindowLongPtrW, ShowWindow, GWL_EXSTYLE, SW_HIDE, SW_SHOWNOACTIVATE,
        WM_ACTIVATE, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_DISPLAYCHANGE, WM_DPICHANGED,
        WM_ERASEBKGND, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
        WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP,
        WM_SETTINGCHANGE, WM_SYSCOMMAND, WM_TIMER, WS_EX_NOACTIVATE,
    },
};

use super::{
    control::release,
    dispatch::{dispatch_from, hwnd},
    frame::WM_FRAME,
    handle::forget_messages_of,
    input::{button_event, key_event, syscommand_swallowed, with_repeat, Keyed},
    options::{refraction_setting, takes_alt_keys},
    pool, screen,
    text::typed_char,
    wants_text, CloseReason, Content, Event, Plan, Raw, Reply, FACTS, POOL, SPI_SETHIGHCONTRAST,
    SPI_SETWORKAREA, TIMER_ID, WM_MOUSELEAVE,
};
use crate::glass_window::{GlassWindow, Look};
use dbb_glass::RectF;

/// The windows of a popup that closed (`shown(i)`: window `i` is on screen): hidden, then the ones that hold a refraction
/// source go to the pool, with their images, quads and text dropped and their mirror suspended (as for a fullscreen app:
/// no thumbnails, no hooks, no frames). The rest are destroyed. `true` when one was parked.
pub(super) fn park_windows(
    windows: Vec<GlassWindow>,
    shown: &dyn Fn(usize) -> bool,
    device: Option<String>,
) -> bool {
    // A window that has no source (never shown, refraction off, failed) has no session worth keeping.
    let closed = pool::close_windows(windows, shown);
    forget_messages_of(&closed.ids);
    store_closed(closed, device)
}

/// Parks the windows [`pool::close_windows`] sorted to keep and releases the rest. `true` when one was parked.
pub(super) fn store_closed(closed: pool::Closed<GlassWindow>, device: Option<String>) -> bool {
    let now = Instant::now();
    let pool::Closed { keep, dropped, .. } = closed;
    let parked = !keep.is_empty();
    let mut over = Vec::new();
    let _ = POOL.try_with(|p| match p.try_borrow_mut() {
        Ok(mut p) => {
            for (window, size) in keep {
                over.extend(p.park(window, size, device.clone(), now));
            }
        }
        Err(_) => over.extend(keep.into_iter().map(|(window, _)| window)),
    });
    if parked {
        log::debug!(
            "popup pool: {} window(s) parked, {} released; capture sessions so far {}",
            POOL.try_with(|p| p.try_borrow().map_or(0, |p| p.len()))
                .unwrap_or(0),
            over.len() + dropped.len(),
            dbb_win::backdrop::capture::sessions_started()
        );
    }
    release(over);
    release(dropped);
    parked
}

impl pool::Parkable for GlassWindow {
    fn hide(&mut self) {
        self.hide_popup();
    }

    fn holds_source(&self) -> bool {
        self.has_source()
    }

    fn make_ready(&mut self) {
        self.clear_overlay();
        // The launcher's panel pins its glass sprite at the maximum size; the next popup draws its own glass.
        self.set_glass_bounds(0, None);
        self.set_activatable(false);
    }

    fn size(&self) -> (i32, i32) {
        pool::size_of(self.rect())
    }

    fn ids(&self) -> [isize; 2] {
        self.hwnds()
    }
}

/// One parked window for each level of `sizes` (the pool's matching, `pool::Pool::take`); `None` where there is none.
pub(super) fn take_parked(sizes: &[(i32, i32)], device: Option<&str>) -> Vec<Option<GlassWindow>> {
    let none = || sizes.iter().map(|_| None).collect();
    POOL.try_with(|p| {
        p.try_borrow_mut()
            .map_or_else(|_| none(), |mut p| p.take(sizes, device))
    })
    .unwrap_or_else(|_| none())
}

/// The parked windows hear the app's wake-up too: a start that ended while a window was parked is adopted (its session
/// is parked) instead of waiting for the next popup.
pub(super) fn wake_parked() {
    let _ = POOL.try_with(|p| {
        if let Ok(mut p) = p.try_borrow_mut() {
            for window in p.iter_mut() {
                window.on_backdrop_wake();
            }
        }
    });
}

/// Stands in for the content while the host is torn down.
pub(super) struct Gone;

impl Content for Gone {
    fn max_levels(&self) -> usize {
        0
    }
    fn plan(&mut self) -> Vec<Plan> {
        Vec::new()
    }
    fn paint(&mut self, _: usize, _: &mut GlassWindow, _: RectF, _: &Look) {}
    fn event(&mut self, _: Event) -> Reply {
        Reply::IDLE
    }
    fn closed(&mut self, _: CloseReason) {}
}

/// Shows (`true`) or takes off the screen the visible window of a popup level, the input window untouched (it keeps the
/// foreground): the glass is hidden while `Content::glass_hidden` says so.
pub(super) fn set_glass_visible(window: &GlassWindow, on: bool) {
    // SAFETY: our window; neither call activates anything.
    let _ = unsafe {
        ShowWindow(
            hwnd(window.hwnd()),
            if on { SW_SHOWNOACTIVATE } else { SW_HIDE },
        )
    };
}

/// Gives `window` the facts of the monitor `glass` (screen pixels) is on: the setting and the environment, the fullscreen
/// state and the monitor for the source. Option B stays until all of it is known. The facts are copied out first: no
/// borrow of them is held while the window starts, restarts or stops a source. `refracts`: `Content::refracts`.
pub(super) fn feed(window: &mut GlassWindow, glass: Rect, refracts: bool) {
    let device = screen::device_at(
        (glass.left + glass.right) / 2,
        (glass.top + glass.bottom) / 2,
    );
    let facts = FACTS.try_with(|f| {
        let f = f.borrow();
        (f.place(device.as_deref()), f.setting, f.env_ok)
    });
    let Ok((place, setting, env_ok)) = facts else {
        return;
    };
    window.set_monitor(place.monitor);
    window.set_fullscreen(place.fullscreen);
    window.set_refraction(refraction_setting(setting, refracts), env_ok);
}

// --- shape of the input region ----------------------------------------------------------------------------------

/// The input window's region for glass of `w` x `h` with corner `radius`, in a window that has `margin` of film on
/// every side: the pixels of the rounded rectangle and nothing else (the film takes no input).
pub fn rounded_spans(w: i32, h: i32, radius: i32, margin: i32) -> Vec<Span> {
    if w <= 0 || h <= 0 {
        return Vec::new();
    }
    let shape = Shape {
        half_w: w as f32 / 2.0,
        half_h: h as f32 / 2.0,
        radius: radius as f32,
    };
    glass_spans(&shape, w as u32, h as u32)
        .into_iter()
        .map(|s| (s.0 + margin, s.1 + margin, s.2 + margin, s.3 + margin))
        .collect()
}

// --- the window procedure of the input windows -------------------------------------------------------------------

fn point(hwnd: HWND, lp: LPARAM) -> (i32, i32) {
    let mut p = POINT {
        x: (lp.0 & 0xFFFF) as u16 as i16 as i32,
        y: ((lp.0 >> 16) & 0xFFFF) as u16 as i16 as i32,
    };
    // SAFETY: `p` is a live local; on failure the client position stays (it is wrong only for a dying window).
    let _ = unsafe { ClientToScreen(hwnd, &mut p) };
    (p.x, p.y)
}

/// Turns the messages of the popup's input windows into [`Raw`] and queues them; nothing is handled here.
pub(super) unsafe extern "system" fn input_proc(
    window: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    // Every message is tagged with its window: a pinned popup's messages go to that popup only.
    let from = window.0 as isize;
    if let Some(result) = pointer_message(window, from, msg, wp, lp) {
        return result;
    }
    if let Some(result) = key_message(from, msg, wp, lp) {
        return result;
    }
    if let Some(result) = focus_message(from, msg, wp) {
        return result;
    }
    if let Some(result) = system_message(from, msg, wp) {
        return result;
    }
    match msg {
        WM_MOUSEACTIVATE => {
            // SAFETY: a plain call on this window.
            let ex = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32;
            // MA_NOACTIVATE / MA_ACTIVATE
            LRESULT(if ex & WS_EX_NOACTIVATE.0 != 0 { 3 } else { 1 })
        }
        WM_ERASEBKGND => LRESULT(1),
        // SAFETY: forwarding the message this procedure was called with.
        _ => unsafe { DefWindowProcW(window, msg, wp, lp) },
    }
}

/// The pointer messages: move, leave, wheel and the buttons. `None`: not one of them.
fn pointer_message(window: HWND, from: isize, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if matches!(
        msg,
        WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_RBUTTONDOWN
            | WM_RBUTTONUP
            | WM_MBUTTONDOWN
            | WM_MBUTTONUP
    ) {
        let (x, y) = point(window, lp);
        if let Some(event) = button_event(msg, x, y) {
            dispatch_from(from, Raw::Event(event));
        }
        return Some(LRESULT(0));
    }
    Some(match msg {
        WM_MOUSEMOVE => {
            let (x, y) = point(window, lp);
            dispatch_from(from, Raw::Event(Event::MouseMove { x, y }));
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            dispatch_from(from, Raw::Leave);
            LRESULT(0)
        }
        // The wheel message carries the pointer in screen coordinates and the delta in the high word of `wParam`.
        WM_MOUSEWHEEL => {
            let x = (lp.0 & 0xFFFF) as u16 as i16 as i32;
            let y = ((lp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            let delta = i32::from((wp.0 >> 16) as u16 as i16);
            dispatch_from(from, Raw::Event(Event::Wheel { x, y, delta }));
            LRESULT(0)
        }
        _ => return None,
    })
}

/// The keyboard, the timer and the frame clock's ticks. `None`: not one of them. The IME's messages (`WM_IME_*`) are none
/// of them: they go to `DefWindowProc`, which draws the composition and the candidates in the IME's own windows.
fn key_message(from: isize, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let text = wants_text(from);
    if msg == WM_SYSCOMMAND && syscommand_swallowed(wp.0, takes_alt_keys(from), text) {
        // Never into menu mode, whichever way the key message reached `DefWindowProc` (Alt, F10, Alt+Space).
        return Some(LRESULT(0));
    }
    if let Some(keyed) = key_event(msg, wp.0 as u32, takes_alt_keys(from), text) {
        if let Keyed::Event(event) = keyed {
            let event = with_repeat(event, lp.0, text);
            dispatch_from(from, Raw::Event(event));
        }
        return Some(LRESULT(0));
    }
    Some(match msg {
        // A character outside the basic plane comes as two `WM_CHAR`s, one per surrogate: `typed_char` pairs them.
        WM_CHAR => {
            if let Some(c) = typed_char(wp.0) {
                dispatch_from(from, Raw::Event(Event::Char(c)));
            }
            LRESULT(0)
        }
        WM_FRAME => {
            dispatch_from(from, Raw::Frame { wp: wp.0, lp: lp.0 });
            LRESULT(0)
        }
        WM_TIMER if wp.0 == TIMER_ID => {
            dispatch_from(from, Raw::Event(Event::Timer));
            LRESULT(0)
        }
        _ => return None,
    })
}

/// Loss of activation, focus or capture, and the close request. `None`: not one of them.
fn focus_message(from: isize, msg: u32, wp: WPARAM) -> Option<LRESULT> {
    Some(match msg {
        // WA_INACTIVE is 0 in the low word.
        WM_ACTIVATE if wp.0 & 0xFFFF == 0 => {
            dispatch_from(from, Raw::Lost);
            LRESULT(0)
        }
        WM_ACTIVATE => {
            dispatch_from(from, Raw::Activated);
            LRESULT(0)
        }
        WM_KILLFOCUS | WM_CAPTURECHANGED => {
            dispatch_from(from, Raw::Lost);
            LRESULT(0)
        }
        WM_CLOSE => {
            dispatch_from(from, Raw::Dismiss);
            LRESULT(0)
        }
        _ => return None,
    })
}

/// Display, DPI and setting changes. `None`: not one of them.
fn system_message(from: isize, msg: u32, wp: WPARAM) -> Option<LRESULT> {
    Some(match msg {
        WM_DISPLAYCHANGE => {
            dispatch_from(from, Raw::System(None));
            LRESULT(0)
        }
        WM_DPICHANGED => {
            // The new DPI of the window is the low word of `wParam`.
            dispatch_from(from, Raw::System(Some((wp.0 & 0xFFFF) as u32)));
            // A pinned popup stays: the app reads the monitors again (a scale change is one) and lays it out again.
            crate::msgs::post_monitors();
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            if wp.0 == SPI_SETWORKAREA || wp.0 == SPI_SETHIGHCONTRAST {
                dispatch_from(from, Raw::System(None));
            }
            LRESULT(0)
        }
        _ => return None,
    })
}
