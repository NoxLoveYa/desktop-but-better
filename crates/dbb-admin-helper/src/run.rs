//! The three modes of the program (`cli::Mode`) as exit codes.

use dbb_admin_helper::{
    cli::{self, Mode},
    names,
    policy::Expected,
    server::{self, Exit, Options},
    setup,
    state::exit,
    winproc,
};
use windows::Win32::UI::WindowsAndMessaging::{PeekMessageW, MSG, PM_NOREMOVE};

use crate::ops::Ops;

/// How long a helper waits for its first client: dbb-shell starts the task and connects within seconds, and a helper
/// whose client never came (it exited meanwhile) ends instead of lingering.
const FIRST_CLIENT_MS: u32 = 120_000;

/// Exit code of `--serve` when it cannot serve (not set up, wrong place, wrong user, pipe taken).
const SERVE_FAILED: i32 = 1;

/// Runs the mode `args` ask for.
pub fn run(args: &[String]) -> i32 {
    match cli::parse(args) {
        Some(Mode::Serve) => serve(),
        Some(Mode::Install { sid }) => setup::install(&sid),
        Some(Mode::Uninstall) => setup::uninstall(),
        None => exit::USAGE,
    }
}

/// Whether this program is the installed copy (the helper serves only from the folder only administrators can write).
fn is_installed_copy() -> bool {
    let (Some(me), Some(installed)) = (winproc::current_exe(), setup::installed_exe()) else {
        return false;
    };
    matches!((me.canonicalize(), installed.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

fn serve() -> i32 {
    let Some(registration) = setup::read_registration() else {
        return SERVE_FAILED;
    };
    if !is_installed_copy() || winproc::current_user_sid().as_deref() != Some(&registration.sid) {
        return SERVE_FAILED;
    }
    let Some(pipe_name) = names::pipe_name(&registration.sid) else {
        return SERVE_FAILED;
    };
    let Some(session) = winproc::session_of(std::process::id()) else {
        return SERVE_FAILED;
    };
    // `AttachThreadInput` needs a message queue on this thread, and a peek makes one.
    let mut msg = MSG::default();
    // SAFETY: `msg` is a live local.
    let _ = unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE) };
    let opts = Options {
        pipe_name,
        sid: registration.sid,
        expected: Expected {
            session,
            client_image: registration.client_image,
        },
        first_client_ms: FIRST_CLIENT_MS,
    };
    match server::serve(&opts, &mut Ops) {
        Ok(Exit::ClientEnded | Exit::PipeBroken | Exit::NoClient) => exit::OK,
        Err(_) => SERVE_FAILED,
    }
}
