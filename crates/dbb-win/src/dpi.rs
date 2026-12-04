//! DPI awareness: per-monitor v2, so that every coordinate in the app (window rects, monitor
//! rects, capture textures, the cursor) is in physical pixels and the desktop pixels around the
//! glass stay aligned 1:1.

use windows::Win32::UI::HiDpi::{
    AreDpiAwarenessContextsEqual, GetThreadDpiAwarenessContext, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

/// Per-monitor DPI awareness v2, before any window exists. winit would set the same; this makes
/// it explicit.
pub fn make_dpi_aware() {
    // Fails with "access denied" when the awareness is already set (manifest or winit).
    // SAFETY: a plain call with a constant context; it has no pointers.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// True when the thread runs per-monitor DPI aware v2, i.e. every rect from [`crate::window`]
/// is in real device pixels. If it ever were not, the caller widens its safety margin.
pub fn per_monitor_v2() -> bool {
    // SAFETY: plain calls with no pointers; the context is a thread-local handle value.
    unsafe {
        AreDpiAwarenessContextsEqual(
            GetThreadDpiAwarenessContext(),
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        )
    }
    .as_bool()
}
