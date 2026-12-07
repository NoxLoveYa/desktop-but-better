//! What the hook looks at before it reports a message (pure: no Win32 call, no allocation, no panic path). The hook procedure
//! runs inside explorer, so every test of "is this message ours to report" is here and tested.

/// `COPYDATASTRUCT.dwData` of a `Shell_NotifyIcon` call.
pub const DW_DATA_TRAY: usize = 1;

/// Largest payload reported: the bound `dbb_win::tray::payload::MAX_PAYLOAD` puts on what it parses (a test compares them).
pub const MAX_PAYLOAD: u32 = 65536;

/// The class of explorer's primary taskbar window, the target of every `Shell_NotifyIcon` call.
pub const TRAY_CLASS: &str = "Shell_TrayWnd";

/// UTF-16 units asked of `GetClassNameW`: longer than [`TRAY_CLASS`], so a longer class name is cut and cannot match.
pub const CLASS_BUF: usize = 32;

/// How long the hook stays off after a send to the observer failed or timed out (the circuit breaker, [`pause_until`]).
pub const BREAKER_MS: u64 = 5000;

/// Candidates of the observer's class looked at per lookup at most (a window of that class that is not dbb's is walked past).
pub const MAX_CANDIDATES: usize = 8;

/// Whether a `WM_COPYDATA` is a tray call worth reporting: `dwData` 1, `1 <= cbData <= MAX_PAYLOAD`, and data to read.
pub fn wants_copydata(dw_data: usize, cb_data: u32, has_data: bool) -> bool {
    dw_data == DW_DATA_TRAY && has_data && (1..=MAX_PAYLOAD).contains(&cb_data)
}

/// Whether the first `len` units of `buf` (what `GetClassNameW` returned: its count, 0 when it failed) are `name`.
pub fn class_is(buf: &[u16], len: i32, name: &str) -> bool {
    let Ok(len) = usize::try_from(len) else {
        return false;
    };
    buf.get(..len)
        .is_some_and(|class| class.iter().copied().eq(name.encode_utf16()))
}

/// [`class_is`] for [`TRAY_CLASS`].
pub fn is_tray_class(buf: &[u16], len: i32) -> bool {
    class_is(buf, len, TRAY_CLASS)
}

/// The tick (`GetTickCount64`, milliseconds) until which the hook sends nothing, after a send failed at `now`.
pub fn pause_until(now: u64) -> u64 {
    now.saturating_add(BREAKER_MS)
}

/// Whether the hook sits out this call: `now` is before the tick a failed send set ([`pause_until`]; 0: never failed).
pub fn paused(now: u64, until: u64) -> bool {
    now < until
}

/// The `wParam` of a report: the low 32 bits of the tick (`GetTickCount64`) at which the hook read the call, shifted left by
/// one, and in bit 0 whether explorer's answer to the call was non-zero. The observer takes the age of the report from the tick
/// ([`report_age`]): a report that comes after the hook gave up waiting is a late one, not a fresh call.
pub fn pack_report(tick: u64, answered: bool) -> usize {
    (tick as u32 as usize).wrapping_shl(1) | usize::from(answered)
}

/// The tick (low 32 bits) and explorer's answer in a [`pack_report`] word.
pub fn unpack_report(word: usize) -> (u32, bool) {
    (word.wrapping_shr(1) as u32, word & 1 != 0)
}

/// Milliseconds from `tick` (the low 32 bits of a `GetTickCount64`) to `now` (a later one), across the 32-bit wrap.
pub fn report_age(now: u64, tick: u32) -> u32 {
    (now as u32).wrapping_sub(tick)
}

/// Whether a report this old reached the observer after the hook stopped waiting for it ([`crate::SEND_TIMEOUT_MS`]). A tick
/// ahead of `now` wraps to a huge age and counts as late too.
pub fn is_late(age_ms: u32) -> bool {
    age_ms > crate::SEND_TIMEOUT_MS
}

/// Whether the hook sits out a call to `target` (the observer window it found, as a handle value) because a send to
/// `failed` (the handle of the send that failed) opened the breaker at `until`: a lookup that finds another window is not
/// held back by a failure of the old one.
pub fn breaker_open(now: u64, until: u64, failed: isize, target: isize) -> bool {
    paused(now, until) && failed == target
}

/// Whether a window whose process has integrity level `candidate` (the last sub-authority of its token's label SID) may be
/// taken for dbb's observer by explorer, whose own level is `own`: not lower. A process of a lower level (a sandboxed one)
/// that squats on the class would otherwise be handed every tray call, and could stall explorer's tray thread.
pub fn rid_trusted(candidate: u32, own: u32) -> bool {
    candidate >= own
}

#[cfg(test)]
mod tests;
