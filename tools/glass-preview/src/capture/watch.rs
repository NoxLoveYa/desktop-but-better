//! Frame watcher (self-test only): what the screen shows, frame by frame.

use std::sync::{Arc, Mutex};

use windows::{
    core::IInspectable,
    Foundation::{TimeSpan, TypedEventHandler},
    Graphics::{
        Capture::{Direct3D11CaptureFramePool, GraphicsCaptureSession},
        DirectX::DirectXPixelFormat,
    },
    Win32::Graphics::Direct3D11::D3D11_TEXTURE2D_DESC,
};

use super::{capture_item, frame_texture, lock, reader::Reader, D3d, Region};
use dbb_win::monitor::MonitorInfo;

/// One frame the compositor produced while the watcher ran.
#[derive(Clone, Copy, Debug)]
pub struct WatchFrame {
    /// `SystemRelativeTime`, 100 ns, the clock of `dbb_win::clock::qpc_100ns`.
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
        monitor: MonitorInfo,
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
                    if let Some(px) = self.reader.read(
                        &self.d3d,
                        &texture,
                        (desc.Width, desc.Height),
                        r,
                        Vec::new(),
                    ) {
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
