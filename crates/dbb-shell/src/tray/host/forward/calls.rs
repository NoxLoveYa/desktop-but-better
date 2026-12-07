//! The line each call to our window writes to the log: what an app asked, what we made of it and what explorer said. One
//! owner click then shows exactly what the app wants (`info`, rate limited per sending process, see `dbb_win::tray::trace`).

use std::cell::RefCell;
use std::time::Instant;

use dbb_win::tray::payload::Packet;
use dbb_win::tray::rect::Request;
use dbb_win::tray::table::Outcome;
use dbb_win::tray::trace::{self, CallLog, Kind};

thread_local! {
    /// The limiter and its clock; the host's thread is the only one that logs calls.
    static CALL_LOG: RefCell<Option<(Instant, CallLog)>> = const { RefCell::new(None) };
}

/// What a call to our window was, as far as we understood it.
pub(super) enum Seen {
    /// A `Shell_NotifyIcon` call and what the table made of it.
    Tray(Box<Packet>, Outcome),
    /// A `dwData` 1 payload that did not parse.
    BadTray { why: String, size: usize },
    /// A `Shell_NotifyIconGetRect` call.
    Rect(Request),
    /// Any other `WM_COPYDATA` (app bar calls are `dwData` 0).
    Other { dw: usize, size: usize },
}

impl Seen {
    fn kind(&self) -> Kind {
        match self {
            Self::Tray(p, _) => Kind::of_message(p.message),
            Self::BadTray { .. } | Self::Rect(_) | Self::Other { .. } => Kind::Structural,
        }
    }
}

/// Whether a line about a call of `kind` from process `pid` (0: unknown) may be written now (the per-sender limiter).
pub(in crate::tray::host) fn allowed(pid: u32, kind: Kind) -> bool {
    CALL_LOG.with(|c| {
        let Ok(mut c) = c.try_borrow_mut() else {
            return false;
        };
        let (start, log) = c.get_or_insert_with(|| (Instant::now(), CallLog::default()));
        log.allow(pid, kind, start.elapsed().as_millis() as u64)
    })
}

/// `pid 5268 (lghub_system_tray.exe)`: the program is named so that nobody takes one process for another.
pub(in crate::tray::host) fn who(pid: u32) -> String {
    let name = crate::apps::identity::image_path(pid)
        .and_then(|p| p.rsplit(['\\', '/']).next().map(str::to_owned));
    match (pid, name) {
        (0, _) => "an unknown process".into(),
        (_, Some(n)) => format!("pid {pid} ({n})"),
        (_, None) => format!("pid {pid}"),
    }
}

/// The reply of explorer for the log: its `LRESULT`, or why there is none.
fn explorer_text(seen: &Seen, reply: Option<isize>) -> String {
    match (seen, reply) {
        (_, None) => "no reply (no explorer window, no answer in time, or too deep)".into(),
        (Seen::Rect(_), Some(r)) => trace::describe_reply(r),
        (_, Some(r)) => r.to_string(),
    }
}

/// What one call says in the log, without who sent it. `ours`: the reply we gave without asking explorer (a `GetRect` of an
/// icon we hold); `explorer`: what the forward returned (`None`: nothing was forwarded or it got no answer).
fn text(seen: &Seen, ours: Option<isize>, explorer: Option<isize>) -> String {
    let theirs = explorer_text(seen, explorer);
    match (seen, ours) {
        (Seen::Tray(p, outcome), _) => {
            format!(
                "{} -> {outcome:?}; explorer {theirs}",
                trace::describe_packet(p)
            )
        }
        (Seen::BadTray { why, size }, _) => {
            format!("a tray payload we do not understand ({why}, {size} bytes); explorer {theirs}")
        }
        (Seen::Rect(r), Some(reply)) => format!(
            "{}; answered here {}",
            trace::describe_request(r),
            trace::describe_reply(reply)
        ),
        (Seen::Rect(r), None) => {
            format!(
                "{}; forwarded, explorer {theirs}",
                trace::describe_request(r)
            )
        }
        (Seen::Other { dw, size }, _) => {
            format!("WM_COPYDATA dwData {dw} size {size}; explorer {theirs}")
        }
    }
}

/// Writes the line of one call (see [`text`]).
pub(super) fn log_call(sender: u32, seen: &Seen, ours: Option<isize>, explorer: Option<isize>) {
    if allowed(sender, seen.kind()) {
        log::info!(
            "tray call from {}: {}",
            who(sender),
            text(seen, ours, explorer)
        );
    }
}

/// The line of a call explorer received and the observer reported (`observe`): the same facts as [`log_call`], and the same
/// rate limits, with what the table made of it. Nothing was forwarded and no reply was given.
pub(in crate::tray::host) fn log_observed(sender: u32, p: &Packet, outcome: Outcome) {
    if allowed(sender, Kind::of_message(p.message)) {
        log::info!(
            "tray observed from {}: {} -> {outcome:?}",
            who(sender),
            trace::describe_packet(p)
        );
    }
}

/// A message other than `WM_COPYDATA` sent or posted to our window that is for the taskbar (the private range) or that
/// nobody here understands: `forwarded` says whether explorer got it.
pub(in crate::tray::host) fn log_message(msg: u32, wp: usize, lp: isize, forwarded: bool) {
    if allowed(0, Kind::Chatter) {
        log::info!(
            "tray window message {msg:#x} (wParam {wp:#x}, lParam {lp:#x}), {}",
            if forwarded {
                "forwarded to explorer"
            } else {
                "not forwarded"
            }
        );
    }
}

#[cfg(test)]
mod tests;
