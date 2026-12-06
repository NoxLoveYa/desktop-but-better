//! The start of a settings process (what `main` of each binary calls): arguments, log, single-instance check, event
//! loop and the run itself.

use std::process::ExitCode;
use std::rc::Rc;

use winit::{
    event_loop::{EventLoop, EventLoopProxy},
    platform::windows::EventLoopBuilderExtWindows,
};

use super::{App, UserEvent};
use crate::page::parse_args;
use crate::{logger, single, Flavor};

/// Runs the settings app of `flavor` to its end. A second launch brings the open window of the same flavor to the front
/// (on the page of `--page`) and returns at once.
pub fn run(flavor: Flavor) -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let parsed = match parse_args(&args) {
        Ok(a) => a,
        Err(e) => {
            let name = flavor.log_name();
            eprintln!("{name}: {e}\nusage: {name} [--page general|appearance|top-bar|dock|pinned|advanced|about] [--monitor secondary] [--scroll-to <points>] [--open-dropdown <key>]");
            return ExitCode::from(2);
        }
    };
    logger::init(flavor);
    log::info!("{} {} start", flavor.log_name(), env!("CARGO_PKG_VERSION"));

    if !single::claim(flavor) {
        log::info!("already open; asking it to come forward");
        single::activate_first_waiting(flavor, parsed.page);
        logger::flush();
        return ExitCode::SUCCESS;
    }

    let (event_loop, proxy) = match build_loop() {
        Ok(l) => l,
        Err(e) => {
            log::error!("event loop: {e}");
            logger::flush();
            return ExitCode::FAILURE;
        }
    };

    let mut app = App::new(
        flavor,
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

/// The event loop and a proxy to it. The hook sees the message a second launch posts (`single::WM_SHOW_PAGE`) before
/// winit does. The proxy only exists once the loop is built, so the hook gets it through a cell filled right after.
fn build_loop() -> Result<(EventLoop<UserEvent>, EventLoopProxy<UserEvent>), String> {
    let proxy_cell: Rc<std::cell::OnceCell<EventLoopProxy<UserEvent>>> = Rc::default();
    let hook_cell = proxy_cell.clone();
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    builder.with_msg_hook(move |msg| {
        use windows::Win32::UI::WindowsAndMessaging::MSG;
        // SAFETY: winit passes a pointer to the `MSG` it is about to dispatch, valid for the call.
        let msg = unsafe { &*msg.cast::<MSG>() };
        if msg.message != single::WM_SHOW_PAGE {
            return false;
        }
        if let Some(proxy) = hook_cell.get() {
            let _ = proxy.send_event(UserEvent::Show(msg.wParam.0));
        }
        true
    });
    let event_loop = builder.build().map_err(|e| e.to_string())?;
    let proxy = event_loop.create_proxy();
    let _ = proxy_cell.set(proxy.clone());
    Ok((event_loop, proxy))
}

/// A release build has no console: the reason the window could not open goes into a message box.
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
