//! The interface between a glass window and a live backdrop source.
//!
//! A source delivers the pixels behind the glass: the [`Region`] of the virtual desktop (glass +
//! draw margin + blur reach), as BGRA. The glass owner creates, starts, polls and stops the source
//! on its UI thread (the thread of the glass window). A source may run its own threads and wakes
//! the UI thread through [`Wake`] when a frame is waiting in [`BackdropSource::take`].
//!
//! Rules every source follows:
//!
//! * No display affinity on any window it creates.
//! * Event-driven: no frame without a reason, no polling loop.
//! * The frame never contains our own glass.

use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc,
};

use super::{
    error::Result,
    frame::BackdropFrame,
    geometry::Region,
    options::MirrorOptions,
    share::GpuHandles,
    tap::FrameTap,
};
use crate::monitor::MonitorInfo;

/// How the mirror hides its own window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HideMode {
    /// `DWMWA_CLOAK`: still composed by DWM, not shown. The default.
    #[default]
    Cloak,
    /// Uncloaked, directly under the glass, click-through.
    Under,
    /// Moved off every monitor.
    Offscreen,
}

/// Wakes the glass's UI thread: "a frame is waiting in `take`". Cheap, callable from any thread;
/// the owner coalesces the calls.
#[derive(Clone)]
pub struct Wake(Arc<dyn Fn() + Send + Sync>);

impl Wake {
    /// A wake-up that calls `f`.
    pub fn new(f: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }

    /// Wakes the UI thread.
    pub fn call(&self) {
        (self.0)();
    }
}

/// What the glass owner gives a source at [`BackdropSource::start`].
pub struct SourceContext {
    /// The monitor the glass is on.
    pub monitor: MonitorInfo,
    /// The glass window (`HWND` as an integer): the mirror stacks itself directly under it.
    pub glass_hwnd: isize,
    /// Windows of ours that are never part of the backdrop (the glass and its input window); the
    /// mirror adds itself.
    pub own_windows: Vec<isize>,
    /// How the mirror hides its window.
    pub hide: HideMode,
    /// Called from any thread when a frame is waiting.
    pub wake: Wake,
    /// The glass's wgpu device when the GPU path is on: a source that can deliver GPU frames does.
    /// `None` means CPU frames.
    pub gpu: Option<GpuHandles>,
    /// Shadows, occlusion, window filter and window animations.
    pub options: MirrorOptions,
    /// A look at every captured frame, for tests; `None` in the product.
    pub tap: Option<Arc<dyn FrameTap>>,
}

/// Counters a source updates from any thread.
#[derive(Debug, Default)]
pub struct SourceCounters {
    /// Frames the OS delivered to the source (before any filtering).
    pub os_frames: AtomicU64,
    /// Frames the source made available through `take` (new content).
    pub published: AtomicU64,
    /// Frames the OS delivered that were closed unread because the handler was still busy with an
    /// older one (a source slower than the compositor drops frames here).
    pub skipped: AtomicU64,
    /// Frames the OS reported with no dirty rectangle: not read.
    pub clean: AtomicU64,
    /// Frames that reported dirty rectangles but whose reduced pixels equal the frame published last
    /// ([`ChangeGate`](super::gate::ChangeGate)): not published, counted in `clean` too.
    pub unchanged: AtomicU64,
    /// Frames dropped without a pixel check because one said "same pixels" less than `MirrorOptions::pixel_recheck`
    /// ago ([`skips_probe`](super::gate::skips_probe)): counted in `clean` too, not in `unchanged`. (`skipped` is
    /// something else: frames the OS closed unread.)
    pub recheck_skipped: AtomicU64,
    /// Frames whose texture was not the size of the region.
    pub size_mismatch: AtomicU64,
    /// Frames that reached the handler of a parked session (a mirror suspended for a fullscreen app): ignored. It must
    /// not grow while the mirror stays suspended.
    pub parked_frames: AtomicU64,
    /// The capture item closed (the secure desktop, a UAC prompt, the mirror window gone): the session delivers
    /// nothing more. The glass owner shows option B and tries again on its next trigger.
    pub closed: AtomicBool,
}

impl SourceCounters {
    /// Frames the OS delivered.
    pub fn os_frames(&self) -> u64 {
        self.os_frames.load(Ordering::Relaxed)
    }

    /// Frames that reached a parked session and were ignored.
    pub fn parked_frames(&self) -> u64 {
        self.parked_frames.load(Ordering::Relaxed)
    }

    /// Frames published.
    pub fn published(&self) -> u64 {
        self.published.load(Ordering::Relaxed)
    }

    /// Frames dropped because their pixels equal the last published frame.
    pub fn unchanged(&self) -> u64 {
        self.unchanged.load(Ordering::Relaxed)
    }

    /// Frames dropped without a pixel check inside the recheck interval.
    pub fn recheck_skipped(&self) -> u64 {
        self.recheck_skipped.load(Ordering::Relaxed)
    }

    /// True once the capture item closed; cleared by [`reset_closed`](Self::reset_closed) when a new session starts.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    /// A new session starts: forget the closure of the one before.
    pub fn reset_closed(&self) {
        self.closed.store(false, Ordering::Release);
    }
}

/// A source of the pixels behind the glass.
pub trait BackdropSource {
    /// A short name for logs.
    fn name(&self) -> &'static str;

    /// Starts delivering `region`. Called once, with the glass still hidden. The source calls
    /// `ctx.wake` when the first frame is ready.
    fn start(&mut self, ctx: &SourceContext, region: Region) -> Result<()>;

    /// The rectangle the source delivers now.
    fn region(&self) -> Region;

    /// The glass moved or resized: deliver this region from now on. The next frame has the new
    /// region.
    fn set_region(&mut self, region: Region) -> Result<()>;

    /// The newest frame not yet taken, if any. Never blocks.
    fn take(&mut self) -> Option<BackdropFrame>;

    /// Gives a CPU frame's buffer back so the next one does not allocate.
    fn recycle(&mut self, _bgra: Vec<u8>) {}

    /// The owner dropped a frame it took (another region than the current one, or the upload failed): what the
    /// glass shows is not what the source last published. A source that compares frames with the last published
    /// one (the pixel gate) forgets that one, so the next frame is published whatever it looks like.
    fn frame_dropped(&mut self) {}

    /// The counters the source updates.
    fn counters(&self) -> Arc<SourceCounters>;

    /// The owner re-raised the glass (z-order): a mirror puts itself right under it.
    fn glass_raised(&mut self) {}

    /// Option B (a fullscreen app covers the glass's monitor): stop capturing and drop every
    /// per-window resource that costs DWM or the CPU something. No frame is delivered until
    /// [`resume`](Self::resume); the last one taken stays on the glass.
    fn suspend(&mut self) {}

    /// Leaves option B: capture again; the next frame is a live one.
    fn resume(&mut self) -> Result<()> {
        Ok(())
    }

    /// Stops delivery and destroys the source's windows and sessions. Also called on drop paths,
    /// so it must be safe to call twice.
    fn stop(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_is_callable_from_clones() {
        let n = Arc::new(AtomicU64::new(0));
        let n2 = n.clone();
        let wake = Wake::new(move || {
            n2.fetch_add(1, Ordering::SeqCst);
        });
        let w2 = wake.clone();
        wake.call();
        w2.call();
        assert_eq!(n.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn counters_start_at_zero_and_read_back() {
        let c = SourceCounters::default();
        assert_eq!((c.os_frames(), c.published()), (0, 0));
        c.os_frames.fetch_add(3, Ordering::Relaxed);
        c.published.fetch_add(2, Ordering::Relaxed);
        assert_eq!((c.os_frames(), c.published()), (3, 2));
    }

    #[test]
    fn a_closed_capture_is_remembered_until_the_next_session() {
        let c = SourceCounters::default();
        assert!(!c.is_closed());
        c.closed.store(true, Ordering::Release);
        assert!(c.is_closed());
        c.reset_closed();
        assert!(!c.is_closed());
    }

    #[test]
    fn the_default_hide_mode_is_cloak() {
        assert_eq!(HideMode::default(), HideMode::Cloak);
    }
}
