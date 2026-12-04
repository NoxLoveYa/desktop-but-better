//! The default backdrop: one full frame of the monitor, grabbed while the bubble is hidden
//! and kept as our own D3D11 texture.

use std::{
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use windows::{
    core::IInspectable,
    Foundation::TypedEventHandler,
    Graphics::{
        Capture::{Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureSession},
        DirectX::DirectXPixelFormat,
    },
    Win32::Graphics::Direct3D11::{
        ID3D11Texture2D, D3D11_BIND_FLAG, D3D11_BOX, D3D11_RESOURCE_MISC_FLAG,
        D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    },
};

use super::{capture_item, frame_texture, lock, reader::Reader, D3d, Region, FIRST_FRAME_TIMEOUT};
use dbb_win::monitor::MonitorInfo;

struct Frozen {
    texture: ID3D11Texture2D,
    size: (u32, u32),
    monitor: MonitorInfo,
    taken: Instant,
}

/// Times of one grab.
#[derive(Clone, Copy, Debug, Default)]
pub struct GrabInfo {
    /// Creating the session until the wanted frame arrived.
    pub first_frame: Duration,
    /// Whole grab, including the copy into our own texture and stopping the session.
    pub total: Duration,
}

/// A running capture session that keeps only its newest frame (and closes the older ones, so
/// the pool never fills up and starts dropping frames). `wait_frame` hands out the newest
/// frame composed at or after a given time.
struct Session {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    token: i64,
    shared: Arc<SessionShared>,
    started: Instant,
}

struct SessionShared {
    /// Newest frame and its `SystemRelativeTime` (100 ns, the QPC clock of `dbb_win::clock::qpc_100ns`).
    slot: Mutex<Option<(Direct3D11CaptureFrame, i64)>>,
    arrived: Condvar,
}

/// The frame pool is free-threaded and its frames are agile; a frame is only ever touched
/// under the `Mutex`.
unsafe impl Send for SessionShared {}
unsafe impl Sync for SessionShared {}

impl SessionShared {
    fn drain(&self, pool: &Direct3D11CaptureFramePool) {
        let mut newest: Option<(Direct3D11CaptureFrame, i64)> = None;
        while let Ok(frame) = pool.TryGetNextFrame() {
            let time = frame.SystemRelativeTime().map_or(0, |t| t.Duration);
            if let Some((older, _)) = newest.replace((frame, time)) {
                let _ = older.Close();
            }
        }
        if let Some(n) = newest {
            if let Some((old, _)) = lock(&self.slot).replace(n) {
                let _ = old.Close();
            }
            self.arrived.notify_all();
        }
    }
}

impl Session {
    fn start(d3d: &D3d, monitor: MonitorInfo) -> Result<Self, String> {
        let started = Instant::now();
        let err = |what: &'static str| move |e: windows::core::Error| format!("{what}: {e}");
        let item = capture_item(monitor)?;
        let size = item.Size().map_err(err("item size"))?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &d3d.winrt,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            3,
            size,
        )
        .map_err(err("CreateFreeThreaded"))?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(err("CreateCaptureSession"))?;
        let _ = session.SetIsCursorCaptureEnabled(false);
        let _ = session.SetIsBorderRequired(false);

        let shared = Arc::new(SessionShared {
            slot: Mutex::new(None),
            arrived: Condvar::new(),
        });
        let handler_shared = shared.clone();
        let token = pool
            .FrameArrived(
                &TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(
                    move |pool, _| {
                        if let Some(pool) = pool.as_ref() {
                            handler_shared.drain(pool);
                        }
                        Ok(())
                    },
                ),
            )
            .map_err(err("FrameArrived"))?;
        // From here on `Drop` stops the session, whatever happens.
        let this = Self {
            pool,
            session,
            token,
            shared,
            started,
        };
        this.session.StartCapture().map_err(err("StartCapture"))?;
        Ok(this)
    }

    /// The newest frame whose time is `>= min_time`; waits for one to arrive.
    fn wait_frame(
        &self,
        min_time: i64,
        timeout: Duration,
    ) -> Result<(Direct3D11CaptureFrame, i64), String> {
        let deadline = Instant::now() + timeout;
        let mut slot = lock(&self.shared.slot);
        loop {
            if slot.as_ref().is_some_and(|(_, t)| *t >= min_time) {
                if let Some(found) = slot.take() {
                    return Ok(found);
                }
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(format!(
                    "no capture frame within {} ms",
                    timeout.as_millis()
                ));
            }
            slot = self
                .shared
                .arrived
                .wait_timeout(slot, deadline - now)
                .map(|(g, _)| g)
                .unwrap_or_else(|p| p.into_inner().0);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.pool.RemoveFrameArrived(self.token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
        if let Some((frame, _)) = lock(&self.shared.slot).take() {
            let _ = frame.Close();
        }
    }
}

/// A started grab: the session runs, nothing is read yet. Lets a caller start the session
/// (about 15 ms of setup) before it takes the bubble off the screen, so that setup is not
/// part of the time the bubble is gone.
pub struct PendingGrab {
    session: Session,
    monitor: MonitorInfo,
}

pub struct Snapshotter {
    d3d: D3d,
    reader: Reader,
    frozen: Option<Frozen>,
}

impl Snapshotter {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            d3d: D3d::new()?,
            reader: Reader::default(),
            frozen: None,
        })
    }

    pub fn monitor(&self) -> Option<MonitorInfo> {
        self.frozen.as_ref().map(|f| f.monitor)
    }

    pub fn age(&self) -> Option<Duration> {
        self.frozen.as_ref().map(|f| f.taken.elapsed())
    }

    /// Starts a session on `monitor`; frames start arriving at once.
    pub fn begin(&self, monitor: MonitorInfo) -> Result<PendingGrab, String> {
        Ok(PendingGrab {
            session: Session::start(&self.d3d, monitor)?,
            monitor,
        })
    }

    /// Takes the first frame composed at or after `after` (a `dbb_win::clock::qpc_100ns` time; the
    /// bubble must be off the screen from then on), copies it into a texture of ours and
    /// stops the session. Replaces the previous snapshot on success only.
    ///
    /// `keep` rects (monitor-local pixels) are not taken from the new frame: they are copied
    /// from the previous snapshot instead, so a window drawn there never enters the cache.
    pub fn finish(
        &mut self,
        pending: PendingGrab,
        after: i64,
        keep: &[Region],
    ) -> Result<GrabInfo, String> {
        let err = |what: &'static str| move |e: windows::core::Error| format!("{what}: {e}");
        let PendingGrab { session, monitor } = pending;
        let (frame, _) = session.wait_frame(after, FIRST_FRAME_TIMEOUT)?;
        let first_frame = session.started.elapsed();
        let source = frame_texture(&frame).map_err(err("frame texture"))?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { source.GetDesc(&mut desc) };
        desc.Usage = D3D11_USAGE_DEFAULT;
        desc.BindFlags = D3D11_BIND_FLAG(0).0 as u32;
        desc.CPUAccessFlags = 0;
        desc.MiscFlags = D3D11_RESOURCE_MISC_FLAG(0).0 as u32;
        let mut own = None;
        unsafe { self.d3d.device.CreateTexture2D(&desc, None, Some(&mut own)) }
            .map_err(err("CreateTexture2D"))?;
        let own: ID3D11Texture2D = own.ok_or("CreateTexture2D returned no texture")?;
        let size = (desc.Width, desc.Height);
        unsafe { self.d3d.context.CopyResource(&own, &source) };
        if !keep.is_empty() {
            let old = self
                .frozen
                .as_ref()
                .filter(|f| f.monitor.handle == monitor.handle && f.size == size)
                .ok_or("no clean snapshot of this monitor to keep the bubble's pixels from")?;
            for r in keep {
                let (x0, y0) = (r.x.max(0), r.y.max(0));
                let (x1, y1) = (
                    (r.x + r.w as i32).min(size.0 as i32),
                    (r.y + r.h as i32).min(size.1 as i32),
                );
                if x1 <= x0 || y1 <= y0 {
                    continue;
                }
                let src_box = D3D11_BOX {
                    left: x0 as u32,
                    top: y0 as u32,
                    front: 0,
                    right: x1 as u32,
                    bottom: y1 as u32,
                    back: 1,
                };
                unsafe {
                    self.d3d.context.CopySubresourceRegion(
                        &own,
                        0,
                        x0 as u32,
                        y0 as u32,
                        0,
                        &old.texture,
                        0,
                        Some(&src_box),
                    );
                }
            }
        }
        unsafe { self.d3d.context.Flush() };
        let _ = frame.Close();
        let total = session.started.elapsed();
        drop(session);
        self.frozen = Some(Frozen {
            texture: own,
            size,
            monitor,
            taken: Instant::now(),
        });
        Ok(GrabInfo { first_frame, total })
    }

    /// One frame of `monitor`, whenever it comes: start a session, wait for its first frame,
    /// copy it into a texture of ours, stop the session. The caller is responsible for the
    /// bubble being off the screen at this point.
    pub fn grab(&mut self, monitor: MonitorInfo) -> Result<GrabInfo, String> {
        let pending = self.begin(monitor)?;
        self.finish(pending, i64::MIN, &[])
    }

    /// Refreshes the snapshot with the bubble still on screen: everything except `keep`
    /// (the bubble's rects, monitor-local, margin included) comes from a new frame, the
    /// pixels inside `keep` stay as they were in the previous snapshot. Needs a previous
    /// snapshot of the same monitor.
    pub fn grab_around(
        &mut self,
        monitor: MonitorInfo,
        keep: &[Region],
    ) -> Result<GrabInfo, String> {
        if self.frozen.as_ref().map(|f| f.monitor.handle) != Some(monitor.handle) {
            return Err("no clean snapshot of this monitor yet".into());
        }
        let pending = self.begin(monitor)?;
        self.finish(pending, i64::MIN, keep)
    }

    /// The rect (monitor-local pixels) out of the current snapshot, BGRA.
    pub fn read(&mut self, region: Region, spare: Vec<u8>) -> Option<Vec<u8>> {
        let f = self.frozen.as_ref()?;
        self.reader
            .read(&self.d3d, &f.texture, f.size, region, spare)
    }

    /// The whole snapshot, BGRA, with its size. Self-test only (about 15 MB).
    pub fn read_all(&mut self) -> Option<(Vec<u8>, (u32, u32))> {
        let f = self.frozen.as_ref()?;
        let region = Region {
            x: 0,
            y: 0,
            w: f.size.0,
            h: f.size.1,
        };
        let size = f.size;
        let bgra = self
            .reader
            .read(&self.d3d, &f.texture, size, region, Vec::new())?;
        Some((bgra, size))
    }
}
