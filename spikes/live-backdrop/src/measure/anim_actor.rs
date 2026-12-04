//! LB2b-2: the test windows whose DWM animations are measured, and the thread that performs the
//! actions on them (show, hide, minimise, restore, maximise, restore down, destroy).
//!
//! A window lives on a thread of its own with its own message loop, like a real program's window
//! (DWM's animations start when the window's own thread makes the call). The driver sends an
//! [`Action`]; the thread takes the clock right before the Win32 call and right after it, so the
//! measurement knows the time of the call to the microsecond (`win::qpc_100ns`, the clock of the
//! capture frames). The client area of every window is one flat colour
//! (`anim_trace::WINDOW_COLOUR`) so the screen watcher can find it.
//!
//! Every window is topmost (above the white stage that is the flat backdrop of the test), never
//! activated by `ShowWindow` except where the action itself activates (maximise), and never
//! sets a display affinity. Windows are registered by the caller for the A1 check.

use std::{
    cell::Cell,
    ffi::c_void,
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
};

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::{DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED},
            Gdi::{
                BeginPaint, ClientToScreen, CreateSolidBrush, DeleteObject, EndPaint, FillRect,
                HBRUSH, PAINTSTRUCT,
            },
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
            GetClientRect, GetMessageW, GetWindowPlacement, SetWindowPlacement, LoadCursorW, PostMessageW, PostQuitMessage,
            RegisterClassExW, SetLayeredWindowAttributes, SetWindowPos, ShowWindow, TranslateMessage,
            CS_DROPSHADOW, CS_HREDRAW, CS_VREDRAW, IDC_ARROW, LWA_ALPHA, MSG, SWP_NOACTIVATE,
            SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SHOW_WINDOW_CMD, SW_HIDE, SW_SHOWMAXIMIZED, SW_SHOWMINNOACTIVE,
            SW_SHOWNOACTIVATE, SW_SHOWNORMAL, WINDOWPLACEMENT, WINDOWPOS, WM_WINDOWPOSCHANGING, WINDOW_EX_STYLE, WINDOW_STYLE,
            WM_APP, WM_DESTROY, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_PAINT, WNDCLASSEXW, WS_CAPTION,
            WS_EX_APPWINDOW, WS_EX_DLGMODALFRAME, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            WS_EX_TOPMOST,
            WS_OVERLAPPEDWINDOW, WS_POPUP, WS_SYSMENU,
        },
    },
};

use dbb_win::{backdrop::Rect, clock::qpc_100ns};

use super::anim_trace::WINDOW_COLOUR;
use crate::harness::os::hwnd_from_value;

/// The kinds of top-level window of the matrix (`docs/live-backdrop.md`, LB2b-2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowKind {
    /// `WS_OVERLAPPEDWINDOW`: title bar, frame, rounded corners, DWM shadow. The reference kind.
    Framed,
    /// `WS_POPUP`, no frame, no class shadow.
    Popup,
    /// `WS_POPUP` of a class with `CS_DROPSHADOW`.
    PopupShadow,
    /// `WS_OVERLAPPEDWINDOW` with `WS_EX_TOOLWINDOW` (no taskbar button, short caption).
    Tool,
    /// A `WS_POPUP | WS_CAPTION` dialog with `WS_EX_DLGMODALFRAME`, owned by a hidden window.
    Dialog,
    /// `WS_EX_LAYERED` with `LWA_ALPHA` 255, `WS_POPUP`.
    Layered,
    /// `Framed` with `DWMWA_TRANSITIONS_FORCEDISABLED` set: DWM must not animate it.
    NoTransitions,
}

impl WindowKind {
    pub const ALL: [WindowKind; 7] = [
        WindowKind::Framed,
        WindowKind::Popup,
        WindowKind::PopupShadow,
        WindowKind::Tool,
        WindowKind::Dialog,
        WindowKind::Layered,
        WindowKind::NoTransitions,
    ];

    pub fn name(self) -> &'static str {
        match self {
            WindowKind::Framed => "framed",
            WindowKind::Popup => "popup",
            WindowKind::PopupShadow => "popup-shadow",
            WindowKind::Tool => "tool",
            WindowKind::Dialog => "dialog",
            WindowKind::Layered => "layered",
            WindowKind::NoTransitions => "no-transitions",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == s)
    }

    fn styles(self) -> (WINDOW_EX_STYLE, WINDOW_STYLE) {
        match self {
            WindowKind::Framed | WindowKind::NoTransitions => (WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW),
            WindowKind::Popup | WindowKind::PopupShadow => (WS_EX_TOPMOST, WS_POPUP),
            WindowKind::Tool => (WS_EX_TOPMOST | WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW),
            WindowKind::Dialog => (
                WS_EX_TOPMOST | WS_EX_DLGMODALFRAME,
                WS_POPUP | WS_CAPTION | WS_SYSMENU,
            ),
            WindowKind::Layered => (WS_EX_TOPMOST | WS_EX_LAYERED, WS_POPUP),
        }
    }
}

/// What the driver asks a window to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// `ShowWindow(SW_SHOWNOACTIVATE)`: the first show is the "open", a later one the "re-show".
    Show,
    /// `ShowWindow(SW_HIDE)`.
    Hide,
    /// `ShowWindow(SW_SHOWMINNOACTIVE)`: `SW_MINIMIZE` would activate the next window in the
    /// z-order, which is a window of the person using the desktop.
    Minimize,
    /// `ShowWindow(SW_SHOWNOACTIVATE)` on the minimised window: restored in its last size and
    /// position, not activated.
    Restore,
    /// `ShowWindow(SW_MAXIMIZE)` (activates the window: nothing maximises without).
    Maximize,
    /// `ShowWindow(SW_RESTORE)` on the maximised window.
    RestoreDown,
    /// `DestroyWindow`, the close.
    Destroy,
}

/// The clock around the Win32 call, in `win::qpc_100ns` units.
#[derive(Clone, Copy, Debug)]
pub struct CallTimes {
    pub call: i64,
    pub returned: i64,
}

type Command = (Action, Sender<CallTimes>);



/// A test window and its thread. Dropping it destroys the window and joins the thread.
pub struct Actor {
    pub kind: WindowKind,
    hwnd: isize,
    owner: Option<isize>,
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

/// Window message that tells the thread to look at its command queue.
const WM_COMMAND_READY: u32 = WM_APP + 3;

thread_local! {
    /// The window procedure of this thread's window vetoes z-order changes while this is set (`keep_z`).
    static LOCK_Z: Cell<bool> = const { Cell::new(false) };
    static BRUSH: Cell<HBRUSH> = const { Cell::new(HBRUSH(std::ptr::null_mut())) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

impl Actor {
    /// Creates the window hidden, its client area at `client` (`x, y, w, h`, screen pixels), painted
    /// with the colour the measurement looks for (`anim_trace::WINDOW_COLOUR`).
    pub fn start(kind: WindowKind, client: (i32, i32, u32, u32)) -> Result<Self, String> {
        Self::start_coloured(kind, client, WINDOW_COLOUR)
    }

    /// [`start`](Self::start) with another client colour (RGB): the acceptance test of LB2b-3 paints the
    /// client of its windows with a colour that is not the saturated red of the measurement.
    pub fn start_coloured(
        kind: WindowKind,
        client: (i32, i32, u32, u32),
        colour: [u8; 3],
    ) -> Result<Self, String> {
        Self::start_options(kind, client, colour, false)
    }

    /// [`start_coloured`](Self::start_coloured) with `passive`: the window gets `WS_EX_NOACTIVATE`, so no
    /// call (`SW_MAXIMIZE`, `SW_RESTORE`) can make it the foreground window of a desktop in use, and
    /// `WS_EX_APPWINDOW`, so it keeps its taskbar button (the minimise goes to it).
    pub fn start_options(
        kind: WindowKind,
        client: (i32, i32, u32, u32),
        colour: [u8; 3],
        passive: bool,
    ) -> Result<Self, String> {
        let (commands, rx) = mpsc::channel::<Command>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(isize, Option<isize>), String>>();
        let thread = thread::Builder::new()
            .name(format!("anim-{}", kind.name()))
            .spawn(move || actor_thread(kind, client, colour, passive, rx, ready_tx))
            .map_err(|e| format!("spawn actor thread: {e}"))?;
        let (hwnd, owner) = ready_rx
            .recv()
            .map_err(|e| format!("actor thread ended early: {e}"))??;
        Ok(Self {
            kind,
            hwnd,
            owner,
            commands,
            thread: Some(thread),
        })
    }

    pub fn hwnd(&self) -> isize {
        self.hwnd
    }

    /// The hidden owner of a dialog (a window of ours for the A1 check), `None` for other kinds.
    pub fn owner(&self) -> Option<isize> {
        self.owner
    }

    /// Stacks the window directly below `upper` without moving, sizing or activating it (also while it
    /// is hidden: a window keeps the place it was given until it is shown). LB2b-3 puts the test windows
    /// right under the mirror, where the thumbnail mirror looks for windows.
    pub fn place_below(&self, upper: isize) {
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
    }

    /// Performs `action` on the window's thread and returns the clock around the call. `Err` when
    /// the thread is gone (the window was destroyed).
    pub fn exec(&self, action: Action) -> Result<CallTimes, String> {
        let (tx, rx) = mpsc::channel();
        self.commands
            .send((action, tx))
            .map_err(|_| "the window is gone".to_string())?;
        let posted = unsafe {
            PostMessageW(
                Some(hwnd_from_value(self.hwnd)),
                WM_COMMAND_READY,
                WPARAM(0),
                LPARAM(0),
            )
        };
        if posted.is_err() {
            return Err("the window is gone".into());
        }
        rx.recv().map_err(|_| "the window thread ended".to_string())
    }
}

impl Drop for Actor {
    fn drop(&mut self) {
        // A window that is still there is destroyed by its own thread, which then ends.
        let _ = self.exec(Action::Destroy);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The client area of a window in screen pixels, `None` when the window has none (gone or
/// minimised: its client rectangle is empty).
pub fn client_rect_on_screen(hwnd: isize) -> Option<Rect> {
    let h = hwnd_from_value(hwnd);
    let mut r = RECT::default();
    unsafe { GetClientRect(h, &mut r) }.ok()?;
    let mut origin = POINT { x: 0, y: 0 };
    if !unsafe { ClientToScreen(h, &mut origin) }.as_bool() {
        return None;
    }
    let rect = Rect {
        left: origin.x,
        top: origin.y,
        right: origin.x + r.right,
        bottom: origin.y + r.bottom,
    };
    (rect.width() > 0 && rect.height() > 0).then_some(rect)
}

fn create_one(
    kind: WindowKind,
    client: (i32, i32, u32, u32),
    owner: Option<HWND>,
    passive: bool,
) -> Result<HWND, String> {
    let instance =
        unsafe { GetModuleHandleW(None) }.map_err(|e| format!("GetModuleHandleW: {e}"))?;
    let shadow = kind == WindowKind::PopupShadow;
    let class_name = wide(if shadow {
        "live-backdrop-anim-shadow"
    } else {
        "live-backdrop-anim"
    });
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW
            | CS_VREDRAW
            | if shadow {
                CS_DROPSHADOW
            } else {
                Default::default()
            },
        lpfnWndProc: Some(window_proc),
        hInstance: instance.into(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    // Registered once per class; a second window of the class gets "class exists", harmless.
    unsafe { RegisterClassExW(&class) };
    let (mut ex, style) = kind.styles();
    if passive {
        ex |= WS_EX_NOACTIVATE | WS_EX_APPWINDOW;
    }
    // The outer size that gives the wanted client area.
    let mut outer = RECT {
        left: 0,
        top: 0,
        right: client.2 as i32,
        bottom: client.3 as i32,
    };
    let _ = unsafe { AdjustWindowRectEx(&mut outer, style, false, ex) };
    let title = wide("live-backdrop anim");
    let hwnd = unsafe {
        CreateWindowExW(
            ex,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            style,
            client.0 + outer.left,
            client.1 + outer.top,
            outer.right - outer.left,
            outer.bottom - outer.top,
            owner,
            None,
            Some(instance.into()),
            None,
        )
    }
    .map_err(|e| format!("CreateWindowExW ({}): {e}", kind.name()))?;
    if kind == WindowKind::Layered {
        let _ = unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA) };
    }
    if kind == WindowKind::NoTransitions {
        let disabled = windows::core::BOOL(1);
        let _ = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                &disabled as *const _ as *const c_void,
                std::mem::size_of::<windows::core::BOOL>() as u32,
            )
        };
    }
    Ok(hwnd)
}

fn actor_thread(
    kind: WindowKind,
    client: (i32, i32, u32, u32),
    colour: [u8; 3],
    passive: bool,
    commands: Receiver<Command>,
    ready: Sender<Result<(isize, Option<isize>), String>>,
) {
    BRUSH.with(|b| {
        b.set(unsafe {
            CreateSolidBrush(COLORREF(
                u32::from(colour[0]) | u32::from(colour[1]) << 8 | u32::from(colour[2]) << 16,
            ))
        })
    });
    // A dialog is owned by a window that is never shown.
    let owner = if kind == WindowKind::Dialog {
        match create_one(WindowKind::Framed, client, None, false) {
            Ok(h) => Some(h),
            Err(e) => {
                let _ = ready.send(Err(e));
                return;
            }
        }
    } else {
        None
    };
    let hwnd = match create_one(kind, client, owner, passive) {
        Ok(h) => h,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let _ = ready.send(Ok((hwnd.0 as isize, owner.map(|h| h.0 as isize))));

    let mut destroyed = false;
    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        if msg.message == WM_COMMAND_READY {
            while let Ok((action, reply)) = commands.try_recv() {
                if destroyed {
                    // A second destroy (from `Drop`) finds nothing to do.
                    let now = qpc_100ns();
                    let _ = reply.send(CallTimes {
                        call: now,
                        returned: now,
                    });
                    continue;
                }
                let call = qpc_100ns();
                perform(hwnd, action);
                let returned = qpc_100ns();
                destroyed = action == Action::Destroy;
                let _ = reply.send(CallTimes { call, returned });
            }
            if destroyed {
                break;
            }
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    if let Some(o) = owner {
        let _ = unsafe { DestroyWindow(o) };
    }
    BRUSH.with(|b| {
        let _ = unsafe { DeleteObject(b.get().into()) };
    });
}

/// `SetWindowPlacement` with the window' own placement and show command `cmd`: maximises or restores
/// it without the activation `ShowWindow(SW_MAXIMIZE)` and `SW_RESTORE` imply.
fn set_show(hwnd: HWND, cmd: SHOW_WINDOW_CMD) {
    let mut placement = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    unsafe {
        if GetWindowPlacement(hwnd, &mut placement).is_ok() {
            placement.showCmd = cmd.0 as u32;
            let _ = SetWindowPlacement(hwnd, &placement);
        }
    }
}

/// Runs `f` with the window procedure refusing every change of the window's z-order: those calls (restore,
/// maximise, restore down) raise a topmost window to the top of its band, above the mirror, and for a
/// moment the mirror would have no window.
fn keep_z(f: impl FnOnce()) {
    LOCK_Z.with(|l| l.set(true));
    f();
    LOCK_Z.with(|l| l.set(false));
}

fn perform(hwnd: HWND, action: Action) {
    unsafe {
        match action {
            Action::Show => {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            Action::Restore => {
                keep_z(|| {
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                });
            }
            Action::Hide => {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            Action::Minimize => {
                let _ = ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
            }
            Action::Maximize => keep_z(|| set_show(hwnd, SW_SHOWMAXIMIZED)),
            Action::RestoreDown => keep_z(|| set_show(hwnd, SW_SHOWNORMAL)),
            Action::Destroy => {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_WINDOWPOSCHANGING => {
            if LOCK_Z.with(Cell::get) {
                // Safety: for this message `lParam` points to the `WINDOWPOS` the system is about to apply.
                let pos = unsafe { &mut *(lparam.0 as *mut WINDOWPOS) };
                pos.flags |= SWP_NOZORDER;
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(3), // MA_NOACTIVATE
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let mut client = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut client) };
            BRUSH.with(|b| unsafe { FillRect(hdc, &client, b.get()) });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_names_round_trip() {
        for k in WindowKind::ALL {
            assert_eq!(WindowKind::parse(k.name()), Some(k));
        }
        assert_eq!(WindowKind::parse("nope"), None);
    }

    #[test]
    fn a_hidden_window_has_the_asked_client_area_and_dies_on_drop() {
        // Created hidden, so nothing shows on the desktop.
        let actor = Actor::start(WindowKind::Framed, (100, 100, 320, 200)).expect("window");
        let rect = client_rect_on_screen(actor.hwnd()).expect("client rect");
        assert_eq!((rect.width(), rect.height()), (320, 200));
        let h = actor.hwnd();
        drop(actor);
        assert!(client_rect_on_screen(h).is_none());
    }

    #[test]
    fn the_dialog_has_a_hidden_owner() {
        let actor = Actor::start(WindowKind::Dialog, (100, 100, 200, 120)).expect("window");
        assert!(actor.owner().is_some());
        let rect = client_rect_on_screen(actor.hwnd()).expect("client rect");
        assert_eq!((rect.width(), rect.height()), (200, 120));
    }
}
