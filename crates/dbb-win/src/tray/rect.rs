//! `Shell_NotifyIconGetRect` on the wire: what shell32 sends to `Shell_TrayWnd` and what it expects back. Pure.
//!
//! Not documented by Microsoft; read off the real `shell32` on Windows 11 (build 26300) with a stand-in `Shell_TrayWnd` on a
//! private desktop that logged the call and answered with chosen values (2026-12-06):
//!
//! * `WM_COPYDATA`, `dwData` 3, 40 bytes: `u32` signature `0x34753423` (the one of the `Shell_NotifyIcon` calls), `u32` op,
//!   then the `NOTIFYICONIDENTIFIER` in its 32-bit layout from offset 8: `u32` size (0x20), `u32` 0, `u32` `hWnd` (the low
//!   32 bits of the handle), `u32` `uID`, 16 bytes `guidItem`. `wParam` is the caller's `hWnd`.
//! * One `Shell_NotifyIconGetRect` makes two calls, op 2 first and then op 1. The reply is the `LRESULT`, and only its low 32
//!   bits count: op 2 returns `MAKELONG(left, top)` and op 1 returns `MAKELONG(width, height)`, each lane a signed 16-bit
//!   value (so a monitor left of the primary, `x` -2560, works). The call returns `S_OK` with
//!   `{left, top, left + width, top + height}`. A reply of 0 makes it return `E_FAIL`: the icon is unknown.

/// `COPYDATASTRUCT.dwData` of a `Shell_NotifyIconGetRect` call.
pub const DW_DATA_GETRECT: usize = 3;
/// The signature at the start of the buffer (also the one of `Shell_NotifyIcon`, `dwData` 1).
pub const SIGNATURE: u32 = 0x3475_3423;
/// The bytes of the buffer.
pub const REQUEST_LEN: usize = 40;
/// The `NOTIFYICONIDENTIFIER` size that shell32 writes in the buffer.
const IDENTIFIER_SIZE: u32 = 0x20;

/// What the call asks for. Shell32 asks for the position first and the size second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// Op 1: `MAKELONG(width, height)`.
    Size,
    /// Op 2: `MAKELONG(left, top)`.
    Position,
}

/// One `Shell_NotifyIconGetRect` call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub op: Op,
    /// The low 32 bits of the icon's `hWnd` (0: the call names the icon by GUID).
    pub hwnd: u32,
    pub uid: u32,
    /// All zero: the call names the icon by `(hWnd, uID)`.
    pub guid: [u8; 16],
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// Reads the buffer of a `dwData` 3 call. `None`: not a layout we know (the call is handed on to explorer as it is).
pub fn parse_request(bytes: &[u8]) -> Option<Request> {
    if bytes.len() != REQUEST_LEN
        || u32_at(bytes, 0) != SIGNATURE
        || u32_at(bytes, 8) != IDENTIFIER_SIZE
    {
        return None;
    }
    let op = match u32_at(bytes, 4) {
        1 => Op::Size,
        2 => Op::Position,
        _ => return None,
    };
    let mut guid = [0u8; 16];
    guid.copy_from_slice(&bytes[24..40]);
    Some(Request {
        op,
        hwnd: u32_at(bytes, 16),
        uid: u32_at(bytes, 20),
        guid,
    })
}

/// `MAKELONG(a, b)` of two values clamped to the signed 16-bit range the lanes hold.
fn lanes(a: i32, b: i32) -> isize {
    let lane = |v: i32| u32::from(v.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16 as u16);
    ((lane(b) << 16) | lane(a)) as isize
}

/// The `LRESULT` for `op` and the icon's screen rectangle `(left, top, right, bottom)`. Never 0 (that is "unknown icon"): a
/// position of exactly `(0, 0)` is answered as `(1, 0)`, and a size is at least 1 by 1.
pub fn reply(op: Op, rect: (i32, i32, i32, i32)) -> isize {
    let (left, top, right, bottom) = rect;
    match op {
        Op::Position => lanes(left, top).max(1),
        Op::Size => lanes((right - left).max(1), (bottom - top).max(1)),
    }
}

/// The strip a monitor gives to a bar of ours, as `(left, top, right, bottom)`: what the work area `work` lost against the
/// whole monitor `monitor`, on the edge where it lost the most. `None`: the work area is the monitor (no bar there).
///
/// Apps that do not ask `Shell_NotifyIconGetRect` look the taskbar window up (`FindWindow("Shell_TrayWnd")`), read its
/// rectangle and compare it with the screen to learn the edge it is on and where to open their menu. Our window is that
/// taskbar for them, so it must have the rectangle of a taskbar: the strip of the bar they clicked.
pub fn strip_of(
    monitor: (i32, i32, i32, i32),
    work: (i32, i32, i32, i32),
) -> Option<(i32, i32, i32, i32)> {
    let (ml, mt, mr, mb) = monitor;
    let (wl, wt, wr, wb) = work;
    let edges = [
        (wt - mt, (ml, mt, mr, wt)),
        (mb - wb, (ml, wb, mr, mb)),
        (wl - ml, (ml, mt, wl, mb)),
        (mr - wr, (wr, mt, mr, mb)),
    ];
    edges
        .into_iter()
        .filter(|(lost, _)| *lost > 0)
        .max_by_key(|(lost, _)| *lost)
        .map(|(_, strip)| strip)
}

/// The request shell32 makes, for the tests of the host (they send it to a window of their own).
pub fn build_request(op: u32, hwnd: u32, uid: u32, guid: [u8; 16]) -> Vec<u8> {
    let mut b = Vec::with_capacity(REQUEST_LEN);
    for v in [SIGNATURE, op, IDENTIFIER_SIZE, 0, hwnd, uid] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&guid);
    b
}

#[cfg(test)]
mod tests;
