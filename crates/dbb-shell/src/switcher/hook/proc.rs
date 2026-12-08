//! The keyboard hook procedure: one event in, at most one post per machine, at most one `SendInput` for the mask key
//! (`docs/start-launcher.md` 2.8; the Win key's own mask, and the replacement of its up, are sent by `launch`).
//! Nothing here allocates, locks, logs or waits: Windows removes a hook that is slow.

use std::sync::atomic::Ordering;

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{CallNextHookEx, KBDLLHOOKSTRUCT};

use super::decide::run_in_order;
use super::keyio::send_mask_key;
use super::ui::{switcher_active, COUNTERS};
use super::{launch, note_switcher_flag, switcher_part, HC_ACTION};
use crate::switcher::rules::is_own_key;

pub(super) unsafe extern "system" fn ll_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // A panic must not unwind into Windows. This guard works in debug builds only: release builds set `panic = "abort"`
    // (root `Cargo.toml`), where a panic ends the process before `catch_unwind` sees it. In debug a panic passes the key on.
    if code == HC_ACTION
        && std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| on_key(lparam)))
            .unwrap_or(false)
    {
        return LRESULT(1);
    }
    // SAFETY: forwarding the call this procedure got.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// One keyboard event. `true`: swallow it. Under 50 us: the machines, at most one post each, at most one mask key.
///
/// The order (`docs/start-launcher.md` 2.8, [`run_in_order`]): one of our own tagged keys passes both machines; the Win
/// machine runs first (it may swallow Ctrl+Esc and the type-ahead); the switcher machine runs second, unchanged. Either
/// swallowing swallows.
fn on_key(lparam: LPARAM) -> bool {
    let app = crate::msgs::app_hwnd();
    if app == 0 {
        // Nobody to show a switcher or a panel: Alt+Tab and Start stay Windows'.
        return false;
    }
    // SAFETY: for `HC_ACTION` Windows passes a pointer to a `KBDLLHOOKSTRUCT` valid for this call.
    let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
    let flags = kb.flags.0;
    COUNTERS.events.fetch_add(1, Ordering::Relaxed);
    // The flag as this event sees it, so a flag that turned on between two syncs never meets a stale session.
    let switcher_on = switcher_active();
    note_switcher_flag(switcher_on);
    let out = run_in_order(
        is_own_key(flags, kb.dwExtraInfo),
        || launch::key_part(app, kb.vkCode, kb.scanCode, flags, kb.time),
        switcher_on,
        || switcher_part(app, kb, flags),
    );
    if out.swallow {
        COUNTERS.swallowed.fetch_add(1, Ordering::Relaxed);
    }
    if out.mask {
        // After both machines are stored: the two events this sends come back through this procedure (and are skipped).
        send_mask_key();
    }
    out.swallow
}
