//! The stage: a plain Win32 window of ours with known content, moved or repainted by script,
//! so the latency tests have something behind the glass to measure.
//!
//! * Bars: vertical bars `CELL_PX` wide, colour `palette[cell % PALETTE_LEN]`. Moving the
//!   window by one bar width changes the colour at every fixed screen x by one palette step
//!   (the `drag` test).
//! * Stripe: the whole client area is one colour, `palette[counter % PALETTE_LEN]`, advanced
//!   once per compositor frame (the `anim` test, the purity test).
//!
//! The window lives on a thread of its own with its own message loop: it sleeps in
//! `GetMessageW` until a command arrives. A script step is paced by `DwmFlush`, so one step
//! happens per compositor frame. Topmost (so other windows cannot hide it) but created before
//! the glass, so the glass is above it. No display affinity.

use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{
            BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, GetStockObject,
            InvalidateRect, UpdateWindow, BLACK_BRUSH, HBRUSH, PAINTSTRUCT, WHITE_BRUSH,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
            DestroyWindow, DispatchMessageW, EndMenu, GetClientRect, GetMessageW, KillTimer,
            LoadCursorW, PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassExW, SetTimer,
            SetWindowPos, ShowWindow, TrackPopupMenuEx, TranslateMessage, CS_HREDRAW, CS_VREDRAW,
            HWND_TOPMOST, IDC_ARROW, MF_STRING, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_NOMOVE,
            SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_SHOWNOACTIVATE, TPM_LEFTALIGN,
            TPM_NOANIMATION, TPM_TOPALIGN, WM_APP, WINDOWPOS, WM_DESTROY, WM_ERASEBKGND,
            WM_LBUTTONDOWN, WM_MOUSEACTIVATE, WM_PAINT, WM_TIMER, WM_WINDOWPOSCHANGING,
            WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW,
            WS_POPUP,
        },
    },
};

use crate::{
    layout::{Region, CELL_PX},
    sys::{
        affinity::Registry,
        cpu::ThreadCpu,
        win::{dwm_flush, hwnd_from_value, qpc_100ns},
    },
};

/// Left-button presses the stage window received (the click-through check of LB1 gate 3).
static CLICKS: AtomicU32 = AtomicU32::new(0);

/// Lets the stage windows change their z-order. Off by default: a click on a topmost window
/// would raise it above the glass, and the click tests must not change the stacking they
/// measure. The order test turns it on around its own `SetWindowPos` calls.
static ALLOW_Z: AtomicBool = AtomicBool::new(false);

/// What kind of top-level window a stage is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageStyle {
    /// `WS_POPUP`, no frame, no shadow (the default stage).
    Popup,
    /// A normal overlapped window (title bar, frame, rounded corners, DWM shadow).
    Framed,
    /// `WS_POPUP`, not topmost, activatable: what a fullscreen game or video is to the fullscreen
    /// switch (LB4). Meant to be sized to a whole monitor and made the foreground window.
    Fullscreen,
}

/// A window the stage thread opens for a short while, on top of everything (what a menu or a
/// tooltip of another program is to DWM).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Popup {
    /// A real Win32 menu (`#32768`, `TrackPopupMenuEx`), dismissed by the stage after `hold`.
    Menu,
    /// A plain topmost tool window, the styles of a tooltip, solid colour.
    Tooltip,
}

/// How many left clicks have reached a stage window so far.
pub fn clicks() -> u32 {
    CLICKS.load(Ordering::SeqCst)
}

/// Colours of the palette; the test analysis decodes a probe pixel back to an index.
pub const PALETTE_LEN: usize = 16;

/// What the stage shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Content {
    Bars,
    /// One colour, `palette[index]`.
    Stripe(u8),
    /// Plain white: the backdrop for measuring a window's shadow (255 everywhere, so any darker
    /// pixel is shadow).
    White,
    /// Plain black: with the frame extended into the client area (`DwmExtendFrameIntoClientArea`) black
    /// GDI pixels are transparent, so a system backdrop (Mica) shows through the client area.
    Black,
}

/// A scripted motion, one step per compositor frame.
#[derive(Clone, Copy, Debug)]
pub enum Script {
    /// `runs` bursts of `steps` moves of `dx` px, right on even runs and left on odd runs,
    /// `gap` of stillness between runs.
    Drag {
        runs: u32,
        steps: u32,
        dx: i32,
        gap: Duration,
    },
    /// `runs` bursts of `frames` counter steps, `gap` between runs.
    Anim {
        runs: u32,
        frames: u32,
        gap: Duration,
    },
    /// Counter steps for `duration`, one per compositor frame.
    AnimFor(Duration),
}

/// When a run of a script started and ended, in `win::qpc_100ns` units (the clock of
/// capture frame times). `end` is taken one compositor frame after the last step.
#[derive(Clone, Copy, Debug)]
pub struct RunSpan {
    pub start: i64,
    pub end: i64,
}

/// Where a popup opens and for how long.
#[derive(Clone, Copy, Debug)]
pub struct PopupSpec {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub hold: Duration,
    /// For a tooltip: stack it right below this window (so below the glass and its mirror)
    /// instead of on top of every topmost window.
    pub below: Option<isize>,
}

/// When a popup was opened and closed, in `win::qpc_100ns` units: `opened` is taken right
/// before the window is asked to show (a menu blocks until it closes), `closed` after it is
/// gone.
#[derive(Clone, Copy, Debug)]
pub struct PopupSpan {
    pub opened: i64,
    pub closed: i64,
}

enum Command {
    Run(Script, Sender<Vec<RunSpan>>),
    Popup(Popup, PopupSpec, Sender<PopupSpan>),
    Close,
}

pub struct Stage {
    hwnd: isize,
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
    cpu: Option<ThreadCpu>,
    registry: Registry,
    /// Tells a running script to stop at its next step (set when the stage is dropped).
    cancel: Arc<AtomicBool>,
}

/// Window message that tells the stage thread to look at its command queue.
const WM_COMMAND_READY: u32 = WM_APP + 1;

/// Palette entry `i`: 16 hues, saturation 1, value 0.8, none of them near magenta
/// (255, 0, 255), which the purity test looks for (the largest channel is 204).
pub fn palette(i: usize) -> [u8; 3] {
    let hue = (i % PALETTE_LEN) as f32 * 360.0 / PALETTE_LEN as f32;
    let v = 0.8f32;
    let sector = hue / 60.0;
    let x = v * (1.0 - (sector % 2.0 - 1.0).abs());
    let (r, g, b) = match sector as u32 {
        0 => (v, x, 0.0),
        1 => (x, v, 0.0),
        2 => (0.0, v, x),
        3 => (0.0, x, v),
        4 => (x, 0.0, v),
        _ => (v, 0.0, x),
    };
    [(r * 255.0).round() as u8, (g * 255.0).round() as u8, (b * 255.0).round() as u8]
}

impl Stage {
    /// Creates the stage at `rect` (topmost, shown without activating), painted before it
    /// returns. The window is registered for the A1 check.
    pub fn start(registry: &Registry, rect: Region, content: Content) -> Result<Self, String> {
        Self::start_styled(registry, rect, content, StageStyle::Popup)
    }

    /// Like `start`, with a choice of window style.
    pub fn start_styled(
        registry: &Registry,
        rect: Region,
        content: Content,
        style: StageStyle,
    ) -> Result<Self, String> {
        let (commands, rx) = mpsc::channel::<Command>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(isize, ThreadCpu), String>>();
        let cancel = Arc::new(AtomicBool::new(false));
        let thread_cancel = cancel.clone();
        let thread = thread::Builder::new()
            .name("stage".into())
            .spawn(move || stage_thread(rect, content, style, rx, ready_tx, &thread_cancel))
            .map_err(|e| format!("spawn stage thread: {e}"))?;
        let (hwnd, cpu) = ready_rx
            .recv()
            .map_err(|e| format!("stage thread ended early: {e}"))??;
        registry.register("stage", hwnd);
        Ok(Self {
            hwnd,
            commands,
            thread: Some(thread),
            cpu: Some(cpu),
            registry: registry.clone(),
            cancel,
        })
    }

    /// The stage window (`HWND` as an integer).
    pub fn hwnd(&self) -> isize {
        self.hwnd
    }

    /// CPU time of the stage thread, to subtract from the process in the idle test.
    pub fn thread_cpu(&self) -> Option<&ThreadCpu> {
        self.cpu.as_ref()
    }

    fn post(&self, command: Command) {
        if self.commands.send(command).is_ok() {
            let _ = unsafe {
                PostMessageW(
                    Some(hwnd_from_value(self.hwnd)),
                    WM_COMMAND_READY,
                    WPARAM(0),
                    LPARAM(0),
                )
            };
        }
    }

    /// Runs a script and waits for it. One entry per run of the script.
    pub fn run(&self, script: Script) -> Vec<RunSpan> {
        self.run_async(script).recv().unwrap_or_default()
    }

    /// Starts a script and returns at once; the spans arrive on the receiver when it ends.
    pub fn run_async(&self, script: Script) -> Receiver<Vec<RunSpan>> {
        let (tx, rx) = mpsc::channel();
        self.post(Command::Run(script, tx));
        rx
    }

    /// Opens a popup on the stage thread and returns at once; the span arrives on the
    /// receiver when the popup has closed.
    pub fn popup_async(&self, kind: Popup, spec: PopupSpec) -> Receiver<PopupSpan> {
        let (tx, rx) = mpsc::channel();
        self.post(Command::Popup(kind, spec, tx));
        rx
    }

    /// Makes the window layered with a uniform `alpha` (`LWA_ALPHA`): DWM composes it at that
    /// opacity on the monitor.
    pub fn set_layered_alpha(&self, alpha: u8) {
        use windows::Win32::UI::WindowsAndMessaging::{SetLayeredWindowAttributes, LWA_ALPHA};
        let hwnd = hwnd_from_value(self.hwnd);
        crate::sys::win::add_ex_style(hwnd, windows::Win32::UI::WindowsAndMessaging::WS_EX_LAYERED.0);
        let _ = unsafe { SetLayeredWindowAttributes(hwnd, Default::default(), alpha, LWA_ALPHA) };
    }

    /// Stacks this window directly below `upper` (a z-order change the stage normally
    /// refuses). Both windows keep their position.
    pub fn place_below(&self, upper: isize) {
        ALLOW_Z.store(true, Ordering::SeqCst);
        let _ = unsafe {
            SetWindowPos(
                hwnd_from_value(self.hwnd),
                Some(hwnd_from_value(upper)),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        };
        ALLOW_Z.store(false, Ordering::SeqCst);
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        self.registry.unregister(self.hwnd);
        self.cancel.store(true, Ordering::SeqCst);
        self.post(Command::Close);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

// ---------------------------------------------------------------------------------------
// The stage thread
// ---------------------------------------------------------------------------------------

struct Paint {
    content: Content,
    brushes: Vec<HBRUSH>,
}

thread_local! {
    static PAINT: RefCell<Paint> = const { RefCell::new(Paint { content: Content::Bars, brushes: Vec::new() }) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn stage_thread(
    rect: Region,
    content: Content,
    style: StageStyle,
    commands: Receiver<Command>,
    ready: Sender<Result<(isize, ThreadCpu), String>>,
    cancel: &AtomicBool,
) {
    let created = create_window(rect, content, style);
    let hwnd = match created {
        Ok(h) => h,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let Some(cpu) = ThreadCpu::of_current() else {
        let _ = ready.send(Err("OpenThread failed".into()));
        return;
    };
    let _ = ready.send(Ok((hwnd.0 as isize, cpu)));

    let mut state = Progress {
        x: rect.x,
        counter: 0,
    };
    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        if msg.message == WM_COMMAND_READY {
            while let Ok(command) = commands.try_recv() {
                match command {
                    Command::Run(script, reply) => {
                        let spans = run_script(hwnd, rect, &mut state, script, cancel);
                        let _ = reply.send(spans);
                    }
                    Command::Popup(kind, spec, reply) => {
                        let _ = reply.send(open_popup(hwnd, kind, spec));
                    }
                    Command::Close => {
                        let _ = unsafe { DestroyWindow(hwnd) };
                    }
                }
            }
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    PAINT.with(|p| {
        for brush in p.borrow_mut().brushes.drain(..) {
            let _ = unsafe { DeleteObject(brush.into()) };
        }
    });
}

/// Position and counter the scripts continue from.
struct Progress {
    x: i32,
    counter: u32,
}

fn create_window(rect: Region, content: Content, style: StageStyle) -> Result<HWND, String> {
    let instance = unsafe { GetModuleHandleW(None) }.map_err(|e| format!("GetModuleHandleW: {e}"))?;
    let class_name = wide("live-backdrop-stage");
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(window_proc),
        hInstance: instance.into(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    // A second stage in one process re-registers: that fails with "class exists", harmless.
    unsafe { RegisterClassExW(&class) };
    PAINT.with(|p| {
        let mut p = p.borrow_mut();
        p.content = content;
        p.brushes = (0..PALETTE_LEN)
            .map(|i| {
                let [r, g, b] = palette(i);
                unsafe { CreateSolidBrush(windows::Win32::Foundation::COLORREF(
                    u32::from(r) | u32::from(g) << 8 | u32::from(b) << 16,
                )) }
            })
            .collect();
    });
    let title = wide("live-backdrop stage");
    let (ex, window_style) = match style {
        StageStyle::Popup => (WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_POPUP),
        // Activatable (no `WS_EX_NOACTIVATE`): the shadow test makes it the foreground window
        // to see the active frame. `ShowWindow(SW_SHOWNOACTIVATE)` and the z-order guard of the
        // window proc keep it inactive and in place until a test activates it.
        StageStyle::Framed => (WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW),
        StageStyle::Fullscreen => (WS_EX_TOOLWINDOW, WS_POPUP),
    };
    let hwnd = unsafe {
        CreateWindowExW(
            ex,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            window_style,
            rect.x,
            rect.y,
            rect.w as i32,
            rect.h as i32,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }
    .map_err(|e| format!("CreateWindowExW: {e}"))?;
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = UpdateWindow(hwnd);
    }
    Ok(hwnd)
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        // A click on a topmost window raises it above the other topmost windows, i.e. above
        // the glass: the click tests must not change the stacking they measure.
        WM_MOUSEACTIVATE => LRESULT(3), // MA_NOACTIVATE
        WM_WINDOWPOSCHANGING => {
            if !ALLOW_Z.load(Ordering::SeqCst) {
                let pos = lparam.0 as *mut WINDOWPOS;
                // Safety: for this message `lparam` points to a `WINDOWPOS` the system owns.
                unsafe { (*pos).flags |= SWP_NOZORDER };
            }
            LRESULT(0)
        }
        // The menu popups of the stage: dismissed by the timer of `open_popup`.
        WM_TIMER => {
            let _ = unsafe { EndMenu() };
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            CLICKS.fetch_add(1, Ordering::SeqCst);
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let mut client = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut client) };
            PAINT.with(|p| {
                let p = p.borrow();
                match p.content {
                    Content::Bars => {
                        let mut x = 0;
                        let mut cell = 0usize;
                        while x < client.right {
                            let r = RECT {
                                left: x,
                                top: client.top,
                                right: (x + CELL_PX).min(client.right),
                                bottom: client.bottom,
                            };
                            unsafe { FillRect(hdc, &r, p.brushes[cell % PALETTE_LEN]) };
                            x += CELL_PX;
                            cell += 1;
                        }
                    }
                    Content::Stripe(i) => {
                        unsafe { FillRect(hdc, &client, p.brushes[usize::from(i) % PALETTE_LEN]) };
                    }
                    Content::White => {
                        let white = HBRUSH(unsafe { GetStockObject(WHITE_BRUSH) }.0);
                        unsafe { FillRect(hdc, &client, white) };
                    }
                    Content::Black => {
                        let black = HBRUSH(unsafe { GetStockObject(BLACK_BRUSH) }.0);
                        unsafe { FillRect(hdc, &client, black) };
                    }
                }
            });
            let _ = unsafe { EndPaint(hwnd, &ps) };
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Palette entry of the tooltip-like popup.
pub const POPUP_PALETTE: usize = 9;

/// Opens a popup, holds it for `spec.hold`, closes it.
fn open_popup(stage: HWND, kind: Popup, spec: PopupSpec) -> PopupSpan {
    match kind {
        Popup::Menu => open_menu(stage, spec),
        Popup::Tooltip => open_tooltip(spec),
    }
}

/// A real menu: the system's `#32768` window, shown by `TrackPopupMenuEx` without a fade
/// (`TPM_NOANIMATION`), ended by a timer message after `hold`. Runs the menu's own message
/// loop, so the stage does nothing else meanwhile.
fn open_menu(stage: HWND, spec: PopupSpec) -> PopupSpan {
    let opened = qpc_100ns();
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return PopupSpan {
            opened,
            closed: qpc_100ns(),
        };
    };
    for i in 1..=5usize {
        let text = wide(&format!("Menu item {i}"));
        let _ = unsafe { AppendMenuW(menu, MF_STRING, i, PCWSTR(text.as_ptr())) };
    }
    unsafe { SetTimer(Some(stage), 1, spec.hold.as_millis() as u32, None) };
    let _ = unsafe {
        TrackPopupMenuEx(
            menu,
            (TPM_LEFTALIGN | TPM_TOPALIGN | TPM_NOANIMATION).0,
            spec.x,
            spec.y,
            stage,
            None,
        )
    };
    let _ = unsafe { KillTimer(Some(stage), 1) };
    let _ = unsafe { DestroyMenu(menu) };
    PopupSpan {
        opened,
        closed: qpc_100ns(),
    }
}

/// A tooltip-like window: topmost tool window, never activated, one solid colour.
fn open_tooltip(spec: PopupSpec) -> PopupSpan {
    let opened = qpc_100ns();
    let failed = || PopupSpan {
        opened,
        closed: qpc_100ns(),
    };
    let Ok(instance) = (unsafe { GetModuleHandleW(None) }) else {
        return failed();
    };
    let class_name = wide("live-backdrop-popup");
    let [r, g, b] = palette(POPUP_PALETTE);
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(popup_proc),
        hInstance: instance.into(),
        hbrBackground: unsafe {
            CreateSolidBrush(windows::Win32::Foundation::COLORREF(
                u32::from(r) | u32::from(g) << 8 | u32::from(b) << 16,
            ))
        },
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    unsafe { RegisterClassExW(&class) };
    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(class_name.as_ptr()),
            PCWSTR::null(),
            WS_POPUP,
            spec.x,
            spec.y,
            spec.w,
            spec.h,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }) else {
        return failed();
    };
    let insert_after = spec.below.map_or(HWND_TOPMOST, hwnd_from_value);
    let opened = qpc_100ns();
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            Some(insert_after),
            spec.x,
            spec.y,
            spec.w,
            spec.h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
    };
    sleep_pumping(spec.hold);
    let _ = unsafe { DestroyWindow(hwnd) };
    PopupSpan {
        opened,
        closed: qpc_100ns(),
    }
}

unsafe extern "system" fn popup_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(3), // MA_NOACTIVATE
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn repaint(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
        let _ = UpdateWindow(hwnd);
    }
}

/// Handles pending paint messages so the window stays responsive during a script.
fn pump() {
    let mut msg = MSG::default();
    while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
        if msg.message == WM_COMMAND_READY {
            // A command posted while a script runs: leave it for the loop (re-post it).
            let _ = unsafe { PostMessageW(None, WM_COMMAND_READY, WPARAM(0), LPARAM(0)) };
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn sleep_pumping(d: Duration) {
    thread::sleep(d);
    pump();
}

fn set_counter(hwnd: HWND, counter: u32) {
    PAINT.with(|p| p.borrow_mut().content = Content::Stripe((counter as usize % PALETTE_LEN) as u8));
    repaint(hwnd);
}

fn move_to(hwnd: HWND, x: i32, y: i32) {
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            None,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
}

fn run_script(
    hwnd: HWND,
    home: Region,
    state: &mut Progress,
    script: Script,
    cancel: &AtomicBool,
) -> Vec<RunSpan> {
    let mut spans = Vec::new();
    let cancelled = || cancel.load(Ordering::SeqCst);
    match script {
        Script::Drag {
            runs,
            steps,
            dx,
            gap,
        } => {
            PAINT.with(|p| p.borrow_mut().content = Content::Bars);
            repaint(hwnd);
            for run in 0..runs {
                let dir = if run % 2 == 0 { 1 } else { -1 };
                let start = qpc_100ns();
                for _ in 0..steps {
                    if cancelled() {
                        return spans;
                    }
                    dwm_flush();
                    state.x += dir * dx;
                    move_to(hwnd, state.x, home.y);
                    pump();
                }
                dwm_flush();
                spans.push(RunSpan {
                    start,
                    end: qpc_100ns(),
                });
                sleep_pumping(gap);
            }
        }
        Script::Anim { runs, frames, gap } => {
            for _ in 0..runs {
                let start = qpc_100ns();
                for _ in 0..frames {
                    if cancelled() {
                        return spans;
                    }
                    dwm_flush();
                    state.counter += 1;
                    set_counter(hwnd, state.counter);
                    pump();
                }
                dwm_flush();
                spans.push(RunSpan {
                    start,
                    end: qpc_100ns(),
                });
                sleep_pumping(gap);
            }
        }
        Script::AnimFor(duration) => {
            let start = qpc_100ns();
            let end_at = start + duration.as_micros() as i64 * 10;
            while qpc_100ns() < end_at && !cancelled() {
                dwm_flush();
                state.counter += 1;
                set_counter(hwnd, state.counter);
                pump();
            }
            spans.push(RunSpan {
                start,
                end: qpc_100ns(),
            });
        }
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_entries_are_distinct_and_never_magenta() {
        for i in 0..PALETTE_LEN {
            let c = palette(i);
            // The purity test calls a pixel magenta when R and B are above 240 and G is
            // below 16: no entry gets near that.
            assert!(c.iter().all(|&v| v <= 204), "{c:?}");
            for j in 0..i {
                let d = palette(j);
                let dist: i32 = (0..3).map(|k| (i32::from(c[k]) - i32::from(d[k])).abs()).sum();
                assert!(dist >= 60, "{i} and {j} are too close: {c:?} {d:?}");
            }
        }
    }

    #[test]
    fn palette_wraps() {
        assert_eq!(palette(3), palette(3 + PALETTE_LEN));
    }
}
