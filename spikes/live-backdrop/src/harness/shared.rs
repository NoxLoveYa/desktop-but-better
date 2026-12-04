//! State shared between the UI thread (`app`) and the test driver thread (`selftest`).
//! Everything is an atomic or behind a short lock: the driver never touches the glass, the
//! source or the event loop directly.

use std::sync::{
    atomic::{AtomicBool, AtomicI32, AtomicU64, AtomicU8, Ordering},
    Arc, Mutex, MutexGuard,
};

use super::glass::GlassMode;
use crate::sources::CpuFrame;

/// Events sent to the winit loop from other threads.
#[derive(Clone, Copy, Debug)]
pub enum UserEvent {
    /// The source has a frame waiting.
    SourceWake,
    /// A fullscreen app started or stopped covering the bar's monitor (`at`: `win::qpc_100ns` when the
    /// WinEvent thread decided).
    Fullscreen { on: bool, at: i64 },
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

/// One switch between live mode and option B, with its timestamps (`win::qpc_100ns` units).
#[derive(Clone, Copy, Debug)]
pub struct FsTransition {
    /// True: entered option B (a fullscreen app appeared).
    pub entering: bool,
    /// When the WinEvent thread decided.
    pub decided_at: i64,
    /// Entering: the capture is stopped and the thumbnails are gone. Leaving: the first live
    /// frame was drawn.
    pub done_at: Option<i64>,
    /// `SourceCounters::os_frames` when the transition completed (entering) or began (leaving):
    /// the difference over a fullscreen period is the number of mirror frames it saw.
    pub os_frames: u64,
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
    pub last_frame: Mutex<Option<CpuFrame>>,
    /// Sequence number of the newest source frame the glass took.
    pub last_taken_seq: AtomicU64,
    /// The bar is in option B (a fullscreen app covers its monitor).
    pub option_b: AtomicBool,
    /// Every switch so far, in order.
    pub transitions: Mutex<Vec<FsTransition>>,
    /// Record the `win::qpc_100ns` time of every present (the 60 fps cap test).
    pub log_presents: AtomicBool,
    pub presents: Mutex<Vec<i64>>,
    /// UI thread CPU: TSC cycles spent drawing, and the draws counted (CPU per frame).
    pub draw_cycles: AtomicU64,
    pub draws: AtomicU64,
    /// The part of a draw that takes the source frame and makes it the backdrop (the CPU upload, or
    /// the GPU copy and its fences), and how many frames were taken.
    pub take_cycles: AtomicU64,
    pub takes: AtomicU64,
    /// Ask the next draw to read the backdrop texture back into `backdrop_copy` (fidelity test of
    /// the GPU path).
    pub readback: AtomicBool,
    pub backdrop_copy: Mutex<Option<Vec<u8>>>,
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

/// `.text()?` turns an error of the library into the `String` errors the harness passes around.
pub trait ErrText<T> {
    fn text(self) -> Result<T, String>;
}

impl<T, E: std::fmt::Display> ErrText<T> for Result<T, E> {
    fn text(self) -> Result<T, String> {
        self.map_err(|e| e.to_string())
    }
}
