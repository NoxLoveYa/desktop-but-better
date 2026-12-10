//! The window and command intents (`docs/launcher-extras.md` §2.4, §3.2, §3.3.3, §3.4). Each reaches one [`Runner`]
//! call. Nothing here trusts the model: a URL must be one `web::url` builds, an elevated end names only processes the
//! last listing showed as elevated, and commands that are off do nothing.

use std::sync::Arc;

use dbb_launcher::intent::{Intent, ProcRef};
use dbb_launcher::web;

use super::{Ctx, EndDone, RunDone};
use crate::apps::launch::Line;
use crate::launcher::commands::run;
use crate::launcher::sources::Msg;

pub(super) fn run(cx: &mut Ctx, intent: Intent) {
    match intent {
        // The panel runs a switch in its own handler, before it closes (§2.4); one that reaches the link is a bug.
        Intent::Switch { .. } => log::warn!("launcher: a switch reached the link and was dropped"),
        Intent::CloseWindow { hwnd } => cx.runner.close_window(hwnd),
        Intent::Need(_) => {}
        Intent::Run { line, admin } if cx.cmd.on => run_line(cx, line, admin),
        Intent::ForgetRun { line } => cx.history.forget_run(&line, cx.now),
        Intent::EndProcesses { procs, force } if cx.cmd.on => end(cx, procs, force),
        Intent::EndElevated { procs } if cx.cmd.on => end_elevated(cx, &procs),
        Intent::OpenUrl { url } if cx.cmd.on => open_url(cx, url),
        Intent::Run { .. }
        | Intent::EndProcesses { .. }
        | Intent::EndElevated { .. }
        | Intent::OpenUrl { .. } => {
            log::debug!("launcher: a command intent was dropped: commands are off")
        }
        _ => log::debug!("launcher: an intent without a runner was dropped"),
    }
}

/// Hands the line to the launch thread; its answer comes back as [`Msg::Ran`].
fn run_line(cx: &mut Ctx, line: String, admin: bool) {
    let (mail, tick, text) = (Arc::clone(cx.mail), cx.tick, line.clone());
    let done: RunDone = Box::new(move |result| {
        mail.push(Msg::Ran {
            line: text,
            tick,
            result,
        });
    });
    cx.runner.run_line(line, admin, done);
}

/// The first Enter asks the tracked windows of the programs to close; the second ends them (§3.3.3).
fn end(cx: &mut Ctx, procs: Vec<ProcRef>, force: bool) {
    if !force {
        for hwnd in cx.cmd.procs.windows_of(&procs) {
            cx.runner.close_window(hwnd);
        }
        return;
    }
    let (mail, token) = (Arc::clone(cx.mail), cx.cmd.procs.begin());
    let done: EndDone = Box::new(move |ended| {
        mail.push(Msg::Ended {
            refused: ended.refused,
        });
        mail.push(Msg::Procs {
            token,
            answer: Ok(ended.list),
        });
    });
    cx.runner.end_processes(procs, done);
}

/// `taskkill` under a UAC prompt for the elevated processes of the last listing (§3.3.3, D3).
fn end_elevated(cx: &mut Ctx, procs: &[ProcRef]) {
    let shown = cx.cmd.procs.elevated_in_list(procs);
    if shown.len() != procs.len() {
        log::warn!(
            "launcher: an elevated end named a process the listing did not show as elevated"
        );
    }
    let Some(dir) = cx.runner.system_dir() else {
        log::warn!("launcher: the System32 folder is unknown; nothing was ended");
        return;
    };
    if let Some(line) = run::taskkill(&dir, &shown) {
        cx.runner.execute(line, "elevated end");
    }
}

/// A search URL opens in the default browser; anything else the model sends is refused.
fn open_url(cx: &mut Ctx, url: String) {
    if !web::is_search_url(&url) {
        log::warn!("launcher: a URL that is not a search URL was refused");
        return;
    }
    cx.runner.execute(
        Line {
            file: url,
            ..Line::default()
        },
        "web search",
    );
}

#[cfg(test)]
mod tests;
