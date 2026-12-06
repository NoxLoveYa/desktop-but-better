//! The glass window's soft shadow as a window of its own, so that clicks in the margin round the glass pass to whatever
//! lies behind (a shadow inside the glass window would take them).
//!
//! The shadow window is a layered, click-through (`WS_EX_TRANSPARENT`), never-activated tool window without an owner:
//! an owned window is always above its owner, and the shadow must lie just below the glass window. A subclass of the glass
//! window's procedure puts it there again on every `WM_WINDOWPOSCHANGED` (move, size, z-order, show and hide), so it
//! follows a drag in step and is hidden while the glass window is minimised, maximised or touches an edge of its work
//! area (snapped: the shadow would spill onto the next monitor). It stays unowned on purpose: an owner that is hidden
//! hides its owned windows, so the shadow could not be hidden while the glass window stays. Its picture is the same ring of
//! vertex-coloured triangles that `ui::shadow` builds, rasterised once on the CPU into a premultiplied bitmap and handed
//! over with `UpdateLayeredWindow`; it is drawn again only when the size, the scale or the strength changes. Nothing runs
//! while the window is still.

use std::ffi::c_void;

use egui::{Pos2, Rect};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{COLORREF, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
        Graphics::{
            Dwm::{
                DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_TRANSITIONS_FORCEDISABLED,
                DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
            },
            Gdi::{
                CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC,
                GetMonitorInfoW, MonitorFromWindow, ReleaseDC, SelectObject, AC_SRC_ALPHA,
                AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
                MONITORINFO, MONITOR_DEFAULTTONEAREST,
            },
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::{
                CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, GetPropW,
                GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindowVisible, IsZoomed,
                RegisterClassExW, RemovePropW, SetPropW, SetWindowLongPtrW, SetWindowPos,
                ShowWindow, UpdateLayeredWindow, GWLP_WNDPROC, SWP_NOACTIVATE, SWP_SHOWWINDOW,
                SW_HIDE, ULW_ALPHA, WM_DPICHANGED, WM_NCDESTROY, WM_SHOWWINDOW,
                WM_WINDOWPOSCHANGED, WNDCLASSEXW, WNDPROC, WS_EX_LAYERED, WS_EX_NOACTIVATE,
                WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
            },
        },
    },
};

use crate::ui::{shadow, window_shadow_strength, SHADOW_PAD, WINDOW_RADIUS};

/// The margin that holds the shadow, in pixels, at `scale`.
fn pad_px(scale: f32) -> i32 {
    (SHADOW_PAD * scale).round() as i32
}

/// The shadow window's rectangle (`x`, `y`, width, height) for a glass window at `(x, y)` of `w` by `h` pixels.
fn outer_rect(x: i32, y: i32, w: i32, h: i32, pad: i32) -> (i32, i32, i32, i32) {
    (x - pad, y - pad, w + 2 * pad, h + 2 * pad)
}

/// Whether a window at `r` touches an edge of the work area `work`: maximised or snapped to a side or a corner. The shadow
/// would spill onto the next monitor there, and a window that fills its place has no use for one.
fn touches_work_area(r: &RECT, work: &RECT) -> bool {
    r.left <= work.left || r.top <= work.top || r.right >= work.right || r.bottom >= work.bottom
}

/// The work area of the monitor `main` is mostly on.
fn work_area(main: HWND) -> Option<RECT> {
    // SAFETY: plain calls; `info` is a live local whose `cbSize` is set, as the call requires.
    unsafe {
        let m = MonitorFromWindow(main, MONITOR_DEFAULTTONEAREST);
        if m.is_invalid() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(m, &mut info)
            .as_bool()
            .then_some(info.rcWork)
    }
}

/// The shadow of a `w` by `h` pixel glass window with `pad` pixels round it, as a bitmap of `(w + 2 pad) * (h + 2 pad)`
/// pixels: BGRA, premultiplied, top-down. The shadow is black, so only the alpha byte carries it. `buf` must be that
/// large and clear.
fn render_into(buf: &mut [u8], w: u32, h: u32, pad: u32, radius: f32, reach: f32, strength: f32) {
    let (bw, bh) = ((w + 2 * pad) as i32, (h + 2 * pad) as i32);
    debug_assert_eq!(buf.len(), bw as usize * bh as usize * 4);
    let body = Rect::from_min_size(
        Pos2::new(pad as f32, pad as f32),
        egui::vec2(w as f32, h as f32),
    );
    let mesh = shadow::mesh(body, radius, reach, strength);
    for tri in mesh.indices.as_chunks::<3>().0 {
        let v = tri.map(|i| &mesh.vertices[i as usize]);
        fill_triangle(
            buf,
            bw,
            bh,
            [
                (v[0].pos, v[0].color.a()),
                (v[1].pos, v[1].color.a()),
                (v[2].pos, v[2].color.a()),
            ],
        );
    }
}

/// Fills one triangle with the alpha interpolated between its corners (the GPU's rule: a pixel belongs to it when its
/// centre is inside). Where two triangles meet, the larger alpha stays.
fn fill_triangle(buf: &mut [u8], bw: i32, bh: i32, v: [(Pos2, u8); 3]) {
    let [(a, aa), (b, ab), (c, ac)] = v;
    let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    if area.abs() < 1e-6 {
        return;
    }
    let x0 = (a.x.min(b.x).min(c.x).floor() as i32).max(0);
    let x1 = (a.x.max(b.x).max(c.x).ceil() as i32).min(bw - 1);
    let y0 = (a.y.min(b.y).min(c.y).floor() as i32).max(0);
    let y1 = (a.y.max(b.y).max(c.y).ceil() as i32).min(bh - 1);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let l0 = ((b.x - px) * (c.y - py) - (b.y - py) * (c.x - px)) / area;
            let l1 = ((c.x - px) * (a.y - py) - (c.y - py) * (a.x - px)) / area;
            let l2 = 1.0 - l0 - l1;
            if l0 < -1e-4 || l1 < -1e-4 || l2 < -1e-4 {
                continue;
            }
            let alpha = (l0 * f32::from(aa) + l1 * f32::from(ab) + l2 * f32::from(ac))
                .round()
                .clamp(0.0, 255.0) as u8;
            let i = (y as usize * bw as usize + x as usize) * 4 + 3;
            buf[i] = buf[i].max(alpha);
        }
    }
}

/// What the subclass keeps for the glass window. Boxed, owned by the subclass (freed at `WM_NCDESTROY` or when the
/// [`ShadowWindow`] is dropped, whichever removes the subclass), and only touched on the window's thread.
struct Inner {
    main: HWND,
    shadow: HWND,
    strength: f32,
    /// What the bitmap shows: the glass window's size in pixels, its DPI and the strength (as bits).
    drawn: Option<(i32, i32, u32, u32)>,
    /// The last draw failed (and was logged): the next failure of a row is not logged again.
    draw_failed: bool,
}

impl Inner {
    /// Puts the shadow window where the glass window is: hidden while that is hidden, minimised, maximised or snapped
    /// to an edge of its work area, else just below it, redrawn when its size, scale or strength differs from what the
    /// bitmap shows.
    fn sync(&mut self) {
        if self.shadow.0.is_null() {
            return;
        }
        let mut r = RECT::default();
        // SAFETY: both handles are windows of this thread; `r` outlives the call.
        let placed = unsafe {
            IsWindowVisible(self.main).as_bool()
                && !IsIconic(self.main).as_bool()
                && !IsZoomed(self.main).as_bool()
                && GetWindowRect(self.main, &mut r).is_ok()
        };
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if !placed
            || w <= 0
            || h <= 0
            || work_area(self.main).is_some_and(|work| touches_work_area(&r, &work))
        {
            // SAFETY: `shadow` is our window.
            unsafe {
                let _ = ShowWindow(self.shadow, SW_HIDE);
            }
            return;
        }
        // SAFETY: `main` is a window of this thread.
        let dpi = match unsafe { GetDpiForWindow(self.main) } {
            0 => 96,
            d => d,
        };
        let scale = dpi as f32 / 96.0;
        let pad = pad_px(scale);
        let (x, y, ow, oh) = outer_rect(r.left, r.top, w, h, pad);
        let key = (w, h, dpi, self.strength.to_bits());
        if self.drawn != Some(key) {
            match self.draw(x, y, ow, oh, [w as u32, h as u32], pad as u32, scale) {
                Ok(()) => {
                    self.drawn = Some(key);
                    self.draw_failed = false;
                }
                Err(e) => {
                    // A failing draw is tried again with every move: one line, not one per message.
                    if !self.draw_failed {
                        log::warn!("shadow window: {e}");
                    }
                    self.draw_failed = true;
                }
            }
        }
        // SAFETY: both are windows of this thread. Just below the glass window; shown without taking the focus.
        unsafe {
            let _ = SetWindowPos(
                self.shadow,
                Some(self.main),
                x,
                y,
                ow,
                oh,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    /// Draws the bitmap and puts it, with the window, at `(x, y)` with size `ow` by `oh`.
    #[allow(clippy::too_many_arguments)]
    fn draw(
        &self,
        x: i32,
        y: i32,
        ow: i32,
        oh: i32,
        body: [u32; 2],
        pad: u32,
        scale: f32,
    ) -> Result<(), String> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: ow,
                biHeight: -oh,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        // SAFETY: plain GDI calls on handles made here and released before returning; `bits` points to `ow * oh * 4` zeroed
        // bytes that live as long as the DIB section, and the slice made from it is not used after `DeleteObject`.
        unsafe {
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let dib = CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut bits, None, 0);
            let result = match dib {
                Ok(dib) if !bits.is_null() => {
                    let buf = std::slice::from_raw_parts_mut(
                        bits.cast::<u8>(),
                        ow as usize * oh as usize * 4,
                    );
                    render_into(
                        buf,
                        body[0],
                        body[1],
                        pad,
                        WINDOW_RADIUS * scale,
                        (SHADOW_PAD - 2.0) * scale,
                        self.strength,
                    );
                    let old = SelectObject(mem, dib.into());
                    let (at, size, from) = (
                        POINT { x, y },
                        SIZE { cx: ow, cy: oh },
                        POINT { x: 0, y: 0 },
                    );
                    let blend = BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: 255,
                        AlphaFormat: AC_SRC_ALPHA as u8,
                    };
                    let done = UpdateLayeredWindow(
                        self.shadow,
                        Some(screen),
                        Some(&at),
                        Some(&size),
                        Some(mem),
                        Some(&from),
                        COLORREF(0),
                        Some(&blend),
                        ULW_ALPHA,
                    )
                    .map_err(|e| format!("UpdateLayeredWindow: {e}"));
                    SelectObject(mem, old);
                    let _ = DeleteObject(dib.into());
                    done
                }
                Ok(dib) => {
                    let _ = DeleteObject(dib.into());
                    Err("no bitmap bits".to_owned())
                }
                Err(e) => Err(format!("CreateDIBSection: {e}")),
            };
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            result
        }
    }
}

impl Inner {
    /// Destroys the shadow window; from now on [`Inner::sync`] does nothing.
    fn close_shadow(&mut self) {
        if !self.shadow.0.is_null() {
            // SAFETY: `shadow` is our window, destroyed on the thread that made it, once.
            unsafe {
                let _ = DestroyWindow(self.shadow);
            }
            self.shadow = HWND::default();
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.close_shadow();
    }
}

/// The window procedure the glass window had before the subclass, and the `Inner`: both are window properties, because
/// `SetWindowSubclass` needs comctl32 version 6 (a manifest this exe does not have) and `GWLP_USERDATA` is winit's.
const PROP_PROC: PCWSTR = w!("DesktopButBetter.Settings.Shadow.Proc");
const PROP_INNER: PCWSTR = w!("DesktopButBetter.Settings.Shadow.Inner");

/// The subclass of the glass window: after the window has handled a message, the shadow follows.
unsafe extern "system" fn subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: the property is set by `attach` before this procedure is installed and removed after it is.
    let old = unsafe { GetPropW(hwnd, PROP_PROC) };
    // SAFETY: `old` is the procedure `SetWindowLongPtrW` returned, called with the message as received.
    let result = unsafe {
        let proc: WNDPROC = std::mem::transmute::<*mut c_void, WNDPROC>(old.0);
        CallWindowProcW(proc, hwnd, msg, wparam, lparam)
    };
    match msg {
        // The data is looked up again after the call: the window's own handling of the message may have dropped the
        // `ShadowWindow` (which frees it), so a pointer read before the call could dangle.
        // SAFETY: a non-null `PROP_INNER` is the `Box<Inner>` of `attach`, alive while the property is set, and only
        // used on this thread, outside any other borrow of it.
        WM_WINDOWPOSCHANGED | WM_SHOWWINDOW | WM_DPICHANGED => unsafe {
            let inner = GetPropW(hwnd, PROP_INNER);
            if !inner.0.is_null() {
                (*inner.0.cast::<Inner>()).sync();
            }
        },
        WM_NCDESTROY => {
            // SAFETY: the window is gone: the data is ours to free, once (`Drop` finds the property removed).
            unsafe {
                let _ = RemovePropW(hwnd, PROP_PROC);
                if let Ok(inner) = RemovePropW(hwnd, PROP_INNER) {
                    drop(Box::from_raw(inner.0.cast::<Inner>()));
                }
            }
        }
        _ => {}
    }
    result
}

/// The `Inner` of the glass window `main`, if the subclass is installed.
fn inner_of(main: HWND) -> Option<*mut Inner> {
    // SAFETY: a property lookup on a window handle.
    let p = unsafe { GetPropW(main, PROP_INNER) }.0.cast::<Inner>();
    (!p.is_null()).then_some(p)
}

/// The shadow window's procedure: it takes no input, so the default does everything.
unsafe extern "system" fn shadow_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: the arguments are the ones the system passed.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Registers the class once and makes the (hidden) shadow window.
fn create_window() -> Result<HWND, String> {
    // SAFETY: plain window calls with a class made here; the class procedure is the system's default.
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| format!("module handle: {e}"))?;
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(shadow_proc),
            hInstance: instance.into(),
            lpszClassName: w!("DesktopButBetter.Settings.Shadow"),
            ..Default::default()
        };
        // A second registration fails because the class exists; the window below still works then.
        RegisterClassExW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class.lpszClassName,
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| format!("create shadow window: {e}"))?;
        // No show animation, no rounding, no border: the picture is all there is.
        let off = 1i32;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            (&raw const off).cast(),
            size_of::<i32>() as u32,
        );
        let none = 0xFFFF_FFFEu32; // DWMWA_COLOR_NONE
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&raw const none).cast(),
            size_of::<u32>() as u32,
        );
        let round = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const round).cast(),
            size_of_val(&round) as u32,
        );
        Ok(hwnd)
    }
}

/// The shadow window of one glass window. Dropping it removes the shadow.
pub struct ShadowWindow {
    main: HWND,
}

impl ShadowWindow {
    /// Makes the shadow of `main` and keeps it in place from now on. Call on the thread of `main`.
    pub fn attach(main: HWND, dark: bool) -> Result<Self, String> {
        let shadow = create_window()?;
        let inner = Box::into_raw(Box::new(Inner {
            main,
            shadow,
            strength: window_shadow_strength(dark),
            drawn: None,
            draw_failed: false,
        }));
        // SAFETY: `inner` stays valid until the properties are removed (`subclass_proc`, `Drop`); the properties are set
        // before the procedure is swapped in, so it always finds them.
        unsafe {
            let old = GetWindowLongPtrW(main, GWLP_WNDPROC);
            if old == 0
                || SetPropW(main, PROP_PROC, Some(HANDLE(old as *mut c_void))).is_err()
                || SetPropW(main, PROP_INNER, Some(HANDLE(inner.cast()))).is_err()
            {
                let _ = RemovePropW(main, PROP_PROC);
                let _ = RemovePropW(main, PROP_INNER);
                drop(Box::from_raw(inner));
                return Err("subclass the window".to_owned());
            }
            SetWindowLongPtrW(main, GWLP_WNDPROC, subclass_proc as *const () as isize);
            (*inner).sync();
        }
        Ok(Self { main })
    }

    /// The scheme changed: the shadow is stronger on dark glass.
    pub fn set_dark(&self, dark: bool) {
        if let Some(inner) = inner_of(self.main) {
            // SAFETY: the `Inner` of `attach`, used on its own thread only.
            unsafe {
                (*inner).strength = window_shadow_strength(dark);
                (*inner).sync();
            }
        }
    }
}

impl Drop for ShadowWindow {
    fn drop(&mut self) {
        // A window that is already gone had its properties removed (and the data freed) at `WM_NCDESTROY`, so nothing
        // is found then. Otherwise the old procedure goes back and the data is freed here.
        let Some(inner) = inner_of(self.main) else {
            return;
        };
        // SAFETY: both properties were set by `attach`.
        unsafe {
            if GetWindowLongPtrW(self.main, GWLP_WNDPROC) != subclass_proc as *const () as isize {
                // Another subclass was installed over ours: it calls our procedure, which needs both properties, so the
                // procedure stays. The shadow goes now; the data is freed at `WM_NCDESTROY`.
                (*inner).close_shadow();
                return;
            }
            if let Ok(old) = RemovePropW(self.main, PROP_PROC) {
                SetWindowLongPtrW(self.main, GWLP_WNDPROC, old.0 as isize);
            }
            let _ = RemovePropW(self.main, PROP_INNER);
            drop(Box::from_raw(inner));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: u32 = 300;
    const H: u32 = 200;
    const PAD: u32 = 24;
    const REACH: f32 = 22.0;
    const STRENGTH: f32 = 0.5;

    fn bitmap() -> (Vec<u8>, usize) {
        let bw = (W + 2 * PAD) as usize;
        let mut buf = vec![0u8; bw * (H + 2 * PAD) as usize * 4];
        render_into(&mut buf, W, H, PAD, 14.0, REACH, STRENGTH);
        (buf, bw)
    }

    fn alpha(buf: &[u8], bw: usize, x: u32, y: u32) -> u8 {
        buf[(y as usize * bw + x as usize) * 4 + 3]
    }

    #[test]
    fn the_margin_follows_the_scale_and_the_window_rect_grows_by_it_on_every_side() {
        assert_eq!(pad_px(1.0), 24);
        assert_eq!(pad_px(1.5), 36);
        assert_eq!(pad_px(2.0), 48);
        assert_eq!(outer_rect(100, 50, 880, 640, 24), (76, 26, 928, 688));
        assert_eq!(outer_rect(-2500, 40, 880, 640, 36), (-2536, 4, 952, 712));
    }

    #[test]
    fn a_window_that_touches_the_work_area_has_no_shadow() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1400,
        };
        let at = |left, top, right, bottom| {
            touches_work_area(
                &RECT {
                    left,
                    top,
                    right,
                    bottom,
                },
                &work,
            )
        };
        // Floating: clear of every edge.
        assert!(!at(200, 100, 1080, 740));
        // Snapped to a half, a quarter, or the top; maximised; flush with the bottom.
        assert!(at(0, 0, 1280, 1400));
        assert!(at(1280, 700, 2560, 1400));
        assert!(at(100, 0, 900, 600));
        assert!(at(0, 0, 2560, 1400));
        assert!(at(100, 700, 900, 1400));
        // One pixel off an edge still has its shadow; a work area that does not start at the origin counts from its own.
        assert!(!at(1, 1, 2559, 1399));
        let second = RECT {
            left: -2560,
            top: 0,
            right: 0,
            bottom: 1400,
        };
        assert!(touches_work_area(
            &RECT {
                left: -2560,
                top: 100,
                right: -1700,
                bottom: 700
            },
            &second
        ));
        assert!(!touches_work_area(
            &RECT {
                left: -2000,
                top: 100,
                right: -1200,
                bottom: 700
            },
            &second
        ));
    }

    #[test]
    fn the_shadow_is_black_clear_inside_and_at_the_far_edge_and_lighter_on_top() {
        let (buf, bw) = bitmap();
        // Premultiplied black: only the alpha byte is ever set.
        assert!(buf.as_chunks::<4>().0.iter().all(|p| p[..3] == [0, 0, 0]));
        let (cx, cy) = (PAD + W / 2, PAD + H / 2);
        // The glass area is clear (the glass window shows there).
        assert_eq!(alpha(&buf, bw, cx, cy), 0);
        assert_eq!(alpha(&buf, bw, cx, PAD + 2), 0);
        assert_eq!(alpha(&buf, bw, PAD + 20, PAD + H - 2), 0);
        // The outermost pixels are clear: the shadow fades out inside its window.
        let (last_x, last_y) = (W + 2 * PAD - 1, H + 2 * PAD - 1);
        for x in 0..=last_x {
            assert_eq!(alpha(&buf, bw, x, 0), 0);
            assert_eq!(alpha(&buf, bw, x, last_y), 0);
        }
        for y in 0..=last_y {
            assert_eq!(alpha(&buf, bw, 0, y), 0);
            assert_eq!(alpha(&buf, bw, last_x, y), 0);
        }
        // Just outside the bottom edge it is at the strength; just outside the top edge it is the lighter share.
        let bottom = alpha(&buf, bw, cx, PAD + H);
        let top = alpha(&buf, bw, cx, PAD - 1);
        let full = (STRENGTH * 255.0) as u8;
        assert!(
            bottom >= full - 12 && bottom <= full,
            "bottom {bottom} vs {full}"
        );
        assert!(
            top < bottom && top > bottom / 3,
            "top {top}, bottom {bottom}"
        );
        // It falls off with the distance.
        let column: Vec<u8> = (PAD + H..PAD + H + PAD)
            .map(|y| alpha(&buf, bw, cx, y))
            .collect();
        assert!(column.windows(2).all(|p| p[0] >= p[1]), "{column:?}");
        assert!(column[0] > column[10] && column[10] > 0, "{column:?}");
    }

    #[test]
    fn the_shadow_is_the_same_left_and_right_and_wraps_the_corners() {
        let (buf, bw) = bitmap();
        let cy = PAD + H / 2;
        let left = alpha(&buf, bw, PAD - 4, cy);
        let right = alpha(&buf, bw, PAD + W + 3, cy);
        assert!(left > 0 && left.abs_diff(right) <= 2, "{left} {right}");
        // Outside a rounded corner, a little way out along the diagonal.
        assert!(alpha(&buf, bw, PAD - 6, PAD + H + 6) > 0);
        // No seams: every pixel from the edge of the body out to 10 px is lit all the way round (the corners included).
        for y in PAD - 10..PAD + H + 10 {
            for x in PAD - 10..PAD + W + 10 {
                let inside_body = (PAD..PAD + W).contains(&x) && (PAD..PAD + H).contains(&y);
                // Inside a corner's arc (with a pixel to spare for where the polygon meets it).
                let near_corner = {
                    let (xc, yc) = (x as f32 + 0.5, y as f32 + 0.5);
                    let dx = ((PAD + 14) as f32 - xc).max(xc - (PAD + W - 14) as f32);
                    let dy = ((PAD + 14) as f32 - yc).max(yc - (PAD + H - 14) as f32);
                    dx > 0.0 && dy > 0.0 && dx.hypot(dy) <= 15.0
                };
                if !inside_body && !near_corner {
                    assert!(alpha(&buf, bw, x, y) > 0, "gap at {x},{y}");
                }
            }
        }
    }
}
