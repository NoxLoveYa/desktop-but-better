//! live-backdrop: the test harness of `docs/live-backdrop.md` for the live backdrop of `dbb_win`.
//! See README.md.

mod cli;
mod harness;
mod measure;
mod selftest;
mod sources;
mod stage;

use std::{process::ExitCode, sync::OnceLock};

use windows::{
    core::BOOL,
    Win32::System::Console::{SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_C_EVENT},
};
use dbb_win::monitor;
use winit::event_loop::{EventLoop, EventLoopProxy};

use harness::shared::UserEvent;

/// Where Ctrl+C sends its quit event.
static QUIT: OnceLock<EventLoopProxy<UserEvent>> = OnceLock::new();

unsafe extern "system" fn on_ctrl(kind: u32) -> BOOL {
    if kind == CTRL_C_EVENT || kind == CTRL_BREAK_EVENT {
        if let Some(proxy) = QUIT.get() {
            let _ = proxy.send_event(UserEvent::Quit);
        }
        return BOOL(1);
    }
    BOOL(0)
}

fn main() -> ExitCode {
    dbb_win::dpi::make_dpi_aware();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args = match cli::parse(&args) {
        Ok(Some(a)) => a,
        Ok(None) => {
            print!("{}", cli::USAGE);
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    if args.list_monitors {
        for (name, m) in [
            ("primary", monitor::monitor_at(0, 0)),
            ("secondary", monitor::secondary_monitor()),
        ] {
            match m {
                Some(m) => println!("{name}: {}x{} at ({}, {}), {} Hz", m.w, m.h, m.x, m.y, m.refresh_hz),
                None => println!("{name}: none"),
            }
        }
        return ExitCode::SUCCESS;
    }
    let event_loop = match EventLoop::<UserEvent>::with_user_event().build() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("error: event loop: {e}");
            return ExitCode::FAILURE;
        }
    };
    let proxy = event_loop.create_proxy();
    let _ = QUIT.set(proxy.clone());
    let _ = unsafe { SetConsoleCtrlHandler(Some(on_ctrl), true) };

    let mut app = harness::app::App::new(args, proxy);
    if let Err(e) = event_loop.run_app(&mut app) {
        eprintln!("error: {e}");
        return ExitCode::FAILURE;
    }
    let ok = app.finish();
    drop(app);
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
