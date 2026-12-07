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

/// Whether a `WM_COPYDATA` is a tray call worth reporting: `dwData` 1, `1 <= cbData <= MAX_PAYLOAD`, and data to read.
pub fn wants_copydata(dw_data: usize, cb_data: u32, has_data: bool) -> bool {
    dw_data == DW_DATA_TRAY && has_data && (1..=MAX_PAYLOAD).contains(&cb_data)
}

/// Whether the first `len` units of `buf` (what `GetClassNameW` returned: its count, 0 when it failed) are [`TRAY_CLASS`].
pub fn is_tray_class(buf: &[u16], len: i32) -> bool {
    let Ok(len) = usize::try_from(len) else {
        return false;
    };
    buf.get(..len)
        .is_some_and(|class| class.iter().copied().eq(TRAY_CLASS.encode_utf16()))
}

#[cfg(test)]
mod tests;
