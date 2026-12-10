//! The `Windows.Graphics.Display.DisplayInformation` subscription per monitor (`docs/display-item.md` 5.3): told when HDR,
//! the SDR white level or the panel brightness changed elsewhere, while the popover is open. Work package WP7a.
//!
//! # Use
//!
//! [`watch`] on the UI thread (the one with the `DispatcherQueue`, `comp::host`) when the popover opens, with the
//! `HMONITOR`s of its displays ([`monitors_of`]) and the `notify` that posts `WM_APP_DISPLAY`. Drop the returned [`Watch`]
//! when the popover closes: the handlers are removed and the objects released. Nothing runs in between but the event
//! itself, which the dispatcher queue delivers on the UI thread; the handler only calls `notify`.
//!
//! The event also fires for an SDR white level or laptop brightness change: the caller reads its state again and draws
//! nothing when nothing differs. [`Watch::is_empty`] says that no monitor could be subscribed (a build before 22621, or
//! `get_for_monitor` refused): the caller then re-reads on `WM_DISPLAYCHANGE`.

use std::ffi::c_void;
use std::ptr::null_mut;

use windows::{
    core::{factory, Interface, Result, GUID, HRESULT},
    Foundation::TypedEventHandler,
    Graphics::Display::DisplayInformation,
    Win32::{Foundation::HWND, Graphics::Gdi::HMONITOR},
};

use super::{Display, Notify};

/// `IDisplayInformationStaticsInterop` (`windows.graphics.display.interop.h`), the activation factory of
/// `DisplayInformation` seen through its Win32 interop interface (Windows 11 22621 and later). The `windows` crate has
/// no definition of it, and `interface` cannot name `IInspectable` as a parent: the three `IInspectable` methods are
/// declared here as the first slots of the table, which is the same layout.
#[windows::core::interface("7449121C-382B-4705-8DA7-A795BA482013")]
unsafe trait IDisplayInformationStaticsInterop: windows::core::IUnknown {
    unsafe fn get_iids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    unsafe fn get_runtime_class_name(&self, name: *mut *mut c_void) -> HRESULT;
    unsafe fn get_trust_level(&self, level: *mut i32) -> HRESULT;
    unsafe fn get_for_window(
        &self,
        window: HWND,
        iid: *const GUID,
        result: *mut *mut c_void,
    ) -> HRESULT;
    unsafe fn get_for_monitor(
        &self,
        monitor: HMONITOR,
        iid: *const GUID,
        result: *mut *mut c_void,
    ) -> HRESULT;
}

/// The `HMONITOR`s to watch for these displays: each distinct one once, none for a source without a monitor. Pure.
pub fn monitors_of(displays: &[Display]) -> Vec<isize> {
    let mut seen: Vec<isize> = Vec::with_capacity(displays.len());
    for d in displays.iter().filter(|d| d.monitor != 0) {
        if !seen.contains(&d.monitor) {
            seen.push(d.monitor);
        }
    }
    seen
}

/// One subscribed monitor: the object and the token of its handler.
struct Subscription {
    info: DisplayInformation,
    token: i64,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        // A monitor that left makes this fail; the object is released either way.
        let _ = self.info.RemoveAdvancedColorInfoChanged(self.token);
    }
}

/// The live subscriptions. Dropping it removes every handler. Not `Send`: the objects belong to the UI thread's queue.
pub struct Watch {
    subscriptions: Vec<Subscription>,
}

impl Watch {
    /// No monitor is subscribed.
    pub fn is_empty(&self) -> bool {
        self.subscriptions.is_empty()
    }

    /// How many monitors are subscribed.
    pub fn len(&self) -> usize {
        self.subscriptions.len()
    }
}

fn subscribe(monitor: isize, notify: &Notify) -> Result<Subscription> {
    let interop = factory::<DisplayInformation, IDisplayInformationStaticsInterop>()?;
    let mut raw: *mut c_void = null_mut();
    // SAFETY: a plain call with a monitor handle by value (a stale one makes it fail) and a live out pointer; on success
    // `raw` is a new reference to the object, whose ownership `from_raw` takes.
    let info = unsafe {
        interop
            .get_for_monitor(
                HMONITOR(monitor as *mut _),
                &DisplayInformation::IID,
                &mut raw,
            )
            .ok()?;
        DisplayInformation::from_raw(raw)
    };
    let notify = notify.clone();
    let token = info.AdvancedColorInfoChanged(&TypedEventHandler::new(move |_, _| {
        notify();
        Ok(())
    }))?;
    Ok(Subscription { info, token })
}

/// Subscribes `AdvancedColorInfoChanged` on each of `monitors` (`HMONITOR`s as integers, see [`monitors_of`]). A monitor
/// that cannot be subscribed is logged once per call and left out: the result may hold fewer than asked, or none.
/// `notify` is called from the UI thread's dispatcher queue: keep it short (a posted message). Call on the UI thread.
pub fn watch(monitors: &[isize], notify: &Notify) -> Watch {
    // The cached agile factory must not outlive its apartment (see `apartment`).
    crate::apartment::keep_mta_alive();
    let mut subscriptions = Vec::with_capacity(monitors.len());
    for &monitor in monitors {
        match subscribe(monitor, notify) {
            Ok(s) => subscriptions.push(s),
            Err(e) => log::debug!("display: no colour events for monitor {monitor:#x}: {e}"),
        }
    }
    Watch { subscriptions }
}

#[cfg(test)]
mod tests;
