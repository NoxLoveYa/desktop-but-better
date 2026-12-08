//! Pending updates (start-launcher.md §7.1): the Windows Update Agent's `ISystemInformation::RebootRequired`, "a system
//! restart is required to complete the installation or uninstallation of one or more updates". Documented API only,
//! no registry key and no Update Orchestrator call.

use windows::Win32::{
    Foundation::RPC_E_CHANGED_MODE,
    System::{
        Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_MULTITHREADED,
        },
        UpdateAgent::{ISystemInformation, SystemInformation},
    },
};

/// Whether Windows says a restart is needed to finish installing updates. **Blocking** (COM, and the Windows Update
/// service answers): call it on a short-lived worker, never on the UI thread. The calling thread joins the
/// multithreaded apartment for the call and leaves it after; a thread that already is in a single-threaded apartment
/// keeps it. Any failure (service disabled, access denied, any `HRESULT`) is an `Err` text; the caller counts it as
/// "not pending".
///
/// There is **no timeout**: a stuck Windows Update service parks the call, and its thread with it. The caller keeps at
/// most one call in flight: it does not start another while one has not returned.
pub fn reboot_required() -> Result<bool, String> {
    // SAFETY: a plain call. `S_OK` and `S_FALSE` both add one apartment count that `CoUninitialize` gives back once;
    // `RPC_E_CHANGED_MODE` means the thread already has an apartment, which we leave alone.
    let joined = match unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) } {
        hr if hr.is_ok() => true,
        hr if hr == RPC_E_CHANGED_MODE => false,
        hr => return Err(format!("CoInitializeEx failed: {hr:?}")),
    };
    let result = ask();
    if joined {
        // SAFETY: balances the successful `CoInitializeEx` above; every COM object of `ask` is dropped by now.
        unsafe { CoUninitialize() };
    }
    result
}

fn ask() -> Result<bool, String> {
    // SAFETY: a plain creation of the in-process Windows Update Agent object (`wuapi.dll`).
    let info: ISystemInformation =
        unsafe { CoCreateInstance(&SystemInformation, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| format!("Windows Update Agent object not created: {e}"))?;
    // SAFETY: a plain property read on a live interface.
    unsafe { info.RebootRequired() }
        .map(|flag| flag.as_bool())
        .map_err(|e| format!("RebootRequired failed: {e}"))
}

#[cfg(test)]
mod tests;
