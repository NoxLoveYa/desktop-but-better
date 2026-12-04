//! Windows.Graphics.Capture plumbing: a D3D11 device, a generic capture session that hands
//! frames to a closure, and the GPU -> CPU readers. Ideas and the `Reader` come from
//! glass-preview's `capture.rs` (our own code).
//!
//! No window of ours gets a display affinity: a session captures a monitor (the frame
//! watcher, the snapshot, the leaky control) or one window (the LB1 mirror, `wgc.rs`).

use std::sync::{Arc, Mutex, MutexGuard};

use crate::anim_trace::{ProbePlan, Strip};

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
                ID3D11Texture2D, D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
                D3D11_USAGE_STAGING,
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

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// A rectangle in monitor-local physical pixels. May stick out of the monitor: the part
/// outside is filled by repeating the nearest edge pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalRect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

#[derive(Clone)]
pub struct D3d {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub winrt: IDirect3DDevice,
}

impl D3d {
    /// A device on the default hardware adapter.
    pub fn new() -> Result<Self, String> {
        Self::create(None)
    }

    /// A device on the adapter with this LUID: the one wgpu renders on, so textures can be shared
    /// with it (LB4).
    pub fn on_adapter(luid: LUID) -> Result<Self, String> {
        Self::create(Some(luid))
    }

    fn create(luid: Option<LUID>) -> Result<Self, String> {
        let err = |what: &'static str| move |e: windows::core::Error| format!("{what}: {e}");
        let adapter: Option<IDXGIAdapter> = match luid {
            Some(luid) => {
                let factory: IDXGIFactory4 =
                    unsafe { CreateDXGIFactory1() }.map_err(err("CreateDXGIFactory1"))?;
                Some(unsafe { factory.EnumAdapterByLuid(luid) }.map_err(err("EnumAdapterByLuid"))?)
            }
            None => None,
        };
        let mut device = None;
        let mut context = None;
        unsafe {
            D3D11CreateDevice(
                adapter.as_ref(),
                // With an explicit adapter the driver type must be UNKNOWN.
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
        .map_err(err("D3D11CreateDevice"))?;
        let device: ID3D11Device = device.ok_or("D3D11CreateDevice returned no device")?;
        let context = context.ok_or("D3D11CreateDevice returned no context")?;
        // The capture runtime and our handler both use the immediate context: serialise them.
        if let Ok(mt) = context.cast::<ID3D11Multithread>() {
            let _ = unsafe { mt.SetMultithreadProtected(true) };
        }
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

pub fn item_for_monitor(handle: isize) -> Result<GraphicsCaptureItem, String> {
    if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
        return Err("Windows.Graphics.Capture is not supported here".into());
    }
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
        .map_err(|e| format!("GraphicsCaptureItem factory: {e}"))?;
    unsafe { interop.CreateForMonitor(HMONITOR(handle as *mut _)) }
        .map_err(|e| format!("CreateForMonitor: {e}"))
}

/// `IGraphicsCaptureItemInterop::CreateForWindow`: the window alone, as DWM renders it.
pub fn item_for_window(hwnd: isize) -> Result<GraphicsCaptureItem, String> {
    if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
        return Err("Windows.Graphics.Capture is not supported here".into());
    }
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
        .map_err(|e| format!("GraphicsCaptureItem factory: {e}"))?;
    unsafe { interop.CreateForWindow(HWND(hwnd as *mut _)) }
        .map_err(|e| format!("CreateForWindow: {e}"))
}

pub fn frame_texture(frame: &Direct3D11CaptureFrame) -> windows::core::Result<ID3D11Texture2D> {
    let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
    unsafe { access.GetInterface() }
}

fn bgra_staging(d3d: &D3d, w: u32, h: u32) -> Option<ID3D11Texture2D> {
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
    unsafe { d3d.device.CreateTexture2D(&desc, None, Some(&mut staging)) }.ok()?;
    staging
}

/// Copies a rect out of a GPU texture into a tightly packed BGRA buffer.
#[derive(Default)]
pub struct Reader {
    staging: Option<(ID3D11Texture2D, u32, u32)>,
}

impl Reader {
    /// Blocks until the GPU copy is done. `out` is a buffer to reuse. `None` when the rect
    /// is empty or entirely off the texture.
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

/// Reads a few single pixels of a texture with one map: the frame watcher's reader.
#[derive(Default)]
pub struct PixelProbe {
    staging: Option<(ID3D11Texture2D, u32)>,
}

impl PixelProbe {
    /// One `[r, g, b]` per probe point (monitor-local); points off the texture read black.
    pub fn read(
        &mut self,
        d3d: &D3d,
        texture: &ID3D11Texture2D,
        tex_size: (u32, u32),
        points: &[(i32, i32)],
    ) -> Option<Vec<[u8; 3]>> {
        let n = points.len() as u32;
        if n == 0 {
            return Some(Vec::new());
        }
        if !matches!(&self.staging, Some((_, w)) if *w == n) {
            self.staging = Some((bgra_staging(d3d, n, 1)?, n));
        }
        let (staging, _) = self.staging.as_ref()?;
        for (i, &(x, y)) in points.iter().enumerate() {
            if x < 0 || y < 0 || x >= tex_size.0 as i32 || y >= tex_size.1 as i32 {
                continue;
            }
            let src_box = D3D11_BOX {
                left: x as u32,
                top: y as u32,
                front: 0,
                right: x as u32 + 1,
                bottom: y as u32 + 1,
                back: 1,
            };
            unsafe {
                d3d.context.CopySubresourceRegion(
                    staging,
                    0,
                    i as u32,
                    0,
                    0,
                    texture,
                    0,
                    Some(&src_box),
                );
            }
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            d3d.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .ok()?;
        }
        // Safety: one row of `n` BGRA pixels, valid until Unmap.
        let row = unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, n as usize * 4) };
        let out = row
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| [p[2], p[1], p[0]])
            .collect();
        unsafe { d3d.context.Unmap(staging, 0) };
        Some(out)
    }
}

/// Reads the rows and columns of a [`ProbePlan`] out of a frame texture (LB2b-2): the rows are
/// copied into one staging texture and the columns into another (the columns of one extent as one
/// block, see `ProbePlan::layout`), one map each, and their bytes are packed as
/// `anim_trace::RawLines` expects. The strips must lie on the texture (the caller clamps them to
/// the monitor).
#[derive(Default)]
pub struct LineProbe {
    rows: Option<(ID3D11Texture2D, u32, u32)>,
    cols: Option<(ID3D11Texture2D, u32, u32)>,
}

impl LineProbe {
    /// The raw bytes of every strip of `plan` in this frame; `None` when a staging texture cannot
    /// be made or mapped. `out` is a buffer to reuse.
    pub fn read(
        &mut self,
        d3d: &D3d,
        texture: &ID3D11Texture2D,
        plan: &ProbePlan,
        mut out: Vec<u8>,
    ) -> Option<Vec<u8>> {
        let layout = plan.layout();
        out.clear();
        out.resize((layout.rows_px + layout.col_rows * layout.col_stride) * 4, 0);
        let copy = |staging: &ID3D11Texture2D, strip: &Strip, vertical: bool, dest: (u32, u32)| {
            let src_box = if vertical {
                D3D11_BOX { left: strip.at as u32, top: strip.from as u32, front: 0, right: strip.at as u32 + 1, bottom: strip.to as u32, back: 1 }
            } else {
                D3D11_BOX { left: strip.from as u32, top: strip.at as u32, front: 0, right: strip.to as u32, bottom: strip.at as u32 + 1, back: 1 }
            };
            unsafe { d3d.context.CopySubresourceRegion(staging, 0, dest.0, dest.1, 0, texture, 0, Some(&src_box)) };
        };
        if !plan.rows.is_empty() {
            let (w, h) = (plan.rows.iter().map(Strip::len).max().unwrap_or(1) as u32, plan.rows.len() as u32);
            if !matches!(&self.rows, Some((_, rw, rh)) if *rw == w && *rh == h) {
                self.rows = Some((bgra_staging(d3d, w, h)?, w, h));
            }
            let (staging, _, _) = self.rows.as_ref()?;
            for (i, strip) in plan.rows.iter().enumerate() {
                copy(staging, strip, false, (0, i as u32));
            }
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe { d3d.context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }.ok()?;
            let pitch = mapped.RowPitch as usize;
            // Safety: the mapped surface is `h` rows of `RowPitch` bytes, valid until Unmap.
            let src = unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, pitch * h as usize) };
            for (i, strip) in plan.rows.iter().enumerate() {
                let bytes = strip.len() * 4;
                out[layout.row_offset[i] * 4..][..bytes].copy_from_slice(&src[i * pitch..][..bytes]);
            }
            unsafe { d3d.context.Unmap(staging, 0) };
        }
        if !plan.cols.is_empty() {
            let (w, h) = (layout.col_stride as u32, layout.col_rows as u32);
            if !matches!(&self.cols, Some((_, cw, ch)) if *cw == w && *ch == h) {
                self.cols = Some((bgra_staging(d3d, w, h)?, w, h));
            }
            let (staging, _, _) = self.cols.as_ref()?;
            for (j, strip) in plan.cols.iter().enumerate() {
                let (y0, x) = layout.col_slot[j];
                copy(staging, strip, true, (x as u32, y0 as u32));
            }
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe { d3d.context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }.ok()?;
            let (pitch, row_bytes, base) = (mapped.RowPitch as usize, w as usize * 4, layout.rows_px * 4);
            // Safety: as above.
            let src = unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, pitch * h as usize) };
            for k in 0..h as usize {
                out[base + k * row_bytes..][..row_bytes].copy_from_slice(&src[k * pitch..][..row_bytes]);
            }
            unsafe { d3d.context.Unmap(staging, 0) };
        }
        Some(out)
    }
}
// ---------------------------------------------------------------------------------------
// Capture session
// ---------------------------------------------------------------------------------------

/// One frame of a session, valid inside the handler call.
pub struct FrameView {
    pub texture: ID3D11Texture2D,
    pub size: (u32, u32),
    /// `SystemRelativeTime` in 100 ns, the clock of `win::qpc_100ns`.
    pub time: i64,
    /// Number of dirty rectangles the frame reports (`DirtyRegionMode::ReportOnly`); `None`
    /// when the session did not ask for them or the OS does not offer them.
    pub dirty_count: Option<u32>,
    /// Frames of the same batch that were closed unread because a newer one was waiting
    /// (the handler was still busy with the one before): the OS delivered
    /// `1 + skipped_before` frames for this call.
    pub skipped_before: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct SessionOptions {
    /// `MinUpdateInterval` in 100 ns units (the watcher sets 1 ms to see every frame).
    pub min_update_100ns: Option<i64>,
    pub buffers: i32,
    /// Call the handler for every queued frame (the watcher) instead of only the newest.
    pub every_frame: bool,
    /// `DirtyRegionMode = ReportOnly` (build 26100+): frames carry their dirty rectangles.
    pub dirty_report: bool,
}

/// What the OS accepted.
#[derive(Clone, Copy, Debug)]
pub struct SessionInfo {
    pub border_hidden: bool,
    pub cursor_hidden: bool,
    pub dirty_report: bool,
}

type Handler = Box<dyn FnMut(&D3d, &FrameView)>;

struct State {
    d3d: D3d,
    handler: Handler,
}

/// The frame pool is free-threaded; its handler runs on pool threads, one at a time under
/// the `Mutex`, and the D3D11 device is created multithread-safe.
struct StateCell(Mutex<State>);
unsafe impl Send for StateCell {}
unsafe impl Sync for StateCell {}

pub struct CaptureSession {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    token: i64,
    _state: Arc<StateCell>,
    pub info: SessionInfo,
}

impl CaptureSession {
    /// Starts capturing `item`. `handler` runs on a pool thread; keep it short.
    pub fn start(
        d3d: D3d,
        item: GraphicsCaptureItem,
        options: SessionOptions,
        handler: impl FnMut(&D3d, &FrameView) + 'static,
    ) -> Result<Self, String> {
        let err = |what: &'static str| move |e: windows::core::Error| format!("{what}: {e}");
        let size = item.Size().map_err(err("item size"))?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &d3d.winrt,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            options.buffers,
            size,
        )
        .map_err(err("CreateFreeThreaded"))?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(err("CreateCaptureSession"))?;
        let info = SessionInfo {
            cursor_hidden: session.SetIsCursorCaptureEnabled(false).is_ok(),
            border_hidden: session.SetIsBorderRequired(false).is_ok(),
            dirty_report: options.dirty_report
                && session
                    .SetDirtyRegionMode(GraphicsCaptureDirtyRegionMode::ReportOnly)
                    .is_ok(),
        };
        if let Some(interval) = options.min_update_100ns {
            let _ = session.SetMinUpdateInterval(TimeSpan {
                Duration: interval,
            });
        }
        let state = Arc::new(StateCell(Mutex::new(State {
            d3d,
            handler: Box::new(handler),
        })));
        let handler_state = state.clone();
        let every_frame = options.every_frame;
        let dirty_report = info.dirty_report;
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
            .map_err(err("FrameArrived"))?;
        // From here on `Drop` stops the session, whatever happens.
        let this = Self {
            pool,
            session,
            token,
            _state: state,
            info,
        };
        this.session.StartCapture().map_err(err("StartCapture"))?;
        Ok(this)
    }
}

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
            // Only the newest frame matters; closing the older ones returns them to the pool.
            for older in frames.drain(..) {
                let _ = older.Close();
                skipped += 1;
            }
        }
        frames.push(frame);
    }
    let mut st = lock(&state.0);
    let State { d3d, handler } = &mut *st;
    for frame in frames {
        let time = frame.SystemRelativeTime().map_or(0, |t| t.Duration);
        if let Ok(texture) = frame_texture(&frame) {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { texture.GetDesc(&mut desc) };
            let dirty_count = if dirty_report {
                frame
                    .DirtyRegions()
                    .and_then(|regions| regions.Size())
                    .ok()
            } else {
                None
            };
            let view = FrameView {
                texture,
                size: (desc.Width, desc.Height),
                time,
                dirty_count,
                skipped_before: std::mem::take(&mut skipped),
            };
            handler(d3d, &view);
        }
        let _ = frame.Close();
    }
}

impl Drop for CaptureSession {
    fn drop(&mut self) {
        let _ = self.pool.RemoveFrameArrived(self.token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}
