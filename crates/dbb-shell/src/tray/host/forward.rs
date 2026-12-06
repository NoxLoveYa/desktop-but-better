//! Calls handed on to explorer's tray (bounded, by depth) and the `WM_COPYDATA` of the apps.

use std::cell::Cell;

use dbb_win::tray::payload::{self, Packet, NIF_ICON, NIM_ADD, NIM_MODIFY};
use dbb_win::tray::policy;
use dbb_win::tray::rect;
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{
    InSendMessageEx, IsWindow, PostMessageW, SendMessageTimeoutW, SMTO_ABORTIFHUNG, SMTO_BLOCK,
};

use super::explorer::find_explorer_tray;
use super::messages::{unwatch_process, watch_process};
use super::{
    bump, hwnd_of, pid_of, with_state, DW_DATA_TRAY, FORWARD_TIMEOUT_MS, MAX_PARSE_LOGS,
    NESTED_TIMEOUT_MS,
};
use crate::tray::icons;
/// How a call is forwarded to explorer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SendMode {
    /// `SMTO_BLOCK`: the thread dispatches nothing else while it waits.
    pub block: bool,
    pub timeout_ms: u32,
}

/// What to do with a call to forward.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForwardPlan {
    Send(SendMode),
    /// Too deep: the answer is ours (`TRUE` for what we hold, 0 for the rest).
    Answer,
}

/// Forwards in progress on the thread at most (the first, and one made inside its wait).
pub(super) const MAX_FORWARD_DEPTH: u32 = 2;

/// What a forwarded message carries, as far as the timeout is concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Payload {
    /// A `Shell_NotifyIcon` call (`dwData` 1): a lost one is an icon update the app repeats on its next call.
    Tray,
    /// Anything else (an app bar call, another message): it is not repeated by anyone, so it gets the full time.
    Other,
}

impl Payload {
    /// The kind of a `WM_COPYDATA` with this `dwData`.
    pub fn of_copydata(dw_data: usize) -> Self {
        if dw_data == DW_DATA_TRAY {
            Self::Tray
        } else {
            Self::Other
        }
    }
}

/// How to forward a call when `depth` forwards are in progress on this thread. The first waits normally (and dispatches what
/// is sent to us meanwhile, or explorer, which may be sending to us, would deadlock with us); one made from inside that wait
/// blocks everything else, so waits do not stack: a tray call for a shorter time, any other payload (app bar calls, our own
/// bars registering again after `TaskbarCreated`) for the full time.
pub fn forward_plan(depth: u32, payload: Payload) -> ForwardPlan {
    match (depth, payload) {
        (0, _) => ForwardPlan::Send(SendMode {
            block: false,
            timeout_ms: FORWARD_TIMEOUT_MS,
        }),
        (d, Payload::Tray) if d < MAX_FORWARD_DEPTH => ForwardPlan::Send(SendMode {
            block: true,
            timeout_ms: NESTED_TIMEOUT_MS,
        }),
        (d, Payload::Other) if d < MAX_FORWARD_DEPTH => ForwardPlan::Send(SendMode {
            block: true,
            timeout_ms: FORWARD_TIMEOUT_MS,
        }),
        _ => ForwardPlan::Answer,
    }
}

thread_local! {
    static FORWARD_DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// One forward in progress on this thread, counted until it is dropped.
pub(super) struct DepthGuard;

impl DepthGuard {
    pub(super) fn depth() -> u32 {
        FORWARD_DEPTH.with(Cell::get)
    }

    pub(super) fn enter() -> Self {
        FORWARD_DEPTH.with(|d| d.set(d.get() + 1));
        Self
    }
}

impl Drop for DepthGuard {
    fn drop(&mut self) {
        FORWARD_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

#[cfg(test)]
pub(super) static FORWARD_LOG: std::sync::Mutex<Vec<(u32, SendMode)>> =
    std::sync::Mutex::new(Vec::new());

/// Send `msg` to explorer's tray with a timeout and return its result. `None`: no explorer window, no answer, or too deep.
pub(super) fn forward(msg: u32, wp: WPARAM, lp: LPARAM, payload: Payload) -> Option<LRESULT> {
    let target = with_state(|s| {
        if !s.forward {
            return 0;
        }
        if let Some(t) = s.fixed_target {
            return t;
        }
        // SAFETY: `IsWindow` accepts any handle value.
        if s.explorer == 0 || !unsafe { IsWindow(Some(hwnd_of(s.explorer))) }.as_bool() {
            s.explorer = find_explorer_tray(s.ours).map_or(0, |(h, _)| h);
        }
        s.explorer
    })
    .filter(|h| *h != 0)?;
    let target = hwnd_of(target);
    // A message that arrived by PostMessage cannot be answered; post it on. (`WM_COPYDATA` is always sent.)
    // SAFETY: no reserved argument.
    let sent = unsafe { InSendMessageEx(None) } != 0;
    if !sent && msg != policy::WM_COPYDATA {
        // SAFETY: posts a message to a window of the shell process.
        return unsafe { PostMessageW(Some(target), msg, wp, lp) }
            .is_ok()
            .then_some(LRESULT(0));
    }
    let depth = DepthGuard::depth();
    let mode = match forward_plan(depth, payload) {
        ForwardPlan::Send(m) => m,
        ForwardPlan::Answer => {
            bump(|c| &c.forwards_answered);
            log::warn!("tray host: {depth} forwards already wait for explorer; message {msg:#x} is answered here");
            return None;
        }
    };
    #[cfg(test)]
    FORWARD_LOG
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push((depth, mode));
    bump(|c| {
        if depth == 0 {
            &c.forwards
        } else {
            &c.forwards_nested
        }
    });
    let _depth = DepthGuard::enter();
    let flags = if mode.block {
        SMTO_ABORTIFHUNG | SMTO_BLOCK
    } else {
        SMTO_ABORTIFHUNG
    };
    let mut result = 0usize;
    // SAFETY: for `WM_COPYDATA` `lp` is the `COPYDATASTRUCT` the system gave us, valid until we return; the system copies it
    // again for the target process. `result` outlives the call.
    let r = unsafe {
        SendMessageTimeoutW(
            target,
            msg,
            wp,
            lp,
            flags,
            mode.timeout_ms,
            Some(&mut result),
        )
    };
    (r.0 != 0).then_some(LRESULT(result as isize))
}

/// One `WM_COPYDATA`: copy the bytes out, understand them, keep the icon, hand the call on to explorer.
pub(super) fn on_copydata(wp: WPARAM, lp: LPARAM) -> LRESULT {
    let cds = lp.0 as *const COPYDATASTRUCT;
    let mut handled = false;
    let mut kind = Payload::Other;
    if !cds.is_null() {
        // SAFETY: for `WM_COPYDATA` the system passes a valid `COPYDATASTRUCT` whose `lpData` addresses `cbData` readable bytes
        // for the duration of this call. The kind is read first; the size is capped before the slice is made, and only a tray
        // message is copied out.
        let (dw, bytes) = unsafe {
            let c = &*cds;
            let len = c.cbData as usize;
            if !matches!(c.dwData, DW_DATA_TRAY | rect::DW_DATA_GETRECT)
                || c.lpData.is_null()
                || len == 0
                || len > payload::MAX_PAYLOAD
            {
                (c.dwData, Vec::new())
            } else {
                (
                    c.dwData,
                    std::slice::from_raw_parts(c.lpData as *const u8, len).to_vec(),
                )
            }
        };
        kind = Payload::of_copydata(dw);
        if kind == Payload::Tray {
            match payload::parse(&bytes) {
                Ok(p) => handled = handle_packet(&p),
                Err(e) => note_parse_error(&e.to_string(), bytes.len()),
            }
        } else if dw == rect::DW_DATA_GETRECT {
            // `Shell_NotifyIconGetRect`: explorer knows nothing of the places our bars drew the icons at, so an icon of
            // ours is answered here. Any other (explorer's own, an unknown layout) goes on to explorer.
            if let Some(reply) = crate::tray::rects::answer(&bytes) {
                return LRESULT(reply);
            }
        }
    }
    // Explorer gets the original call whatever we made of it: an unknown layout never breaks an app's icon.
    match forward(policy::WM_COPYDATA, wp, lp, kind) {
        Some(r) => r,
        // No explorer to ask (it is starting, or gone): the answer is ours.
        None => LRESULT(isize::from(handled)),
    }
}

fn note_parse_error(why: &str, len: usize) {
    with_state(|s| {
        s.parse_errors += 1;
        if s.parse_errors <= MAX_PARSE_LOGS {
            log::warn!(
                "tray host: payload not understood ({why}, {len} bytes); explorer still gets it"
            );
        }
    });
}

/// Keeps what a call means: the picture, the table, the wait on the app's process. `true` when the call was one we hold.
fn handle_packet(p: &Packet) -> bool {
    let n = &p.nid;
    let wants_icon =
        matches!(p.message, NIM_ADD | NIM_MODIFY) && n.flags & NIF_ICON != 0 && n.hicon != 0;
    let image = if wants_icon {
        match icons::extract(n.hicon) {
            Ok(img) => with_state(|s| s.cache.intern(img)),
            Err(e) => {
                log::debug!("tray host: icon {:#x} unreadable: {e}", n.hicon);
                None
            }
        }
    } else {
        None
    };
    let pid = pid_of(n.hwnd);
    let applied = crate::tray::apply(p, image, pid);
    if applied.changed {
        crate::msgs::post_tray();
    }
    use dbb_win::tray::table::Outcome;
    if let Some(idle) = applied.idle_pid {
        unwatch_process(idle);
    }
    if pid != 0 && matches!(applied.outcome, Outcome::Added | Outcome::Modified) {
        watch_process(pid);
    }
    matches!(
        applied.outcome,
        Outcome::Added
            | Outcome::Modified
            | Outcome::Deleted
            | Outcome::Focus
            | Outcome::VersionSet(_)
    )
}
