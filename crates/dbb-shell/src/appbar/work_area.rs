//! The one check of the direct call's effect on the work area, and the AppBar method that arms it.

use std::mem::size_of;
use std::sync::Mutex;

use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONULL},
    UI::WindowsAndMessaging::SetTimer,
};

use super::{strip_reserved, AppBar};
use crate::bar::{Edge, Rect};

/// How long after the first direct `SETPOS` the work area is read: explorer cuts it a moment after the call returns (the
/// live log read it too early at +0.4 s and warned, yet it was cut a few seconds later).
pub const WORK_AREA_CHECK_MS: u32 = 2000;

/// The one check of the direct call's effect on the work area: made once per process, [`WORK_AREA_CHECK_MS`] after the first
/// `SETPOS` that went through it.
pub(super) struct WorkAreaCheck {
    /// The check was armed (it is never armed twice).
    armed: bool,
    /// What the check reads once the timer fires.
    pending: Option<(Edge, Rect)>,
}

impl WorkAreaCheck {
    pub(super) const fn new() -> Self {
        Self {
            armed: false,
            pending: None,
        }
    }

    /// `true` the first time only: the caller starts the timer.
    pub(super) fn arm(&mut self, edge: Edge, strip: Rect) -> bool {
        if self.armed {
            return false;
        }
        self.armed = true;
        self.pending = Some((edge, strip));
        true
    }

    /// The strip to check, once.
    pub(super) fn take(&mut self) -> Option<(Edge, Rect)> {
        self.pending.take()
    }
}

static WORK_AREA_CHECK: Mutex<WorkAreaCheck> = Mutex::new(WorkAreaCheck::new());

/// The work-area timer fired ([`msgs::TIMER_WORK_AREA`]): the strip of the first direct `SETPOS` must have cut its monitor's
/// work area by now. If not, Windows' app bar layout changed under us.
pub fn check_work_area_reserved() {
    let Some((edge, strip)) = WORK_AREA_CHECK.lock().ok().and_then(|mut c| c.take()) else {
        return;
    };
    let probe = RECT {
        left: strip.left,
        top: strip.top,
        right: strip.right,
        bottom: strip.bottom,
    };
    // SAFETY: plain calls; `info` has `cbSize` set and outlives the call.
    let work = unsafe {
        let monitor = MonitorFromRect(&probe, MONITOR_DEFAULTTONULL);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        (!monitor.is_invalid() && GetMonitorInfoW(monitor, &mut info).as_bool())
            .then_some(info.rcWork)
    };
    if let Some(w) = work {
        let work = Rect {
            left: w.left,
            top: w.top,
            right: w.right,
            bottom: w.bottom,
        };
        if !strip_reserved(edge, strip, work) {
            log::warn!("direct app bar call did not reserve; Windows layout changed?");
        }
    }
}

impl AppBar {
    /// Once per process, after the first `SETPOS` that went through the direct call: arms the one-shot timer that reads the
    /// work area ([`check_work_area_reserved`]); explorer has not cut it yet when the call returns.
    pub(super) fn check_direct_reserved(&self, strip: Rect) {
        if !crate::tray::direct_app_bars() || strip.height() <= 0 {
            return;
        }
        if !WORK_AREA_CHECK
            .lock()
            .is_ok_and(|mut c| c.arm(self.edge, strip))
        {
            return;
        }
        let app = crate::msgs::app_hwnd();
        if app != 0 {
            // SAFETY: our own window and timer id; a one-shot, killed by its handler.
            unsafe {
                SetTimer(
                    Some(HWND(app as *mut _)),
                    crate::msgs::TIMER_WORK_AREA,
                    WORK_AREA_CHECK_MS,
                    None,
                )
            };
        }
    }
}
