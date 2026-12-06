//! `dbb-settings.exe`: the glass settings window (docs/visual-design.md 5, docs/shell-design.md 9 W15a). A separate
//! process, so a crash or the weight of egui and winit never touches the bars. Changes are written to `settings.json` as
//! they are made; the shell reloads the file.
//!
//! Usage: `dbb-settings [--page general|appearance|presets|top-bar|dock|pinned|advanced|about] [--monitor secondary]
//! [--scroll-to <points>] [--open-dropdown <row key>]`. A second launch brings the open window to the front (on that
//! page). `--monitor secondary` opens the window on the second monitor, `--scroll-to` scrolls the page and keeps its
//! scroll bar shown and `--open-dropdown dock.hover_effect` opens that row's list (dev switches for desktop checks that
//! must stay off the main monitor and need no input).
//!
//! Release builds have no console window; debug builds keep it for logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod clipboard;
#[cfg(windows)]
mod gfx;
#[cfg(windows)]
mod logger;
#[cfg(windows)]
mod os;
#[cfg(windows)]
mod preview;
#[cfg(windows)]
mod shadow_win;
#[cfg(windows)]
mod single;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod wallpaper;
#[cfg(windows)]
mod watch;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;
    use std::rc::Rc;

    use dbb_settings::page::parse_args;
    use winit::{event_loop::EventLoop, platform::windows::EventLoopBuilderExtWindows};

    let args: Vec<String> = std::env::args().skip(1).collect();
    let parsed = match parse_args(&args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("dbb-settings: {e}\nusage: dbb-settings [--page general|appearance|top-bar|dock|pinned|advanced|about] [--monitor secondary] [--scroll-to <points>] [--open-dropdown <key>]");
            return ExitCode::from(2);
        }
    };
    logger::init();
    log::info!("dbb-settings {} start", env!("CARGO_PKG_VERSION"));

    if !single::claim() {
        log::info!("already open; asking it to come forward");
        single::activate_first_waiting(parsed.page);
        logger::flush();
        return ExitCode::SUCCESS;
    }

    // The hook sees the message a second launch posts (`single::WM_SHOW_PAGE`) before winit does. The proxy only exists
    // once the loop is built, so the hook gets it through a cell filled right after.
    let proxy_cell: Rc<std::cell::OnceCell<winit::event_loop::EventLoopProxy<app::UserEvent>>> =
        Rc::default();
    let hook_cell = proxy_cell.clone();
    let mut builder = EventLoop::<app::UserEvent>::with_user_event();
    builder.with_msg_hook(move |msg| {
        use windows::Win32::UI::WindowsAndMessaging::MSG;
        // SAFETY: winit passes a pointer to the `MSG` it is about to dispatch, valid for the call.
        let msg = unsafe { &*msg.cast::<MSG>() };
        if msg.message != single::WM_SHOW_PAGE {
            return false;
        }
        if let Some(proxy) = hook_cell.get() {
            let _ = proxy.send_event(app::UserEvent::Show(msg.wParam.0));
        }
        true
    });
    let event_loop = match builder.build() {
        Ok(l) => l,
        Err(e) => {
            log::error!("event loop: {e}");
            logger::flush();
            return ExitCode::FAILURE;
        }
    };
    let proxy = event_loop.create_proxy();
    let _ = proxy_cell.set(proxy.clone());

    let mut app = app::App::new(
        parsed.page,
        parsed.secondary_monitor,
        parsed.scroll_to,
        parsed.open_dropdown.clone(),
        proxy,
    );
    let result = event_loop.run_app(&mut app);
    if let Err(e) = &result {
        log::error!("event loop: {e}");
    }
    if let Some(why) = &app.failure {
        show_error(why);
    }
    logger::flush();
    if result.is_ok() && app.failure.is_none() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// A release build has no console: the reason the window could not open goes into a message box.
#[cfg(windows)]
fn show_error(why: &str) {
    use windows::{
        core::{w, PCWSTR},
        Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK},
    };
    let text: Vec<u16> = format!("The settings window could not open.\n\n{why}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `text` is NUL-terminated and outlives the call; the caption is a literal.
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            w!("dbb Settings"),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("dbb-settings runs on Windows only");
}
