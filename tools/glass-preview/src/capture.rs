//! Backdrop capture with Windows.Graphics.Capture, reduced to the sub-rectangle the bubble
//! needs. Two ways to get the pixels behind the bubble:
//!
//! * `Snapshotter` (default): one full frame of the monitor, grabbed while the bubble is
//!   hidden, kept as our own D3D11 texture. The session is stopped right after the first
//!   frame, so nothing keeps capturing and no window needs a display affinity. A moved or
//!   resized bubble reads its new rect from that texture.
//! * `Capture` (opt-in "live backdrop"): a running session that republishes the rect when
//!   the desktop under the bubble changes. It needs the bubble to be excluded from capture
//!   (`WDA_EXCLUDEFROMCAPTURE`), which NVIDIA's overlay treats as protected content.
//!
//! Both read the rect the same way (`Reader`): a `CopySubresourceRegion` into a staging
//! texture, then a CPU read of a few hundred KB, with edge pixels repeated where the rect
//! leaves the monitor. CPU readback instead of a shared D3D11 -> D3D12 texture: the rect is
//! small (about 500x260 px), the copy is cheap, and it avoids cross-API synchronisation.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

use windows::{
    core::{factory, IInspectable, Interface},
    Foundation::{TimeSpan, TypedEventHandler},
    Graphics::{
        Capture::{
            Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureDirtyRegionMode,
            GraphicsCaptureItem, GraphicsCaptureSession,
        },
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::{
                D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
                D3D11_BIND_FLAG, D3D11_BOX, D3D11_CPU_ACCESS_READ,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
                D3D11_RESOURCE_MISC_FLAG, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
                D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
            },
            Dxgi::{
                Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                IDXGIDevice,
            },
            Gdi::HMONITOR,
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
    },
};

use crate::win;

const POOL_BUFFERS: i32 = 3;
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_millis(1500);

/// A rectangle in monitor-local physical pixels. May stick out of the monitor: the part
/// outside is filled by repeating the nearest edge pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

// ---------------------------------------------------------------------------------------
// Shared D3D11 plumbing
// ---------------------------------------------------------------------------------------

struct D3d {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    winrt: IDirect3DDevice,
}

impl D3d {
    fn new() -> Result<Self, String> {
        let err = |what: &'static str| move |e: windows::core::Error| format!("{what}: {e}");
        let mut device = None;
        let mut context = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .map_err(err("D3D11CreateDevice"))?;
        let device: ID3D11Device = device.ok_or("D3D11CreateDevice returned no device")?;
        let context = context.ok_or("D3D11CreateDevice returned no context")?;
        let dxgi: IDXGIDevice = device.cast().map_err(err("cast to IDXGIDevice"))?;
        let winrt: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
            .map_err(err("CreateDirect3D11DeviceFromDXGIDevice"))?
            .cast()
            .map_err(err("cast to IDirect3DDevice"))?;
        Ok(Self {
            device,
            context,
            winrt,
        })
    }
}

fn capture_item(monitor: win::MonitorInfo) -> Result<GraphicsCaptureItem, String> {
    if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
        return Err("Windows.Graphics.Capture is not supported here".into());
    }
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
        .map_err(|e| format!("GraphicsCaptureItem factory: {e}"))?;
    unsafe { interop.CreateForMonitor(HMONITOR(monitor.handle as *mut _)) }
        .map_err(|e| format!("CreateForMonitor: {e}"))
}

fn frame_texture(frame: &Direct3D11CaptureFrame) -> windows::core::Result<ID3D11Texture2D> {
    let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
    unsafe { access.GetInterface() }
}

/// Copies a rect out of a GPU texture into a tightly packed BGRA buffer.
#[derive(Default)]
struct Reader {
    staging: Option<(ID3D11Texture2D, u32, u32)>,
}

impl Reader {
    /// Blocks until the GPU copy is done: this is the cost that gets measured. `out` is a
    /// buffer to reuse. `None` when the rect is empty or off the monitor.
    fn read(
        &mut self,
        d3d: &D3d,
        texture: &ID3D11Texture2D,
        tex_size: (u32, u32),
        r: Region,
        mut out: Vec<u8>,
    ) -> Option<Vec<u8>> {
        let (tw, th) = (tex_size.0 as i32, tex_size.1 as i32);
        // Intersection of the rect with the monitor.
        let (ix0, iy0) = (r.x.max(0), r.y.max(0));
        let (ix1, iy1) = ((r.x + r.w as i32).min(tw), (r.y + r.h as i32).min(th));
        if ix1 <= ix0 || iy1 <= iy0 || r.w == 0 || r.h == 0 {
            return None;
        }
        let (iw, ih) = ((ix1 - ix0) as u32, (iy1 - iy0) as u32);

        if !matches!(&self.staging, Some((_, w, h)) if *w == iw && *h == ih) {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: iw,
                Height: ih,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
            };
            let mut staging = None;
            unsafe { d3d.device.CreateTexture2D(&desc, None, Some(&mut staging)) }.ok()?;
            self.staging = Some((staging?, iw, ih));
        }
        let (staging, _, _) = self.staging.as_ref()?;

        let src_box = D3D11_BOX {
            left: ix0 as u32,
            top: iy0 as u32,
            front: 0,
            right: ix1 as u32,
            bottom: iy1 as u32,
            back: 1,
        };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            d3d.context
                .CopySubresourceRegion(staging, 0, 0, 0, 0, texture, 0, Some(&src_box));
            d3d.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .ok()?;
        }

        out.clear();
        out.resize(r.w as usize * r.h as usize * 4, 0);
        let pitch = mapped.RowPitch as usize;
        // Safety: the mapped surface is `ih` rows of `RowPitch` bytes, valid until Unmap.
        let src =
            unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, pitch * ih as usize) };
        for dy in 0..r.h as i32 {
            let sy = (r.y + dy).clamp(iy0, iy1 - 1) - iy0;
            let src_row = &src[sy as usize * pitch..][..iw as usize * 4];
            let dst_row = &mut out[dy as usize * r.w as usize * 4..][..r.w as usize * 4];
            let first = (ix0 - r.x).clamp(0, r.w as i32) as usize;
            let last = (ix1 - r.x).clamp(0, r.w as i32) as usize;
            dst_row[first * 4..last * 4].copy_from_slice(&src_row[..(last - first) * 4]);
            for x in 0..first {
                dst_row[x * 4..x * 4 + 4].copy_from_slice(&src_row[..4]);
            }
            let edge = &src_row[(iw as usize - 1) * 4..iw as usize * 4];
            for x in last..r.w as usize {
                dst_row[x * 4..x * 4 + 4].copy_from_slice(edge);
            }
        }
        unsafe { d3d.context.Unmap(staging, 0) };
        Some(out)
    }
}

// ---------------------------------------------------------------------------------------
// Snapshot backdrop (default)
// ---------------------------------------------------------------------------------------

struct Frozen {
    texture: ID3D11Texture2D,
    size: (u32, u32),
    monitor: win::MonitorInfo,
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
    /// Newest frame and its `SystemRelativeTime` (100 ns, the QPC clock of `win::qpc_100ns`).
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
    fn start(d3d: &D3d, monitor: win::MonitorInfo) -> Result<Self, String> {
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
    monitor: win::MonitorInfo,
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

    pub fn monitor(&self) -> Option<win::MonitorInfo> {
        self.frozen.as_ref().map(|f| f.monitor)
    }

    pub fn age(&self) -> Option<Duration> {
        self.frozen.as_ref().map(|f| f.taken.elapsed())
    }

    /// Starts a session on `monitor`; frames start arriving at once.
    pub fn begin(&self, monitor: win::MonitorInfo) -> Result<PendingGrab, String> {
        Ok(PendingGrab {
            session: Session::start(&self.d3d, monitor)?,
            monitor,
        })
    }

    /// Takes the first frame composed at or after `after` (a `win::qpc_100ns` time; the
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
    pub fn grab(&mut self, monitor: win::MonitorInfo) -> Result<GrabInfo, String> {
        let pending = self.begin(monitor)?;
        self.finish(pending, i64::MIN, &[])
    }

    /// Refreshes the snapshot with the bubble still on screen: everything except `keep`
    /// (the bubble's rects, monitor-local, margin included) comes from a new frame, the
    /// pixels inside `keep` stay as they were in the previous snapshot. Needs a previous
    /// snapshot of the same monitor.
    pub fn grab_around(
        &mut self,
        monitor: win::MonitorInfo,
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

// ---------------------------------------------------------------------------------------
// Frame watcher (self-test only): what the screen shows, frame by frame
// ---------------------------------------------------------------------------------------

/// One frame the compositor produced while the watcher ran.
#[derive(Clone, Copy, Debug)]
pub struct WatchFrame {
    /// `SystemRelativeTime`, 100 ns, the clock of `win::qpc_100ns`.
    pub time: i64,
    /// Any probe pixel was probe-coloured (magenta): the bubble was on the screen in this frame.
    pub seen: bool,
}

struct WatchInner {
    d3d: D3d,
    reader: Reader,
    probes: Arc<Mutex<Vec<(i32, i32)>>>,
    frames: Arc<Mutex<Vec<WatchFrame>>>,
}

struct WatchCell(Mutex<WatchInner>);
unsafe impl Send for WatchCell {}
unsafe impl Sync for WatchCell {}

/// A capture session that looks at a few pixels of every frame the compositor makes. A frame
/// of the monitor is what the display shows, so a frame without the bubble's probe colour is
/// a frame in which the bubble was not on screen. Not part of the app: the drop self-test uses
/// it to measure the real visible gap, independently of what the app believes it did.
pub struct FrameWatcher {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    token: i64,
    frames: Arc<Mutex<Vec<WatchFrame>>>,
    _inner: Arc<WatchCell>,
}

impl FrameWatcher {
    /// `probes` are monitor-local pixels; the caller updates them when the bubble moves.
    pub fn start(
        monitor: win::MonitorInfo,
        probes: Arc<Mutex<Vec<(i32, i32)>>>,
    ) -> Result<Self, String> {
        let err = |what: &'static str| move |e: windows::core::Error| format!("{what}: {e}");
        let d3d = D3d::new()?;
        let item = capture_item(monitor)?;
        let size = item.Size().map_err(err("item size"))?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &d3d.winrt,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            4,
            size,
        )
        .map_err(err("CreateFreeThreaded"))?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(err("CreateCaptureSession"))?;
        let _ = session.SetIsCursorCaptureEnabled(false);
        let _ = session.SetIsBorderRequired(false);
        // Do not let the OS thin the frames out: a one-frame gap must show up.
        let _ = session.SetMinUpdateInterval(TimeSpan { Duration: 10_000 });
        let frames = Arc::new(Mutex::new(Vec::new()));
        let inner = Arc::new(WatchCell(Mutex::new(WatchInner {
            d3d,
            reader: Reader::default(),
            probes,
            frames: frames.clone(),
        })));
        let handler_inner = inner.clone();
        let token = pool
            .FrameArrived(
                &TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(
                    move |pool, _| {
                        if let Some(pool) = pool.as_ref() {
                            lock(&handler_inner.0).on_frame(pool);
                        }
                        Ok(())
                    },
                ),
            )
            .map_err(err("FrameArrived"))?;
        session.StartCapture().map_err(err("StartCapture"))?;
        Ok(Self {
            pool,
            session,
            token,
            frames,
            _inner: inner,
        })
    }

    pub fn frames(&self) -> Vec<WatchFrame> {
        lock(&self.frames).clone()
    }
}

impl Drop for FrameWatcher {
    fn drop(&mut self) {
        let _ = self.pool.RemoveFrameArrived(self.token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

impl WatchInner {
    fn on_frame(&mut self, pool: &Direct3D11CaptureFramePool) {
        while let Ok(frame) = pool.TryGetNextFrame() {
            let time = frame.SystemRelativeTime().map_or(0, |t| t.Duration);
            let probes = lock(&self.probes).clone();
            let mut seen = false;
            if let Ok(texture) = frame_texture(&frame) {
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                unsafe { texture.GetDesc(&mut desc) };
                for (x, y) in probes {
                    let r = Region { x, y, w: 1, h: 1 };
                    if let Some(px) =
                        self.reader
                            .read(&self.d3d, &texture, (desc.Width, desc.Height), r, Vec::new())
                    {
                        // BGRA: blue and red high, green low.
                        if px.len() >= 4 && px[2] > 240 && px[1] < 16 && px[0] > 240 {
                            seen = true;
                        }
                    }
                }
            }
            let _ = frame.Close();
            lock(&self.frames).push(WatchFrame { time, seen });
        }
    }
}

// ---------------------------------------------------------------------------------------
// Live backdrop (opt-in)
// ---------------------------------------------------------------------------------------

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
    pub monitor: win::MonitorInfo,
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
        monitor: win::MonitorInfo,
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

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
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
        let age_100ns = (win::qpc_100ns() - held.time).max(0) as u64;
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
