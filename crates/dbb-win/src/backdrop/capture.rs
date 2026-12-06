//! Windows.Graphics.Capture plumbing: a D3D11 device, a window capture session that hands frames
//! to a closure, and the GPU to CPU [`Reader`].
//!
//! No window of ours gets a display affinity: a session captures one window (the mirror window,
//! [`item_for_window`]) or, for tools and tests that want to see the real screen, a monitor
//! ([`item_for_monitor`]).

use std::{
    cell::RefCell,
    sync::{Arc, Mutex},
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
    },
    Win32::{
        Foundation::{HMODULE, HWND, LUID},
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN},
            Direct3D11::{
                D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
                ID3D11Texture2D, D3D11_BOX, D3D11_CPU_ACCESS_READ,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
                D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
            },
            Dxgi::{
                Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                CreateDXGIFactory1, IDXGIAdapter, IDXGIDevice, IDXGIFactory4,
            },
            Gdi::HMONITOR,
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
    },
};

use super::error::{win32, BackdropError, Result};

/// Locks a mutex, ignoring poisoning (the data stays usable: counters and mailboxes).
pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// A rectangle in texture-local physical pixels. May stick out of the texture: the part outside
/// is filled by repeating the nearest edge pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalRect {
    /// Left.
    pub x: i32,
    /// Top.
    pub y: i32,
    /// Width.
    pub w: u32,
    /// Height.
    pub h: u32,
}

/// A D3D11 device and its immediate context, and the same device as a WinRT device for the
/// capture frame pool.
#[derive(Clone)]
pub struct D3d {
    /// The device.
    pub device: ID3D11Device,
    /// Its immediate context (multithread protected: the capture runtime and our handler both
    /// use it).
    pub context: ID3D11DeviceContext,
    /// The device as `IDirect3DDevice`.
    pub winrt: IDirect3DDevice,
}

impl D3d {
    /// A device on the default hardware adapter.
    pub fn new() -> Result<Self> {
        Self::create(None)
    }

    /// A device on the adapter with this LUID: the one wgpu renders on, so textures can be shared
    /// with it.
    pub fn on_adapter(luid: LUID) -> Result<Self> {
        Self::create(Some(luid))
    }

    fn create(luid: Option<LUID>) -> Result<Self> {
        let adapter: Option<IDXGIAdapter> = match luid {
            Some(luid) => {
                // SAFETY: plain factory calls; the adapter is a new COM reference.
                let factory: IDXGIFactory4 =
                    unsafe { CreateDXGIFactory1() }.map_err(win32("CreateDXGIFactory1"))?;
                Some(
                    unsafe { factory.EnumAdapterByLuid(luid) }
                        .map_err(win32("EnumAdapterByLuid"))?,
                )
            }
            None => None,
        };
        let mut device = None;
        let mut context = None;
        // SAFETY: the out pointers are live locals; with an explicit adapter the driver type
        // must be UNKNOWN.
        unsafe {
            D3D11CreateDevice(
                adapter.as_ref(),
                if adapter.is_some() {
                    D3D_DRIVER_TYPE_UNKNOWN
                } else {
                    D3D_DRIVER_TYPE_HARDWARE
                },
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .map_err(win32("D3D11CreateDevice"))?;
        let device: ID3D11Device = device.ok_or(BackdropError::Missing(
            "D3D11CreateDevice returned no device",
        ))?;
        let context = context.ok_or(BackdropError::Missing(
            "D3D11CreateDevice returned no context",
        ))?;
        // The capture runtime and our handler both use the immediate context: serialise them.
        if let Ok(mt) = context.cast::<ID3D11Multithread>() {
            // SAFETY: a plain call on a live context.
            let _ = unsafe { mt.SetMultithreadProtected(true) };
        }
        let dxgi: IDXGIDevice = device.cast().map_err(win32("cast to IDXGIDevice"))?;
        // SAFETY: `dxgi` is a live DXGI device.
        let winrt: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
            .map_err(win32("CreateDirect3D11DeviceFromDXGIDevice"))?
            .cast()
            .map_err(win32("cast to IDirect3DDevice"))?;
        Ok(Self {
            device,
            context,
            winrt,
        })
    }
}

/// `IGraphicsCaptureItemInterop::CreateForMonitor`: the whole monitor, as it is shown (our own
/// windows included).
pub fn item_for_monitor(handle: isize) -> Result<GraphicsCaptureItem> {
    if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
        return Err(BackdropError::Unsupported("Windows.Graphics.Capture"));
    }
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
        .map_err(win32("GraphicsCaptureItem factory"))?;
    // SAFETY: a plain call with a monitor handle by value; a stale handle makes it fail.
    unsafe { interop.CreateForMonitor(HMONITOR(handle as *mut _)) }
        .map_err(win32("CreateForMonitor"))
}

/// `IGraphicsCaptureItemInterop::CreateForWindow`: the window alone, as DWM renders it.
pub fn item_for_window(hwnd: isize) -> Result<GraphicsCaptureItem> {
    if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
        return Err(BackdropError::Unsupported("Windows.Graphics.Capture"));
    }
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
        .map_err(win32("GraphicsCaptureItem factory"))?;
    // SAFETY: a plain call with a window handle by value; a stale handle makes it fail.
    unsafe { interop.CreateForWindow(HWND(hwnd as *mut _)) }.map_err(win32("CreateForWindow"))
}

fn frame_texture(frame: &Direct3D11CaptureFrame) -> windows::core::Result<ID3D11Texture2D> {
    let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
    // SAFETY: the surface of a capture frame is a D3D11 texture.
    unsafe { access.GetInterface() }
}

/// A CPU-readable BGRA staging texture of `w` x `h`, for tools that copy pixels out of a frame.
pub fn bgra_staging(d3d: &D3d, w: u32, h: u32) -> Option<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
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
    // SAFETY: `desc` is a valid description and `staging` a valid out pointer.
    unsafe { d3d.device.CreateTexture2D(&desc, None, Some(&mut staging)) }.ok()?;
    staging
}

/// Copies a rect out of a GPU texture into a tightly packed BGRA buffer (the CPU path).
#[derive(Default)]
pub struct Reader {
    staging: Option<(ID3D11Texture2D, u32, u32)>,
}

impl Reader {
    /// Blocks until the GPU copy is done. `out` is a buffer to reuse. `None` when the rect is
    /// empty or entirely off the texture. The part of `r` that sticks out of the texture repeats
    /// the texture's edge pixels.
    pub fn read(
        &mut self,
        d3d: &D3d,
        texture: &ID3D11Texture2D,
        tex_size: (u32, u32),
        r: LocalRect,
        mut out: Vec<u8>,
    ) -> Option<Vec<u8>> {
        let (tw, th) = (tex_size.0 as i32, tex_size.1 as i32);
        let (ix0, iy0) = (r.x.max(0), r.y.max(0));
        let (ix1, iy1) = ((r.x + r.w as i32).min(tw), (r.y + r.h as i32).min(th));
        if ix1 <= ix0 || iy1 <= iy0 || r.w == 0 || r.h == 0 {
            return None;
        }
        let (iw, ih) = ((ix1 - ix0) as u32, (iy1 - iy0) as u32);

        if !matches!(&self.staging, Some((_, w, h)) if *w == iw && *h == ih) {
            self.staging = Some((bgra_staging(d3d, iw, ih)?, iw, ih));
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
        // SAFETY: the box lies inside both textures; `mapped` is a live local.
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
        // SAFETY: the mapped surface is `ih` rows of `RowPitch` bytes, valid until `Unmap`.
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
        // SAFETY: the subresource was mapped above and `src` is no longer used.
        unsafe { d3d.context.Unmap(staging, 0) };
        Some(out)
    }
}

/// One frame of a session, valid inside the handler call.
pub struct FrameView {
    /// The frame's texture (on the session's device).
    pub texture: ID3D11Texture2D,
    /// Its size in pixels.
    pub size: (u32, u32),
    /// The size of the captured window's content when the frame was made (`ContentSize`): the pool's buffers keep
    /// the size of the item at the start, so this is what tells that the window has not taken its size yet.
    pub content: (u32, u32),
    /// `SystemRelativeTime` in 100 ns, the clock of [`crate::clock::qpc_100ns`].
    pub time: i64,
    /// Number of dirty rectangles the frame reports (`DirtyRegionMode::ReportOnly`); `None` when
    /// the OS does not offer them.
    pub dirty_count: Option<u32>,
    /// Frames of the same batch that were closed unread because a newer one was waiting (the
    /// handler was still busy with the one before).
    pub skipped_before: u32,
    /// The capture frame, until the handler [`retain`](Self::retain)s it; closed after the handler call otherwise.
    frame: RefCell<Option<Direct3D11CaptureFrame>>,
}

impl FrameView {
    /// A view of `texture` that is not a live capture frame (a retained one, see [`RetainedFrame`]): nothing to close.
    pub fn detached(texture: ID3D11Texture2D, size: (u32, u32), time: i64) -> Self {
        Self {
            texture,
            size,
            content: size,
            time,
            dirty_count: None,
            skipped_before: 0,
            frame: RefCell::new(None),
        }
    }

    /// Takes the capture frame out of the view, so it is not closed when the handler returns: its pool buffer stays
    /// pinned (DWM cannot write into it) until the [`RetainedFrame`] is dropped. `None` for a detached view or the
    /// second call. Keep one at most: the pool has few buffers.
    pub fn retain(&self) -> Option<RetainedFrame> {
        let frame = self.frame.take()?;
        Some(RetainedFrame {
            texture: self.texture.clone(),
            size: self.size,
            frame,
        })
    }
}

/// A capture frame that outlives its handler call: it closes (returns its buffer to the pool) when dropped, on any
/// thread.
pub struct RetainedFrame {
    /// The frame's texture (on the session's device), valid while this is alive.
    pub texture: ID3D11Texture2D,
    /// Its size in pixels.
    pub size: (u32, u32),
    frame: Direct3D11CaptureFrame,
}

impl Drop for RetainedFrame {
    fn drop(&mut self) {
        let _ = self.frame.Close();
    }
}

/// How a capture session is set up.
#[derive(Clone, Copy, Debug)]
pub struct SessionOptions {
    /// `MinUpdateInterval` in 100 ns units; `None`: the system's default.
    pub min_update_100ns: Option<i64>,
    /// Frames in the pool.
    pub buffers: i32,
    /// Call the handler for every queued frame (a frame watcher) instead of only the newest.
    pub every_frame: bool,
    /// `DirtyRegionMode = ReportOnly` (build 26100+): frames carry their dirty rectangles.
    pub dirty_report: bool,
}

/// What the OS accepted.
#[derive(Clone, Copy, Debug)]
pub struct SessionInfo {
    /// `IsBorderRequired = false` was accepted.
    pub border_hidden: bool,
    /// `IsCursorCaptureEnabled = false` was accepted.
    pub cursor_hidden: bool,
    /// Dirty regions are reported.
    pub dirty_report: bool,
}

type Handler = Box<dyn FnMut(&D3d, &FrameView)>;

struct State {
    d3d: D3d,
    handler: Handler,
    /// The session was dropped: no frame is handled any more.
    stopped: bool,
}

/// The state a frame pool handler works on.
struct StateCell(Mutex<State>);

// SAFETY: the frame pool is free-threaded and calls the handler from its own threads, one call at
// a time (the mutex serialises them anyway). `State` is only ever touched under that mutex; the
// D3D11 device is created multithread-protected, and the handler is the closure given to
// `CaptureSession::start`, which owns whatever it captures.
unsafe impl Send for StateCell {}
// SAFETY: as above: every access goes through the mutex.
unsafe impl Sync for StateCell {}

/// One capture session. Dropping it stops the session; no handler call starts after that.
pub struct CaptureSession {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    token: i64,
    _state: Arc<StateCell>,
    /// What the OS accepted.
    pub info: SessionInfo,
}

impl CaptureSession {
    /// Starts capturing `item`. `handler` runs on a pool thread; keep it short.
    pub fn start(
        d3d: D3d,
        item: GraphicsCaptureItem,
        options: SessionOptions,
        handler: impl FnMut(&D3d, &FrameView) + 'static,
    ) -> Result<Self> {
        let size = item.Size().map_err(win32("item size"))?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &d3d.winrt,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            options.buffers,
            size,
        )
        .map_err(win32("CreateFreeThreaded"))?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(win32("CreateCaptureSession"))?;
        let info = SessionInfo {
            cursor_hidden: session.SetIsCursorCaptureEnabled(false).is_ok(),
            border_hidden: session.SetIsBorderRequired(false).is_ok(),
            dirty_report: options.dirty_report
                && session
                    .SetDirtyRegionMode(GraphicsCaptureDirtyRegionMode::ReportOnly)
                    .is_ok(),
        };
        if let Some(interval) = options.min_update_100ns {
            let _ = session.SetMinUpdateInterval(TimeSpan { Duration: interval });
        }
        let state = Arc::new(StateCell(Mutex::new(State {
            d3d,
            handler: Box::new(handler),
            stopped: false,
        })));
        let handler_state = state.clone();
        let (every_frame, dirty_report) = (options.every_frame, info.dirty_report);
        let token = pool
            .FrameArrived(
                &TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(
                    move |pool, _| {
                        if let Some(pool) = pool.as_ref() {
                            on_frames(pool, &handler_state, every_frame, dirty_report);
                        }
                        Ok(())
                    },
                ),
            )
            .map_err(win32("FrameArrived"))?;
        // From here on `Drop` stops the session, whatever happens.
        let this = Self {
            pool,
            session,
            token,
            _state: state,
            info,
        };
        this.session.StartCapture().map_err(win32("StartCapture"))?;
        SESSIONS_STARTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(this)
    }
}

/// Capture sessions started by this process so far. Each one leaves about 0.56 MB of GPU memory behind inside Windows
/// (`mirror.rs`), so a caller that wants to know what a feature costs reads this before and after.
static SESSIONS_STARTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The number of capture sessions this process started (`CreateCaptureSession` + `StartCapture`).
pub fn sessions_started() -> u64 {
    SESSIONS_STARTED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Takes every queued frame and calls the handler with the newest (closing an older one returns it
/// to the pool), or with every one when `every_frame` is set.
fn on_frames(
    pool: &Direct3D11CaptureFramePool,
    state: &StateCell,
    every_frame: bool,
    dirty_report: bool,
) {
    let mut frames: Vec<Direct3D11CaptureFrame> = Vec::new();
    let mut skipped = 0u32;
    while let Ok(frame) = pool.TryGetNextFrame() {
        if !every_frame {
            for older in frames.drain(..) {
                let _ = older.Close();
                skipped += 1;
            }
        }
        frames.push(frame);
    }
    if frames.is_empty() {
        return;
    }
    let mut st = lock(&state.0);
    if st.stopped {
        // An event that was already on its way when the session was dropped.
        return;
    }
    let State { d3d, handler, .. } = &mut *st;
    for frame in frames {
        let time = frame.SystemRelativeTime().map_or(0, |t| t.Duration);
        if let Ok(texture) = frame_texture(&frame) {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            // SAFETY: `desc` is a live local the call writes into.
            unsafe { texture.GetDesc(&mut desc) };
            let dirty_count = if dirty_report {
                frame.DirtyRegions().and_then(|regions| regions.Size()).ok()
            } else {
                None
            };
            let size = (desc.Width, desc.Height);
            let content = frame
                .ContentSize()
                .map_or(size, |c| (c.Width.max(0) as u32, c.Height.max(0) as u32));
            let view = FrameView {
                texture,
                size,
                content,
                time,
                dirty_count,
                skipped_before: std::mem::take(&mut skipped),
                frame: RefCell::new(Some(frame)),
            };
            handler(d3d, &view);
            // Closed here unless the handler retained it.
            if let Some(frame) = view.frame.take() {
                let _ = frame.Close();
            }
        } else {
            let _ = frame.Close();
        }
    }
}
impl Drop for CaptureSession {
    fn drop(&mut self) {
        let _ = self.pool.RemoveFrameArrived(self.token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
        // A handler that was running waits for no one: taking the lock waits for it to finish, and the flag keeps one
        // that was about to start from running. The ring a later session reuses is then written by that session only.
        lock(&self._state.0).stopped = true;
    }
}
