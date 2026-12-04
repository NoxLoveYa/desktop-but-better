//! Live backdrop (opt-in): a running capture session that republishes the rect when the
//! desktop under the bubble changes.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use windows::{
    core::IInspectable,
    Foundation::TypedEventHandler,
    Graphics::{
        Capture::{
            Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureDirtyRegionMode,
            GraphicsCaptureSession,
        },
        DirectX::DirectXPixelFormat,
        SizeInt32,
    },
    Win32::Graphics::Direct3D11::{ID3D11Texture2D, D3D11_TEXTURE2D_DESC},
};

use super::{capture_item, frame_texture, lock, reader::Reader, D3d, Region, POOL_BUFFERS};
use dbb_win::{clock::qpc_100ns, monitor::MonitorInfo};

/// One captured rectangle, BGRA8, tightly packed.
pub struct Captured {
    pub bgra: Vec<u8>,
    pub region: Region,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct CaptureStats {
    /// Frames delivered by the OS.
    pub frames_seen: u64,
    /// Frames whose dirty regions touched the rect and were copied.
    pub frames_copied: u64,
    /// Rect re-reads from the held frame after a move or resize.
    pub rereads: u64,
    /// Rects that really differed from the previous one and were handed to the app. The
    /// bubble's own redraws show up in the dirty regions even though it is excluded from
    /// capture; comparing the pixels breaks that feedback loop.
    pub published: u64,
    pub last_copy: Duration,
    pub avg_copy: Duration,
    pub max_copy: Duration,
    pub last_age: Duration,
}

#[derive(Clone, Debug)]
pub struct CaptureInfo {
    pub monitor: MonitorInfo,
    /// Whether `IsBorderRequired = false` was accepted.
    pub border_hidden: bool,
    pub cursor_hidden: bool,
    /// Whether dirty-region reporting is on (frames away from the bubble are skipped).
    pub dirty_regions: bool,
}

struct Shared {
    slot: Mutex<Option<Captured>>,
    pending: AtomicBool,
    spare: Mutex<Vec<u8>>,
    stats: Mutex<CaptureStats>,
    on_ready: Box<dyn Fn() + Send + Sync>,
}

struct Held {
    frame: Direct3D11CaptureFrame,
    texture: ID3D11Texture2D,
    size: (u32, u32),
    /// `SystemRelativeTime` of the frame, 100 ns units.
    time: i64,
}

struct Inner {
    d3d: D3d,
    reader: Reader,
    held: Option<Held>,
    region: Region,
    paused: bool,
    dirty_supported: bool,
    pool_size: (i32, i32),
    /// The last rect that was published, to skip identical ones.
    last: Vec<u8>,
    last_region: Option<Region>,
}

/// The D3D11 objects are only touched under the `Mutex`, and the device is created
/// multithread-safe (no `SINGLETHREADED` flag), so moving them between threads is sound.
struct InnerCell(Mutex<Inner>);
unsafe impl Send for InnerCell {}
unsafe impl Sync for InnerCell {}

pub struct Capture {
    shared: Arc<Shared>,
    inner: Arc<InnerCell>,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    token: i64,
    pub info: CaptureInfo,
}

impl Capture {
    /// Starts capturing `monitor`. `on_ready` is called (from a pool thread) whenever a new
    /// rect is waiting in `take`; it must be cheap and not block.
    pub fn start(
        monitor: MonitorInfo,
        region: Region,
        paused: bool,
        on_ready: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let err = |what: &'static str| move |e: windows::core::Error| format!("{what}: {e}");
        let d3d = D3d::new()?;
        let item = capture_item(monitor)?;
        let size = item.Size().map_err(err("item size"))?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &d3d.winrt,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            POOL_BUFFERS,
            size,
        )
        .map_err(err("CreateFreeThreaded"))?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(err("CreateCaptureSession"))?;

        let cursor_hidden = session.SetIsCursorCaptureEnabled(false).is_ok();
        // Windows 11: no yellow border. May be refused for unpackaged apps; not fatal.
        let border_hidden = session.SetIsBorderRequired(false).is_ok();
        let dirty_regions = session
            .SetDirtyRegionMode(GraphicsCaptureDirtyRegionMode::ReportOnly)
            .is_ok();

        let shared = Arc::new(Shared {
            slot: Mutex::new(None),
            pending: AtomicBool::new(false),
            spare: Mutex::new(Vec::new()),
            stats: Mutex::new(CaptureStats::default()),
            on_ready: Box::new(on_ready),
        });
        let inner = Arc::new(InnerCell(Mutex::new(Inner {
            d3d,
            reader: Reader::default(),
            held: None,
            region,
            paused,
            dirty_supported: dirty_regions,
            pool_size: (size.Width, size.Height),
            last: Vec::new(),
            last_region: None,
        })));

        let (handler_shared, handler_inner) = (shared.clone(), inner.clone());
        let token = pool
            .FrameArrived(
                &TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(
                    move |pool, _| {
                        if let Some(pool) = pool.as_ref() {
                            let mut inner = lock(&handler_inner.0);
                            // Errors here (lost device, monitor change) are not actionable on a
                            // pool thread; the next frame tries again.
                            let _ = inner.on_frame(pool, &handler_shared);
                        }
                        Ok(())
                    },
                ),
            )
            .map_err(err("FrameArrived"))?;
        session.StartCapture().map_err(err("StartCapture"))?;

        Ok(Self {
            shared,
            inner,
            pool,
            session,
            token,
            info: CaptureInfo {
                monitor,
                border_hidden,
                cursor_hidden,
                dirty_regions,
            },
        })
    }

    /// Moves the rect. Re-reads it from the held frame right away (no new OS frame needed).
    pub fn set_region(&self, region: Region) {
        let mut inner = lock(&self.inner.0);
        if inner.region != region {
            inner.region = region;
            inner.reread(&self.shared);
        }
    }

    /// Freeze or release the backdrop: while paused, new OS frames are dropped and the held
    /// frame stays, so the rect keeps showing the frozen desktop wherever the bubble goes.
    pub fn set_paused(&self, paused: bool) {
        lock(&self.inner.0).paused = paused;
    }

    /// The newest unread rect, if any.
    pub fn take(&self) -> Option<Captured> {
        self.shared.pending.store(false, Ordering::Release);
        lock(&self.shared.slot).take()
    }

    /// Gives a rect's buffer back so the next copy does not allocate.
    pub fn recycle(&self, buffer: Vec<u8>) {
        *lock(&self.shared.spare) = buffer;
    }

    pub fn stats(&self) -> CaptureStats {
        *lock(&self.shared.stats)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // Stop delivery first, then release the held frame back to the pool.
        let _ = self.pool.RemoveFrameArrived(self.token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
        let mut inner = lock(&self.inner.0);
        if let Some(held) = inner.held.take() {
            let _ = held.frame.Close();
        }
    }
}

impl Inner {
    fn on_frame(
        &mut self,
        pool: &Direct3D11CaptureFramePool,
        shared: &Shared,
    ) -> windows::core::Result<()> {
        // Several frames may be queued: only the newest one matters.
        let mut newest: Option<Direct3D11CaptureFrame> = None;
        while let Ok(frame) = pool.TryGetNextFrame() {
            if let Some(older) = newest.replace(frame) {
                let _ = older.Close();
            }
        }
        let Some(frame) = newest else {
            return Ok(());
        };
        lock(&shared.stats).frames_seen += 1;
        if self.paused {
            let _ = frame.Close();
            return Ok(());
        }

        let started = Instant::now();
        let content = frame.ContentSize()?;
        if (content.Width, content.Height) != self.pool_size && content.Width > 0 {
            // The monitor changed resolution: the pool has to follow.
            self.pool_size = (content.Width, content.Height);
            pool.Recreate(
                &self.d3d.winrt,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                POOL_BUFFERS,
                SizeInt32 {
                    Width: content.Width,
                    Height: content.Height,
                },
            )?;
        }

        let texture = frame_texture(&frame)?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut desc) };
        let touches = !self.dirty_supported || self.held.is_none() || self.dirty_touches(&frame);
        let time = frame.SystemRelativeTime()?.Duration;

        let held = Held {
            frame,
            texture,
            size: (desc.Width, desc.Height),
            time,
        };
        if let Some(old) = self.held.replace(held) {
            let _ = old.frame.Close();
        }
        if touches {
            lock(&shared.stats).frames_copied += 1;
            self.copy_and_publish(shared, started);
        }
        Ok(())
    }

    /// True when a dirty region of `frame` overlaps the rect (or the report is unusable).
    fn dirty_touches(&self, frame: &Direct3D11CaptureFrame) -> bool {
        let Ok(regions) = frame.DirtyRegions() else {
            return true;
        };
        let Ok(count) = regions.Size() else {
            return true;
        };
        let r = self.region;
        for i in 0..count {
            let Ok(d) = regions.GetAt(i) else {
                return true;
            };
            let overlaps = d.X < r.x + r.w as i32
                && d.X + d.Width > r.x
                && d.Y < r.y + r.h as i32
                && d.Y + d.Height > r.y;
            if overlaps {
                return true;
            }
        }
        // No region touches the rect. An empty list is not trusted: copy to be safe.
        count == 0
    }

    fn reread(&mut self, shared: &Shared) {
        if self.held.is_some() {
            lock(&shared.stats).rereads += 1;
            self.copy_and_publish(shared, Instant::now());
        }
    }

    /// Reads the rect from the held frame and publishes it.
    fn copy_and_publish(&mut self, shared: &Shared, started: Instant) {
        let Some(held) = &self.held else {
            return;
        };
        let spare = std::mem::take(&mut *lock(&shared.spare));
        let Some(out) = self
            .reader
            .read(&self.d3d, &held.texture, held.size, self.region, spare)
        else {
            return;
        };

        // Same pixels as the last published rect (a dirty region caused by our own bubble,
        // for instance): nothing to tell the app, and no redraw to feed the loop.
        if self.last_region == Some(self.region) && self.last == out {
            *lock(&shared.spare) = out;
            return;
        }
        self.last.clear();
        self.last.extend_from_slice(&out);
        self.last_region = Some(self.region);
        lock(&shared.stats).published += 1;

        let copy_time = started.elapsed();
        let age_100ns = (qpc_100ns() - held.time).max(0) as u64;
        let age = Duration::from_nanos(age_100ns * 100);
        {
            let mut stats = lock(&shared.stats);
            stats.last_copy = copy_time;
            stats.avg_copy = if stats.avg_copy.is_zero() {
                copy_time
            } else {
                stats.avg_copy.mul_f64(0.9) + copy_time.mul_f64(0.1)
            };
            stats.max_copy = stats.max_copy.max(copy_time);
            stats.last_age = age;
        }
        if let Some(old) = lock(&shared.slot).replace(Captured {
            bgra: out,
            region: self.region,
        }) {
            // Never read: reuse its buffer.
            *lock(&shared.spare) = old.bgra;
        }
        if !shared.pending.swap(true, Ordering::AcqRel) {
            (shared.on_ready)();
        }
    }
}
