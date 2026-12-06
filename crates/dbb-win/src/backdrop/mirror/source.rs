//! `BackdropSource` for [`ThumbnailMirror`], and its `Drop`.

use std::sync::{atomic::Ordering, Arc};

use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE,
};

use super::{
    is_resize, start::finish_stop_in_background, ThumbnailMirror, PARKED_SIZE, STOP_UI_WAIT,
};
use crate::backdrop::{
    error::Result,
    fidelity::hwnd as hwnd_of,
    frame::BackdropFrame,
    geometry::Region,
    mirror_window::position,
    source::{BackdropSource, SourceContext, SourceCounters},
    tracker::Command,
};

impl BackdropSource for ThumbnailMirror {
    fn name(&self) -> &'static str {
        "mirror-thumbs"
    }

    fn start(&mut self, ctx: &SourceContext, region: Region) -> Result<()> {
        self.start_async(ctx, region)?;
        let finished = self.wait_start();
        if finished.is_err() {
            self.stop();
        }
        finished
    }

    fn region(&self) -> Region {
        self.region
    }

    /// Moves (and resizes) the mirror window and tells the tracker, which lays the thumbnails out
    /// for the new region. Nothing here waits for the tracker or for DWM.
    ///
    /// * **Same size (a move)**: the capture session and the ring stay (the capture is of the
    ///   mirror window, so its content follows the window). Frames carry the region
    ///   they were captured for: frames captured before the thumbnails were laid out keep the old
    ///   region (the owner drops them as stale), later ones get the new one (the tracker's `laid_out`).
    /// * **New size**: a new capture session (the GPU ring's textures and the frame pool's buffers have the size of
    ///   the region), started by a job that waits for the tracker and one `DwmFlush`, on a window that has the new
    ///   size by then. The next frame has the new region. While suspended nothing is made: `resume` does.
    fn set_region(&mut self, region: Region) -> Result<()> {
        if region == self.region {
            return Ok(());
        }
        let resized = is_resize(self.region, region);
        self.region = region;
        let Some(hwnd) = self.hwnd else {
            return Ok(());
        };
        let (x, y) = position(region, self.hide);
        // The size of the window is set when a session is made for it (`ensure_job`) or, for a parked one, when it
        // is resumed (`settle_parked_feed`).
        // SAFETY: plain call with window handles by value.
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                Some(hwnd_of(self.glass)),
                x,
                y,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE,
            )
        };
        if let Some(shared) = self.shared.as_ref() {
            *shared.region.lock().unwrap_or_else(|p| p.into_inner()) = region;
        }
        self.post(Command::Region);
        if resized {
            // The session has the old size (a running job made one for it too: `adopt_feed` sees that). Its device
            // and ring go to the next one.
            self.end_feed_keeping_device();
            self.ensure_job();
        }
        Ok(())
    }

    fn take(&mut self) -> Option<BackdropFrame> {
        self.feed.as_mut()?.take()
    }

    fn recycle(&mut self, bgra: Vec<u8>) {
        if let Some(feed) = self.feed.as_mut() {
            feed.recycle(bgra);
        }
    }

    fn frame_dropped(&mut self) {
        if let Some(feed) = self.feed.as_ref() {
            feed.forget_published();
        }
    }

    fn suspend(&mut self) {
        // The feed first (no frame is handled from here on), then the thumbnails: with nothing registered DWM has nothing
        // to update for the mirror, and a window of one pixel is composed to nothing, so no frame comes and nobody wakes.
        // The session stays. The tracker is not waited for: its commands run in the order they were posted, the hooks
        // go after its `Pause`. A feed that a job holds is parked when the job is adopted.
        if !self.want_feed {
            return;
        }
        self.want_feed = false;
        if let Some(feed) = self.feed.as_mut() {
            feed.pause();
            self.set_window_size(PARKED_SIZE);
        }
        self.post(Command::Pause);
        self.hooks(false);
    }

    /// Hooks on, posts `Resume` and has a worker wait for the thumbnails (a new session, if there is none): the UI
    /// thread waits for nothing. The first frame arrives through the wake-up, once the window has taken its size back.
    fn resume(&mut self) -> Result<()> {
        if self.want_feed {
            return Ok(());
        }
        self.want_feed = true;
        // The hooks are the hub's to put in again and that is not in order with the `Resume` (the tracker may seed its
        // window list before they are in): once they are, the hub has the tracker list the windows again.
        self.hooks(true);
        self.post(Command::Resume);
        self.ensure_job();
        Ok(())
    }

    fn counters(&self) -> Arc<SourceCounters> {
        self.counters.clone()
    }

    fn glass_raised(&mut self) {
        self.stack_under_glass();
        if let Some(t) = self.tracking.as_ref() {
            // Which windows are below the mirror may have changed.
            t.watcher.post(Command::Rebuild.code());
        }
    }

    fn stop(&mut self) {
        self.want_feed = false;
        if let Some(job) = self.job.take() {
            // The worker is not waited for (it would block the UI thread for the rest of a start): it sees the flag,
            // drops what it made on its own thread and finds nobody listening.
            job.cancelled.store(true, Ordering::Release);
        }
        self.stop_feed();
        if let Some(mut t) = self.tracking.take() {
            // A tracker that does not end at once (its handler is busy, its queue full) is not waited for here: the
            // UI thread gives it a moment and a thread of its own finishes the stop.
            if !t.watcher.stop_within(STOP_UI_WAIT) {
                finish_stop_in_background(t.watcher);
            }
        }
        if let Some(hwnd) = self.hwnd.take() {
            // SAFETY: the window was created by this source, on this thread.
            let _ = unsafe { DestroyWindow(hwnd) };
        }
    }
}

impl Drop for ThumbnailMirror {
    fn drop(&mut self) {
        self.stop();
    }
}
