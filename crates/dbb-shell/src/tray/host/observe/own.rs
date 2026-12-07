//! Our own forwards, which explorer's hook sees too.
//!
//! The hook reports every tray call explorer receives, and that includes each one the host forwards after applying it. The
//! host keeps the bytes of the forwards in progress on a small shared stack ([`push_forward`] before the send, the guard pops
//! after it returns); the observer runs while that send is in progress, so a report equal to a stacked payload is ours and is
//! dropped ([`is_own_forward`]). Bounded by [`MAX_FORWARD_DEPTH`]: the host never has more forwards in flight.

use std::sync::Mutex;

use dbb_win::tray::payload::MAX_PAYLOAD;
use windows::Win32::Foundation::LPARAM;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;

use super::super::forward::MAX_FORWARD_DEPTH;
use super::super::DW_DATA_TRAY;

static STACK: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());

fn stack() -> std::sync::MutexGuard<'static, Vec<Vec<u8>>> {
    STACK.lock().unwrap_or_else(|p| p.into_inner())
}

/// Whether `bytes`, a call explorer reported, is one of the forwards in progress (`stack`: their payloads).
pub fn is_own_forward(stack: &[Vec<u8>], bytes: &[u8]) -> bool {
    stack.iter().any(|own| own == bytes)
}

/// [`is_own_forward`] against the host's stack now.
pub fn reported_is_ours(bytes: &[u8]) -> bool {
    is_own_forward(&stack(), bytes)
}

/// A payload on the stack until it is dropped.
pub struct OwnForward;

impl Drop for OwnForward {
    fn drop(&mut self) {
        stack().pop();
    }
}

/// Puts `bytes` on `stack` unless it is full ([`MAX_FORWARD_DEPTH`] payloads: the host never has more forwards in flight).
pub fn push_bounded(stack: &mut Vec<Vec<u8>>, bytes: Vec<u8>) -> bool {
    if stack.len() >= MAX_FORWARD_DEPTH as usize {
        return false;
    }
    stack.push(bytes);
    true
}

/// Puts the payload of the `WM_COPYDATA` `lp` on the stack, for a forward about to be sent; `None` when it is not a tray call
/// of a size the observer would take, or the stack is full. The forward runs on one thread and nests, so the guard's `pop`
/// takes the last one.
pub fn push_forward(lp: LPARAM) -> Option<OwnForward> {
    let cds = lp.0 as *const COPYDATASTRUCT;
    if cds.is_null() {
        return None;
    }
    // SAFETY: `lp` is the `COPYDATASTRUCT` of a `WM_COPYDATA` the system gave us, valid until we return; the size is capped
    // before the slice is made and the pointer is checked.
    let bytes = unsafe {
        let c = &*cds;
        let size = c.cbData as usize;
        if c.dwData != DW_DATA_TRAY || size == 0 || size > MAX_PAYLOAD || c.lpData.is_null() {
            return None;
        }
        std::slice::from_raw_parts(c.lpData as *const u8, size).to_vec()
    };
    push_bounded(&mut stack(), bytes).then_some(OwnForward)
}
