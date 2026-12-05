//! The stage window and the thread it lives on.

use super::*;

pub(super) struct Paint {
    pub(super) content: Content,
    pub(super) brushes: Vec<HBRUSH>,
}

thread_local! {
    pub(super) static PAINT: RefCell<Paint> = const { RefCell::new(Paint { content: Content::Bars, brushes: Vec::new() }) };
}

pub(super) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub(super) fn stage_thread(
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
pub(super) struct Progress {
    pub(super) x: i32,
    pub(super) counter: u32,
}

pub(super) fn create_window(rect: Region, content: Content, style: StageStyle) -> Result<HWND, String> {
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
                    Content::Rows { top, bottom, index } => {
                        unsafe { FillRect(hdc, &client, p.brushes[0]) };
                        let rows = RECT { top, bottom, ..client };
                        unsafe { FillRect(hdc, &rows, p.brushes[usize::from(index) % PALETTE_LEN]) };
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
