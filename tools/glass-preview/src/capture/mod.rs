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


mod live;
mod reader;
mod snapshot;
mod watch;

// Every name that was `pub` in the old single file stays reachable as `capture::Name`, used
// by the rest of the crate or not.
#[allow(unused_imports)]
pub use live::{Capture, CaptureInfo, CaptureStats, Captured};
#[allow(unused_imports)]
pub use snapshot::{GrabInfo, PendingGrab, Snapshotter};
pub use watch::{FrameWatcher, WatchFrame};

use std::{
    sync::{Mutex, MutexGuard},
    time::Duration,
};

use windows::{
    core::{factory, Interface},
    Graphics::{
        Capture::{Direct3D11CaptureFrame, GraphicsCaptureItem, GraphicsCaptureSession},
        DirectX::Direct3D11::IDirect3DDevice,
    },
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::{
                D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
            },
            Dxgi::IDXGIDevice,
            Gdi::HMONITOR,
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
    },
};

use dbb_win::monitor::MonitorInfo;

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

fn capture_item(monitor: MonitorInfo) -> Result<GraphicsCaptureItem, String> {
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

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
