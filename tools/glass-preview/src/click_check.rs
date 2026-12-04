//! Self-test of the click-through, with real input.
//!
//! A nearly invisible window owned by ANOTHER THREAD is put under the bubble, covering its
//! whole rect. Then synthetic input (`SendInput`, at a cursor position set with
//! `SetCursorPos`; the real cursor is restored afterwards) is aimed at:
//!
//! * points of the transparent stage frame: the click must reach the other thread's window
//!   and must not be taken by the bubble. (`HTTRANSPARENT` from the bubble's own window
//!   procedure failed exactly this: it only forwards to windows of the same thread.)
//! * a point on the glass: the click must be taken by the input window (and must not reach
//!   the window below), a wheel notch must arrive as a wheel event, and a press, a move and a
//!   release must arrive as a drag.
//!
//! The probes run on a thread of their own while the event loop keeps pumping, so the input
//! window is served the way it is in real use. What the app did with the drag and the wheel
//! (the bubble moved, the glass resized) is judged by the caller from its own state.
//!
//! This moves the real mouse for about a second. It runs only in the `--snapshot` self-test.

use std::{
    sync::atomic::{AtomicU32, Ordering},
    thread,
    time::{Duration, Instant},
};

use windows::{
    core::w,
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM},
        UI::{
            Input::KeyboardAndMouse::{
                SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
                KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
                MOUSEEVENTF_WHEEL, MOUSEINPUT, MOUSE_EVENT_FLAGS, VK_ESCAPE,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
                PeekMessageW, RegisterClassW, SetCursorPos, SetLayeredWindowAttributes,
                TranslateMessage, LWA_ALPHA, MSG, PM_REMOVE, WM_LBUTTONDOWN, WNDCLASSW,
                WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
            },
        },
    },
};

use dbb_glass::Shape;

use dbb_win::window::Edges;

/// Left-button presses, releases and wheel notches the input window has seen (counted by the
/// app's window event handler, read here).
pub static GLASS_PRESSES: AtomicU32 = AtomicU32::new(0);
pub static GLASS_RELEASES: AtomicU32 = AtomicU32::new(0);
pub static GLASS_WHEELS: AtomicU32 = AtomicU32::new(0);
/// Left-button presses the window of this test (the "other program") has seen.
static TARGET_CLICKS: AtomicU32 = AtomicU32::new(0);

/// How long a click may take to arrive before it counts as lost.
const ARRIVE: Duration = Duration::from_millis(700);
/// How long to keep listening after a click that must NOT arrive somewhere.
const QUIET: Duration = Duration::from_millis(150);
const DRAG_STEPS: i32 = 6;

/// Where to click, in virtual-desktop pixels.
#[derive(Clone, Debug)]
pub struct Plan {
    /// The bubble window's rect; the other thread's window covers it (and a bit more).
    pub window: Edges,
    /// Points on the transparent frame, including cut-off corners of the glass's bounding box.
    pub stage_points: Vec<(i32, i32)>,
    /// A point well inside the glass.
    pub glass_point: (i32, i32),
    /// How far the drag moves the bubble.
    pub drag_delta: (i32, i32),
}

impl Plan {
    /// The probe points of a bubble window at `window` with a stage frame of `stage` pixels
    /// around a glass of `shape`. Every stage point is off the glass by `Shape::contains_pixel`
    /// (the one definition of the glass), whatever the radius.
    pub fn new(window: Edges, stage: i32, shape: &Shape) -> Self {
        let (l, t, r, b) = window;
        let (w, h) = ((r - l) as u32, (b - t) as u32);
        let (cx, cy) = ((l + r) / 2, (t + b) / 2);
        let candidates = [
            (l + 2, t + 2),
            (r - 3, b - 3),
            (l + stage / 2, cy),
            (r - stage / 2, cy),
            (cx, t + stage / 2),
            (cx, b - stage / 2),
            // Inside the glass's bounding box but outside its rounded corner.
            (l + stage + 3, t + stage + 3),
            (r - stage - 4, b - stage - 4),
        ];
        let stage_points = candidates
            .into_iter()
            .filter(|&(x, y)| !shape.contains_pixel(x - l, y - t, w, h))
            .collect();
        Self {
            window,
            stage_points,
            glass_point: (cx, cy),
            drag_delta: (30, 20),
        }
    }
}

/// One probe and what happened.
#[derive(Clone, Debug)]
pub struct Probe {
    pub what: String,
    pub ok: bool,
}

#[derive(Clone, Debug)]
pub struct Report {
    pub probes: Vec<Probe>,
}

impl Report {
    pub fn ok(&self) -> bool {
        !self.probes.is_empty() && self.probes.iter().all(|p| p.ok)
    }
}

/// Runs the probes on a new thread; `done` gets the report (from that thread).
pub fn spawn(plan: Plan, done: impl FnOnce(Report) + Send + 'static) {
    let spawned = thread::Builder::new()
        .name("click-check".into())
        .spawn(move || {
            let report = run(&plan);
            done(report);
        });
    if let Err(e) = spawned {
        errln!("click check: cannot start the probe thread: {e}");
    }
}

/// Clicks the glass (to take the keyboard focus) and presses Escape, on a thread of its own.
pub fn spawn_escape(glass_point: (i32, i32)) {
    let _ = thread::Builder::new()
        .name("click-check-escape".into())
        .spawn(move || {
            let saved = cursor();
            set_cursor(glass_point);
            let before = GLASS_RELEASES.load(Ordering::SeqCst);
            click();
            wait_until(ARRIVE, || GLASS_RELEASES.load(Ordering::SeqCst) > before);
            // Give the focus change a moment, then press and release Escape.
            wait_until(Duration::from_millis(200), || false);
            key(VK_ESCAPE.0, false);
            key(VK_ESCAPE.0, true);
            if let Some(p) = saved {
                set_cursor(p);
            }
        });
}

fn run(plan: &Plan) -> Report {
    let mut probes = Vec::new();
    let mut add = |what: String, ok: bool| probes.push(Probe { what, ok });
    let target = match Target::create(plan.window) {
        Ok(t) => t,
        Err(e) => {
            add(format!("window of the other thread: {e}"), false);
            return Report { probes };
        }
    };
    let saved = cursor();
    // Let the new window settle in the system's window list.
    wait_until(Duration::from_millis(150), || false);

    // 1. The transparent frame: the click goes through, to a window of another thread.
    for &(x, y) in &plan.stage_points {
        let (clicks, presses) = (
            TARGET_CLICKS.load(Ordering::SeqCst),
            GLASS_PRESSES.load(Ordering::SeqCst),
        );
        set_cursor((x, y));
        click();
        let reached = wait_until(ARRIVE, || TARGET_CLICKS.load(Ordering::SeqCst) > clicks);
        wait_until(QUIET, || false);
        let grabbed = GLASS_PRESSES.load(Ordering::SeqCst) != presses;
        add(
            format!(
                "stage ({x}, {y}): click {} the window of the other thread, bubble {}",
                if reached { "reaches" } else { "does NOT reach" },
                if grabbed { "GRABBED it" } else { "ignored it" }
            ),
            reached && !grabbed,
        );
    }

    // 2. The glass: the input window takes the click; the window below must not.
    {
        let (clicks, presses, releases) = (
            TARGET_CLICKS.load(Ordering::SeqCst),
            GLASS_PRESSES.load(Ordering::SeqCst),
            GLASS_RELEASES.load(Ordering::SeqCst),
        );
        set_cursor(plan.glass_point);
        click();
        let taken = wait_until(ARRIVE, || {
            GLASS_PRESSES.load(Ordering::SeqCst) > presses
                && GLASS_RELEASES.load(Ordering::SeqCst) > releases
        });
        wait_until(QUIET, || false);
        let leaked = TARGET_CLICKS.load(Ordering::SeqCst) != clicks;
        add(
            format!(
                "glass {:?}: press and release {} the input window, window below {}",
                plan.glass_point,
                if taken { "reach" } else { "do NOT reach" },
                if leaked {
                    "ALSO GOT it"
                } else {
                    "did not get it"
                }
            ),
            taken && !leaked,
        );
    }

    // 3. The wheel over the glass arrives as a wheel event.
    {
        let wheels = GLASS_WHEELS.load(Ordering::SeqCst);
        set_cursor(plan.glass_point);
        mouse(MOUSEEVENTF_WHEEL, 120);
        let got = wait_until(ARRIVE, || GLASS_WHEELS.load(Ordering::SeqCst) > wheels);
        add(
            format!(
                "glass wheel notch {} the input window",
                if got { "reaches" } else { "does NOT reach" }
            ),
            got,
        );
    }

    // 4. A drag: press on the glass, move in steps, release.
    {
        let (presses, releases) = (
            GLASS_PRESSES.load(Ordering::SeqCst),
            GLASS_RELEASES.load(Ordering::SeqCst),
        );
        set_cursor(plan.glass_point);
        mouse(MOUSEEVENTF_LEFTDOWN, 0);
        let pressed = wait_until(ARRIVE, || GLASS_PRESSES.load(Ordering::SeqCst) > presses);
        for step in 1..=DRAG_STEPS {
            set_cursor((
                plan.glass_point.0 + plan.drag_delta.0 * step / DRAG_STEPS,
                plan.glass_point.1 + plan.drag_delta.1 * step / DRAG_STEPS,
            ));
            wait_until(Duration::from_millis(12), || false);
        }
        mouse(MOUSEEVENTF_LEFTUP, 0);
        let released = wait_until(ARRIVE, || GLASS_RELEASES.load(Ordering::SeqCst) > releases);
        add(
            format!(
                "drag by {:?}: press {}, release {}",
                plan.drag_delta,
                if pressed { "arrived" } else { "did NOT arrive" },
                if released {
                    "arrived"
                } else {
                    "did NOT arrive"
                }
            ),
            pressed && released,
        );
    }

    if let Some(p) = saved {
        set_cursor(p);
    }
    drop(target);
    Report { probes }
}

// ---------------------------------------------------------------------------------------
// The window of "another program": owned by the probe thread, under the bubble.
// ---------------------------------------------------------------------------------------

struct Target {
    hwnd: HWND,
}

impl Target {
    fn create(under: Edges) -> Result<Self, String> {
        // A few pixels more than the bubble window on every side.
        let pad = 40;
        let (l, t, r, b) = (under.0 - pad, under.1 - pad, under.2 + pad, under.3 + pad);
        let class = WNDCLASSW {
            lpfnWndProc: Some(target_proc),
            lpszClassName: w!("glass_preview_click_target"),
            ..Default::default()
        };
        // Fails with "class already exists" on the second run, which is fine.
        let _ = unsafe { RegisterClassW(&class) };
        // Not topmost (the bubble is), so it lies under the bubble; no activation, so the test
        // takes no focus; almost transparent, so it hardly shows.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.lpszClassName,
                w!("glass-preview click target"),
                WS_POPUP | WS_VISIBLE,
                l,
                t,
                r - l,
                b - t,
                None,
                None,
                None,
                None,
            )
        }
        .map_err(|e| format!("CreateWindowExW: {e}"))?;
        let _ = unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), 6, LWA_ALPHA) };
        Ok(Self { hwnd })
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
        pump();
    }
}

unsafe extern "system" fn target_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_LBUTTONDOWN {
        TARGET_CLICKS.fetch_add(1, Ordering::SeqCst);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

// ---------------------------------------------------------------------------------------
// Input and waiting
// ---------------------------------------------------------------------------------------

/// Handles the probe thread's own messages (its window).
fn pump() {
    let mut msg = MSG::default();
    while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
        let _ = unsafe { TranslateMessage(&msg) };
        unsafe { DispatchMessageW(&msg) };
    }
}

/// Pumps the thread's messages until `done` is true or `limit` has passed; true when `done`.
fn wait_until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + limit;
    loop {
        pump();
        if done() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        thread::sleep(Duration::from_millis(2));
    }
}

fn cursor() -> Option<(i32, i32)> {
    let mut p = Default::default();
    unsafe { GetCursorPos(&mut p) }.ok()?;
    Some((p.x, p.y))
}

fn set_cursor((x, y): (i32, i32)) {
    let _ = unsafe { SetCursorPos(x, y) };
}

fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32) {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
}

/// A left click at the current cursor position.
fn click() {
    mouse(MOUSEEVENTF_LEFTDOWN, 0);
    mouse(MOUSEEVENTF_LEFTUP, 0);
}

fn key(vk: u16, up: bool) {
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOCK: Shape = Shape {
        half_w: 200.0,
        half_h: 80.0,
        radius: 60.0,
    };

    fn plan_for(stage: i32, shape: &Shape) -> (Plan, Edges) {
        let (gw, gh) = ((shape.half_w * 2.0) as i32, (shape.half_h * 2.0) as i32);
        let window = (100, 50, 100 + gw + 2 * stage, 50 + gh + 2 * stage);
        (Plan::new(window, stage, shape), window)
    }

    #[test]
    fn stage_points_are_off_the_glass_and_the_glass_point_is_on_it() {
        for stage in [48, 139] {
            let (plan, window) = plan_for(stage, &DOCK);
            let (l, t, r, b) = window;
            let (w, h) = ((r - l) as u32, (b - t) as u32);
            // Edge points and the two cut-off corners: all eight survive for a round glass.
            assert_eq!(plan.stage_points.len(), 8, "stage {stage}");
            for &(x, y) in &plan.stage_points {
                assert!(!DOCK.contains_pixel(x - l, y - t, w, h), "({x}, {y})");
                assert!(x >= l && x < r && y >= t && y < b);
            }
            let (gx, gy) = plan.glass_point;
            assert!(DOCK.contains_pixel(gx - l, gy - t, w, h));
            // The glass is big enough that the drag keeps the wheel point on it.
            let moved = (gx - plan.drag_delta.0, gy - plan.drag_delta.1);
            assert!(DOCK.contains_pixel(moved.0 - l, moved.1 - t, w, h));
        }
    }

    #[test]
    fn square_glass_has_no_cut_off_corner_points() {
        let square = Shape {
            radius: 0.0,
            ..DOCK
        };
        let (plan, _) = plan_for(48, &square);
        // The two bounding-box corner points lie on a square glass, so they are dropped.
        assert_eq!(plan.stage_points.len(), 6);
    }

    #[test]
    fn a_report_needs_probes_and_all_of_them_ok() {
        let probe = |ok| Probe {
            what: String::new(),
            ok,
        };
        assert!(!Report { probes: vec![] }.ok());
        assert!(Report {
            probes: vec![probe(true), probe(true)]
        }
        .ok());
        assert!(!Report {
            probes: vec![probe(true), probe(false)]
        }
        .ok());
    }
}
