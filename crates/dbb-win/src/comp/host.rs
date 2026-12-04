//! The per-thread composition host: a dispatcher queue and the `Compositor` made on it.

use windows::{
    System::DispatcherQueueController,
    Win32::System::WinRT::{
        CreateDispatcherQueueController, DispatcherQueueOptions, RoInitialize, DQTAT_COM_NONE,
        DQTYPE_THREAD_CURRENT, RO_INIT_SINGLETHREADED,
    },
    UI::Composition::Compositor,
};

use super::error::CompError;

/// A `Compositor` and the dispatcher queue it needs, on the thread that made them (the UI thread
/// that owns the windows). One per process; keep it alive as long as any [`GlassTarget`] made
/// from it.
///
/// `new` does what S1a found necessary, in this order: `RoInitialize` (single-threaded), the
/// dispatcher queue controller (`DQTYPE_THREAD_CURRENT`), then the compositor. Windows.UI.Composition
/// has no `Commit`; [`commit`](Self::commit) asks it to send what is pending now.
///
/// [`GlassTarget`]: super::GlassTarget
pub struct CompHost {
    _queue: DispatcherQueueController,
    compositor: Compositor,
}

impl CompHost {
    /// Sets up WinRT, the dispatcher queue and the compositor for the calling thread. Fails when
    /// the thread already has a dispatcher queue of another kind.
    pub fn new() -> Result<Self, CompError> {
        // SAFETY: plain call. `S_FALSE` (already initialised) and `RPC_E_CHANGED_MODE` (the thread is
        // in another apartment) both leave WinRT usable, so the result is not an error here.
        let _ = unsafe { RoInitialize(RO_INIT_SINGLETHREADED) };
        // SAFETY: plain call with a fully initialised options struct.
        let queue = unsafe {
            CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            })
        }
        .map_err(CompError::at("CreateDispatcherQueueController"))?;
        let compositor = Compositor::new().map_err(CompError::at("Compositor::new"))?;
        Ok(Self {
            _queue: queue,
            compositor,
        })
    }

    /// The compositor, for callers that build their own visuals next to the glass.
    pub fn compositor(&self) -> &Compositor {
        &self.compositor
    }

    /// Sends the pending changes to the compositor now instead of at the end of the dispatcher
    /// turn (the returned action is dropped). The frame tick calls it right after it set the
    /// sprites and presented the overlay, so both land in the same DWM frame.
    pub fn commit(&self) -> Result<(), CompError> {
        self.compositor
            .RequestCommitAsync()
            .map(|_| ())
            .map_err(CompError::at("RequestCommitAsync"))
    }
}
