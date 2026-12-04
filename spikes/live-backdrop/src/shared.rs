//! State shared between the UI thread (`app`) and the test driver thread (`selftest`).
//! Everything is an atomic or behind a short lock: the driver never touches the glass, the
//! source or the event loop directly.

use std::sync::{
    atomic::{AtomicBool, AtomicI32, AtomicU64, AtomicU8, Ordering},
    Arc, Mutex, MutexGuard,
};

use crate::{glass::GlassMode, source::BackdropFrame};

/// Events sent to the winit loop from other threads.
#[derive(Clone, Copy, Debug)]
pub enum UserEvent {
    /// The source has a frame waiting.
    SourceWake,
    /// Draw again (the glass mode changed).
    Redraw,
    /// Put the glass (and its input window, and the source's mirror) back on top: a test
    /// stands in for the shell re-raising the bar after a popup of another program opened.
    RaiseGlass,
    /// End the run (Ctrl+C, end of a test, `--run-secs`).
    Quit,
}

/// What the purity check (A6) saw in the source's frames.
#[derive(Debug, Default)]
pub struct Purity {
    /// Magenta pixels in the first frame, taken before the glass was ever shown.
    pub baseline: Option<u64>,
    pub frames: u64,
    /// Frames with more magenta than the baseline.
    pub frames_over: u64,
    pub max_extra: u64,
    /// `(sequence, capture time, magenta pixels)` of every frame, for the CSV.
    pub log: Vec<(u64, i64, u64)>,
}

#[derive(Default)]
pub struct Shared {
    /// Times the event loop woke up (any event, including the ones that draw nothing).
    pub wakeups: AtomicU64,
    /// Frames the glass presented.
    pub glass_frames: AtomicU64,
    /// Frames taken from the source and uploaded.
    pub source_frames: AtomicU64,
    /// A `SourceWake` event is queued and not yet handled (wake-ups are coalesced).
    pub wake_pending: AtomicBool,
    mode: AtomicU8,
    /// Count magenta pixels in every source frame (purity test only: it costs a pass over
    /// the frame).
    pub count_magenta: AtomicBool,
    pub purity: Mutex<Purity>,
    /// Keep a copy of the newest frame for the fidelity test.
    pub keep_last: AtomicBool,
    pub last_frame: Mutex<Option<BackdropFrame>>,
    /// 0 = success.
    pub exit_code: AtomicI32,
}

impl Shared {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn mode(&self) -> GlassMode {
        GlassMode::from_u8(self.mode.load(Ordering::SeqCst))
    }

    pub fn set_mode(&self, mode: GlassMode) {
        self.mode.store(mode.to_u8(), Ordering::SeqCst);
    }

    pub fn fail(&self) {
        self.exit_code.store(1, Ordering::SeqCst);
    }
}

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}
