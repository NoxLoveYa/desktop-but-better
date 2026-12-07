//! The process's multithreaded apartment, kept alive for the whole run.
//!
//! The `windows` crate caches agile activation factories (`GraphicsCaptureSession`, the media and network classes) in
//! statics, and asks for the multithreaded apartment only when the first load fails with `CO_E_NOTINITIALIZED`. Our worker
//! threads join and leave their own apartment (the audio, network, media and tab-title workers uninitialise when their
//! items turn off, the wallpaper workers are one thread per request): when the last of them leaves, the apartment ends and
//! a cached factory is dead, and the next call through it is an access violation. One usage count that is never given
//! back keeps the apartment, so no cached factory outlives it.

use std::sync::OnceLock;

use windows::Win32::System::Com::CoIncrementMTAUsage;

/// Keeps the multithreaded apartment alive until the process ends. Cheap and safe to call again: the first call counts,
/// the result is logged once. A failure is a warning, not fatal (the workers still make their own apartment).
pub fn keep_mta_alive() {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(|| {
        // SAFETY: a plain call; the cookie is never given back, so the apartment stays.
        match unsafe { CoIncrementMTAUsage() } {
            Ok(_cookie) => log::info!("multithreaded apartment kept alive"),
            Err(e) => log::warn!("multithreaded apartment not kept alive: {e}"),
        }
    });
}
