//! Calls handed on to explorer's tray (bounded, by depth) and the `WM_COPYDATA` of the apps.

use std::cell::Cell;
use std::sync::Arc;

use dbb_taskbar::os::windows::appbar_wire::WIRE_SIZE;
use dbb_win::tray::payload::{self, Packet, NIF_ICON, NIM_ADD, NIM_MODIFY};
use dbb_win::tray::policy;
use dbb_win::tray::rect;
use dbb_win::tray::table::{key_of, Outcome};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{
    InSendMessageEx, IsWindow, PostMessageW, SendMessageTimeoutW, SendNotifyMessageW,
    SMTO_ABORTIFHUNG, SMTO_BLOCK,
};

use super::explorer::find_explorer_tray;
use super::messages::{unwatch_process, watch_process};
use super::observe;
use super::taskbar_pos;
use super::{
    bump, hwnd_of, pid_of, with_state, DW_DATA_APPBAR, DW_DATA_TRAY, FORWARD_TIMEOUT_MS,
    MAX_PARSE_LOGS, NESTED_TIMEOUT_MS,
};
use crate::tray::icons;
use crate::tray::model::{Applied, Image};

pub(super) mod calls;
use calls::Seen;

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
            log::warn!(
                "tray host: {depth} forwards already wait for explorer; message {msg:#x} is answered here"
            );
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
    // Explorer's hook reports this very call to the observer, while we wait or (a send that timed out) later: it knows it by
    // these bytes (`observe::own`).
    let own = (payload == Payload::Tray && msg == policy::WM_COPYDATA)
        .then(|| observe::push_forward(lp))
        .flatten();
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
    if let Some(own) = own {
        own.settle(r.0 != 0);
    }
    (r.0 != 0).then_some(LRESULT(result as isize))
}

/// One `WM_COPYDATA`, copied out: its kind, its declared size and (for a tray call or a rectangle request) its bytes.
struct Call {
    dw: usize,
    size: usize,
    bytes: Vec<u8>,
    /// The number the call took when it arrived (`observe::next_stamp`): what orders it against the calls explorer reported.
    stamp: u64,
}

/// Copies what the call carries; `None`: no `COPYDATASTRUCT`.
fn read_call(lp: LPARAM) -> Option<Call> {
    let cds = lp.0 as *const COPYDATASTRUCT;
    if cds.is_null() {
        return None;
    }
    let stamp = observe::next_stamp();
    // SAFETY: for `WM_COPYDATA` the system passes a valid `COPYDATASTRUCT` whose `lpData` addresses `cbData` readable bytes
    // for the duration of this call. The kind is read first; the size is capped before the slice is made, and only a tray
    // message is copied out.
    unsafe {
        let c = &*cds;
        let size = c.cbData as usize;
        // An app bar call is copied only at the one size of the layout we know (`taskbar_pos`): any other is explorer's.
        let tray_sized = matches!(c.dwData, DW_DATA_TRAY | rect::DW_DATA_GETRECT)
            && size != 0
            && size <= payload::MAX_PAYLOAD;
        let bar_sized = c.dwData == DW_DATA_APPBAR && size == WIRE_SIZE;
        let wanted = (tray_sized || bar_sized) && !c.lpData.is_null();
        let bytes = if wanted {
            std::slice::from_raw_parts(c.lpData as *const u8, size).to_vec()
        } else {
            Vec::new()
        };
        Some(Call {
            dw: c.dwData,
            size,
            bytes,
            stamp,
        })
    }
}

/// What a call is, for the table and the log: the packet applied (`handled`: a call we hold), the rectangle request, the
/// payload that did not parse, or something else.
fn understand(call: &Call) -> (Seen, bool) {
    if call.dw == DW_DATA_TRAY {
        return match payload::parse(&call.bytes) {
            Ok(p) => {
                // A report of explorer's older than this call is stale (`observe::stamps`).
                with_state(|s| s.stamps.note_direct(key_of(&p.nid), call.stamp));
                let (handled, outcome) = handle_packet(&p);
                (Seen::Tray(Box::new(p), outcome), handled)
            }
            Err(e) => {
                note_parse_error(&e.to_string(), call.bytes.len());
                (
                    Seen::BadTray {
                        why: e.to_string(),
                        size: call.size,
                    },
                    false,
                )
            }
        };
    }
    if call.dw == rect::DW_DATA_GETRECT {
        if let Some(r) = rect::parse_request(&call.bytes) {
            return (Seen::Rect(r), false);
        }
    }
    (
        Seen::Other {
            dw: call.dw,
            size: call.size,
        },
        false,
    )
}

/// One `WM_COPYDATA`: copy the bytes out, understand them, keep the icon, hand the call on to explorer. Every call that
/// reaches us from an app is written to the log (rate limited), with the answer of explorer.
pub(super) fn on_copydata(wp: WPARAM, lp: LPARAM) -> LRESULT {
    // `wParam` of a `WM_COPYDATA` is the sender's window.
    let sender = pid_of(wp.0 as isize);
    let call = read_call(lp);
    let kind = call
        .as_ref()
        .map_or(Payload::Other, |c| Payload::of_copydata(c.dw));
    let (mut seen, handled) = call.as_ref().map_or((None, false), |c| {
        let (s, h) = understand(c);
        (Some(s), h)
    });
    // `Shell_NotifyIconGetRect`: explorer knows nothing of the places our bars drew the icons at, so an icon of ours is
    // answered here. Any other (explorer's own, an unknown layout) goes on to explorer.
    if let Some(s @ Seen::Rect(r)) = &seen {
        if let Some(reply) = crate::tray::rects::answer_request(r) {
            calls::log_call(sender, s, Some(reply), None);
            return LRESULT(reply);
        }
    }
    // `ABM_GETTASKBARPOS`: explorer's hidden taskbar is at the bottom, so apps would open their menus above the point, off
    // screen. While we host, the taskbar is the top bar; any call we cannot answer goes on to explorer.
    if let Some(reply) = call
        .as_ref()
        .filter(|c| c.dw == DW_DATA_APPBAR)
        .and_then(|c| taskbar_pos::answer(&c.bytes, sender))
    {
        return LRESULT(reply);
    }
    // Explorer gets the original call whatever we made of it: an unknown layout never breaks an app's icon.
    let forwarded = forward(policy::WM_COPYDATA, wp, lp, kind);
    // The call is still ours to read (the app waits in its `Shell_NotifyIcon`, its `HICON` is valid).
    let handled = handled || adopt_after_forward(&mut seen, forwarded);
    if let Some(s) = &seen {
        calls::log_call(sender, s, None, forwarded.map(|r| r.0));
    }
    app_answer(handled, forwarded)
}

/// A `NIM_MODIFY` for an icon we do not hold ([`Outcome::Adoptable`]) is the icon of an add that went to explorer **only
/// when explorer holds it**, which is what its reply to the same forwarded call says (`TRUE`). Then the icon is taken as an
/// add and the app is asked once to add it again, to us, so that its version (4 or 3) is set with us. Explorer saying
/// `FALSE` (or nothing) means the icon is not there: an app that deleted it and sends a late update gets no ghost icon.
/// `true` when the icon was adopted; the call's outcome in `seen` is then the table's (`Added`).
fn adopt_after_forward(seen: &mut Option<Seen>, forwarded: Option<LRESULT>) -> bool {
    let Some(Seen::Tray(p, outcome)) = seen else {
        return false;
    };
    if *outcome != Outcome::Adoptable || !forwarded.is_some_and(|r| r.0 != 0) {
        return false;
    }
    let pid = pid_of(p.nid.hwnd);
    let image = picture(p);
    let applied = crate::tray::adopt(p, image, pid);
    *outcome = applied.outcome;
    if applied.outcome != Outcome::Added {
        return false;
    }
    settled(pid, &applied);
    log::info!(
        "tray host: icon (hwnd {:#x}, uid {}, pid {pid}) is held by explorer: its NIM_MODIFY is taken as an add",
        p.nid.hwnd,
        p.nid.uid
    );
    tell_once(pid, p.nid.hwnd);
    true
}

/// The icon came to us at version 0 (explorer got its `NIM_SETVERSION`): `TaskbarCreated` to its own window, once per
/// process and start, makes the app add the icon again and set its version, with us now that our window is first. Only the
/// real host and a test host that restores icons (an isolated one tells no one else). Also used for an icon put back from
/// the saved list (`restore`).
pub(super) fn tell_once(pid: u32, hwnd: isize) {
    let msg = super::explorer::taskbar_created();
    let go = with_state(|s| s.announce && msg != 0 && s.reannounced.first(pid)).unwrap_or(false);
    if !go {
        return;
    }
    // SAFETY: a notify message of a registered id to a window of the app; a window that went away fails harmlessly.
    let sent = unsafe { SendNotifyMessageW(hwnd_of(hwnd), msg, WPARAM(0), LPARAM(0)) };
    let result = match sent {
        Ok(()) => "sent".to_owned(),
        Err(e) if super::refusals::is_uipi_refusal(e.code()) => "refused by UIPI".to_owned(),
        Err(e) => format!("not sent ({e})"),
    };
    log::info!("tray host: TaskbarCreated sent to {hwnd:#x} of pid {pid} (icon taken without its add, once per process): {result}");
}

/// What the app is told. A call on an icon we hold is answered `TRUE` by us: explorer, hidden and not the tray, says `FALSE`
/// to what it does not hold (an add of an icon it never took, a repeated add), and an app that is told so thinks its icon
/// is not there, retries and keeps its menu shut. Any other call gets explorer's answer; with no explorer to ask (it is
/// starting, or gone) the answer is ours too.
pub(super) fn app_answer(held: bool, explorer: Option<LRESULT>) -> LRESULT {
    match explorer {
        Some(_) if held => LRESULT(1),
        Some(r) => r,
        None => LRESULT(isize::from(held)),
    }
}

pub(super) fn note_parse_error(why: &str, len: usize) {
    with_state(|s| {
        s.parse_errors += 1;
        if s.parse_errors <= MAX_PARSE_LOGS {
            log::warn!(
                "tray host: payload not understood ({why}, {len} bytes); explorer still gets it"
            );
        }
    });
}

/// Whether a call carries a picture to read (`NIF_ICON` of an add or a modify, with a handle).
pub(super) fn wants_icon(p: &Packet) -> bool {
    let n = &p.nid;
    matches!(p.message, NIM_ADD | NIM_MODIFY) && n.flags & NIF_ICON != 0 && n.hicon != 0
}

/// The picture of a call that carries one, read now while the app waits in its call (any thread may read it: an `HICON` is a
/// handle of the session).
pub(super) fn read_picture(p: &Packet) -> Option<Image> {
    if !wants_icon(p) {
        return None;
    }
    match icons::extract(p.nid.hicon) {
        Ok(img) => Some(img),
        Err(e) => {
            log::debug!("tray host: icon {:#x} unreadable: {e}", p.nid.hicon);
            None
        }
    }
}

fn picture(p: &Packet) -> Option<Arc<Image>> {
    read_picture(p).and_then(|img| with_state(|s| s.cache.intern(img)))
}

/// Keeps what a call means: the picture, the table, the wait on the app's process. `true` when the call was one we hold; the
/// outcome is what the table made of it.
fn handle_packet(p: &Packet) -> (bool, Outcome) {
    handle_packet_with(p, picture(p))
}

/// [`handle_packet`] with the picture already read (a call explorer reported: the observer read it).
pub(super) fn handle_packet_with(p: &Packet, image: Option<Arc<Image>>) -> (bool, Outcome) {
    let pid = pid_of(p.nid.hwnd);
    let applied = crate::tray::apply(p, image, pid);
    settled(pid, &applied);
    if let Outcome::VersionSet(v) = applied.outcome {
        log::info!(
            "tray host: icon (hwnd {:#x}, uid {}, pid {pid}) is now version {v}",
            p.nid.hwnd,
            p.nid.uid
        );
    }
    // The icons of a repeated add are `Modified`; `DuplicateAdd` is another process's add of an icon it does not own, and an
    // `Adoptable` update is ours only once explorer says it holds the icon (`adopt_after_forward`).
    let held = matches!(
        applied.outcome,
        Outcome::Added
            | Outcome::Modified
            | Outcome::Deleted
            | Outcome::Focus
            | Outcome::VersionSet(_)
    );
    (held, applied.outcome)
}

/// What follows a change of the model: the UI is woken, the waits on the processes follow the icons.
pub(super) fn settled(pid: u32, applied: &Applied) {
    if applied.changed {
        crate::msgs::post_tray();
    }
    if let Some(idle) = applied.idle_pid {
        unwatch_process(idle);
    }
    if pid != 0 && matches!(applied.outcome, Outcome::Added | Outcome::Modified) {
        watch_process(pid);
    }
}
