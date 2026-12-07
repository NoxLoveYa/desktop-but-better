//! The wgpu side of the glass windows: one device for every window of the process, and per window a swap chain in the
//! DirectComposition visual plus a `dbb_glass::Scene` that draws the overlay glass and the content into it
//! (docs/shell-design.md 5.1, 5.5).
//!
//! * [`Shared`]: instance, adapter, device, pipelines. Made by the first window that draws, found again by the others
//!   (`acquire`). A device that was lost (driver reset, adapter removed) is flagged by wgpu's callback, which posts
//!   `WM_APP_SYSTEM`; the app then has every window drop its [`Render`] (the lost `Shared` leaves `CURRENT`), and only
//!   when the last holder is gone (renders, the `GpuHandles` copies of the sources, their threads) a worker makes the
//!   new `Shared` (D3D12 gives one device per adapter to a process: a new one fails while the removed one is
//!   referenced), which `replace` judges (never the software adapter after a hardware one). The windows build their
//!   renders from the CPU model again.
//! * [`Render`]: the swap chain, the scene and the maps from model slots to scene items. `sync` copies the model into
//!   the scene (the scene ignores what did not change), `present` draws a frame only when the scene says something
//!   changed: an idle bar presents nothing.

use std::rc::Rc;
use std::sync::atomic::Ordering;

use dbb_glass::{wgpu, Scene, SceneOutput};
use dbb_win::{
    backdrop::{share::FORMAT as BACKDROP_FORMAT, BackdropFrame, FrameData, GpuFrame, GpuHandles},
    comp::OverlayTarget,
    surface::{PresentRequest, WindowSurface},
};

use super::content::Content;
use super::look::Look;
use device::Shared;
use items::{Canvas, Items};
use readback::{begin_read, finish_read, look_at_read, rects_fit, ReadLook, Readback};
use timing::Timing;
use warm::acquire;

mod device;
mod items;
mod readback;
mod replace;
mod timing;
mod warm;

pub use device::{device_lost, display_changed, release, simulate_removal};
pub use readback::ReadState;
pub use replace::{waiting_for_holders, warm_deadline_due, REPLACE_RETRY_MS};
pub use warm::{
    abandon_warm_up, rebuild_lost_device, replacing, settle_warm_failure, warm_restart,
    warm_running, warm_step, warm_up, warming, WarmFailure, WarmStep, WARM_FATAL_MS, WARM_SLOW_MS,
};

/// What one `present` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing changed: no frame, no GPU work.
    Idle,
    /// A frame was drawn and presented.
    Drawn,
    /// The swap chain could not give a buffer now (occluded, timeout): the frame is still owed.
    Retry,
    /// The device is gone: drop this render and build a new one.
    Lost,
}

fn clear() -> wgpu::Color {
    wgpu::Color::TRANSPARENT
}

/// The GPU state of one window.
pub struct Render {
    shared: Rc<Shared>,
    surface: WindowSurface,
    scene: Scene,
    /// The scene's canvas. The overlay reads no backdrop, but the canvas size is the backdrop texture's: it must be as
    /// big as the window for the glass draw rects to fit.
    backdrop: wgpu::Texture,
    size: [u32; 2],
    items: Items,
    /// Names this render in the memory trace.
    id: usize,
    /// Refraction: the canvas is the live backdrop texture (the window grown by `grow`), not the overlay's empty one.
    refraction: Option<Refracting>,
    /// The newest source frame of the ring, not yet copied into `backdrop`: the copy is recorded into the encoder of the
    /// next frame, so a frame costs one GPU submit and not two. A newer frame replaces it unread.
    pending: Option<GpuFrame>,
    /// Counts the canvas textures made: a read of an older one is stale.
    epoch: u64,
    /// The luma read in flight (one at a time) and the buffer of the last one, kept for the next.
    readback: Option<Readback>,
    read_buffer: Option<wgpu::Buffer>,
    /// GPU time per pass and the frame counters of `DBB_TRACE`; `None` without it.
    timing: Option<Timing>,
}

/// What a render in refraction mode adds to the overlay one.
struct Refracting {
    /// Pixels the canvas reaches beyond the window on every side.
    grow: u32,
    /// A source frame is in the texture: nothing is presented before that.
    has_frame: bool,
}

impl Render {
    /// A swap chain in `overlay`'s visual and an empty scene, `size` window pixels.
    pub fn new(overlay: &OverlayTarget, size: [u32; 2]) -> Result<Self, String> {
        static NEXT_ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
        let size = [size[0].max(1), size[1].max(1)];
        let (shared, surface) = acquire(overlay, size)?;
        let gpu = &shared.device.gpu;
        let backdrop = gpu.target("dbb-shell overlay canvas", size[0], size[1]);
        let scene = Scene::new(
            gpu,
            &shared.pipelines,
            &backdrop,
            SceneOutput::Layer {
                origin: [0, 0],
                size,
                clear: clear(),
            },
        );
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        crate::memtrace::note_window(id, size, 0);
        let timing = crate::trace::enabled().then(|| Timing::new(gpu));
        Ok(Self {
            shared,
            surface,
            scene,
            backdrop,
            size,
            items: Items::default(),
            id,
            refraction: None,
            pending: None,
            epoch: 0,
            readback: None,
            read_buffer: None,
            timing,
        })
    }

    /// Files this window's trace numbers under `hwnd` (`DBB_TRACE` only).
    pub fn set_trace_window(&mut self, hwnd: isize) {
        if let Some(t) = &mut self.timing {
            t.set_window(hwnd);
        }
    }

    pub fn is_lost(&self) -> bool {
        self.shared.is_lost()
    }

    /// The driver removed the device this render is on (its swap chain shows white then).
    pub fn is_removed(&self) -> bool {
        self.shared.removed()
    }

    /// The device a backdrop source imports its textures into. Every copy counts as a holder of the device, so a lost one
    /// is replaced only after the copies in a source's threads are gone too.
    pub fn gpu_handles(&self) -> GpuHandles {
        GpuHandles {
            device: self.shared.device.gpu.device.clone(),
            token: Some(self.shared.token()),
        }
    }

    /// The canvas of a window of `size` that reaches `grow` px beyond it.
    fn canvas_of(size: [u32; 2], grow: u32) -> [u32; 2] {
        [size[0] + 2 * grow, size[1] + 2 * grow]
    }

    /// Option B -> refraction (docs/shell-design.md 5.4): the canvas becomes a texture of the window grown by `grow`, which
    /// the source's frames are copied into, the layer sits `grow` px inside it, the glass items are made again as full
    /// glass, and the swap chain presents with `Mailbox`. Nothing is presented until the first frame is uploaded.
    pub fn enter_refraction(&mut self, grow: u32) {
        let shared = self.shared.clone();
        let canvas = Self::canvas_of(self.size, grow);
        self.backdrop = shared.device.gpu.backdrop_texture(
            "dbb-shell refraction backdrop",
            canvas[0],
            canvas[1],
            BACKDROP_FORMAT,
        );
        self.epoch += 1;
        self.pending = None;
        self.scene.set_backdrop(&self.backdrop);
        let origin = [grow as i32; 2];
        self.scene.set_output(SceneOutput::Layer {
            origin,
            size: self.size,
            clear: clear(),
        });
        self.items.reset_glass(&mut self.scene);
        let choice = shared
            .device
            .set_present_mode(&mut self.surface, PresentRequest::Mailbox);
        if choice.fell_back() {
            log::warn!(
                "glass GPU: Mailbox is not offered; refraction presents with {:?}",
                choice.used
            );
        }
        self.refraction = Some(Refracting {
            grow,
            has_frame: false,
        });
        crate::memtrace::note_window(self.id, canvas, 0);
    }

    /// Refraction -> option B: the empty overlay canvas, overlay-only glass, `AutoVsync`.
    pub fn leave_refraction(&mut self) {
        if self.refraction.take().is_none() {
            return;
        }
        let shared = self.shared.clone();
        self.backdrop =
            shared
                .device
                .gpu
                .target("dbb-shell overlay canvas", self.size[0], self.size[1]);
        self.epoch += 1;
        self.readback = None;
        self.pending = None;
        self.scene.set_backdrop(&self.backdrop);
        self.scene.set_output(SceneOutput::Layer {
            origin: [0, 0],
            size: self.size,
            clear: clear(),
        });
        self.items.reset_glass(&mut self.scene);
        shared
            .device
            .set_present_mode(&mut self.surface, PresentRequest::AutoVsync);
    }

    /// Takes a source frame as the backdrop and asks for a frame. A frame of the shared ring is copied into the backdrop
    /// texture by the next [`present`](Self::present), inside its submit (ordered by the ring's fences) and a newer one
    /// replaces it before that; a CPU frame goes through `write_texture` now. `false` when the frame cannot be used.
    pub fn upload(&mut self, frame: BackdropFrame) -> bool {
        let Some(refracting) = self.refraction.as_mut() else {
            return false;
        };
        let shared = self.shared.clone();
        let gpu = &shared.device.gpu;
        let (w, h) = (frame.region.w, frame.region.h);
        if [w, h] != [self.backdrop.width(), self.backdrop.height()] {
            return false;
        }
        match frame.data {
            FrameData::Cpu(bgra) => {
                let extent = wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                };
                gpu.queue.write_texture(
                    self.backdrop.as_image_copy(),
                    &bgra,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(w * 4),
                        rows_per_image: Some(h),
                    },
                    extent,
                );
                // A CPU frame is newer than the ring frame it follows: that one must not land over it.
                self.pending = None;
            }
            FrameData::Gpu(slot) => self.pending = Some(slot),
        }
        refracting.has_frame = true;
        self.scene.backdrop_changed();
        true
    }

    /// Records the copy of the pending ring frame into a command buffer of its own (a validation error in the draw's
    /// encoder then cannot take the copy, and the fence wait and signal queued for it, with it). The next submit must
    /// contain the buffer; the frame goes back to the ring when it is dropped after that submit.
    fn record_pending(&mut self) -> Option<(wgpu::CommandBuffer, GpuFrame)> {
        let mut slot = self.pending.take()?;
        let gpu = &self.shared.device.gpu;
        let extent = wgpu::Extent3d {
            width: self.backdrop.width(),
            height: self.backdrop.height(),
            depth_or_array_layers: 1,
        };
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("backdrop copy"),
            });
        match slot.copy_to(
            &gpu.queue,
            &mut encoder,
            self.backdrop.as_image_copy(),
            extent,
        ) {
            Ok(()) => Some((encoder.finish(), slot)),
            Err(e) => {
                log::warn!("refraction: {e}");
                None
            }
        }
    }

    /// Starts reading canvas rectangles `[x, y, w, h]` back to the CPU (for the scheme's luma): one encoder copies
    /// every rectangle into one buffer (kept for the next read), the submit is followed by `map_async`, and nothing
    /// waits. [`poll_readback`](Self::poll_readback) collects the pixels later. `false` when a read is in flight,
    /// nothing was uploaded yet, there is no rectangle or one is not inside the texture.
    pub fn start_readback(&mut self, rects: &[[i32; 4]]) -> bool {
        if self.readback.is_some() || !self.refraction.as_ref().is_some_and(|r| r.has_frame) {
            return false;
        }
        // The read must see the frame the glass shows, not the one before it. Rectangles first: a refused read costs
        // no submit.
        if !rects_fit(rects, [self.backdrop.width(), self.backdrop.height()]) {
            return false;
        }
        // The pending ring frame is copied in the read's own submit, ahead of the read: one submit, not two. (The read
        // is not left for the next draw's submit: a hand-over waits for its first luma before it presents.)
        let (before, held) = match self.record_pending() {
            Some((copy, held)) => (Some(copy), Some(held)),
            None => (None, None),
        };
        let gpu = &self.shared.device.gpu;
        self.readback = begin_read(
            gpu,
            &self.backdrop,
            rects,
            &mut self.read_buffer,
            self.epoch,
            before,
        );
        drop(held);
        self.readback.is_some()
    }

    /// Checks the read [`start_readback`](Self::start_readback) started, without blocking (`PollType::Poll`).
    pub fn poll_readback(&mut self) -> ReadState {
        let Some(rb) = self.readback.as_ref() else {
            return ReadState::Idle;
        };
        // The canvas the rectangles were copied from is gone (another mode, another size): the result is stale.
        if rb.epoch != self.epoch {
            self.readback = None;
            return ReadState::Idle;
        }
        let state = look_at_read(&self.shared.device.gpu, rb);
        match state {
            ReadLook::Waiting => ReadState::Waiting,
            ReadLook::Failed => {
                self.readback = None;
                ReadState::Idle
            }
            ReadLook::Ready => {
                let Some(rb) = self.readback.take() else {
                    return ReadState::Idle;
                };
                match finish_read(rb) {
                    Some((pixels, buffer)) => {
                        self.read_buffer = Some(buffer);
                        ReadState::Done(pixels)
                    }
                    None => ReadState::Idle,
                }
            }
        }
    }

    /// Gives up the read in flight (it took too long): its result is dropped.
    pub fn abandon_readback(&mut self) {
        self.readback = None;
    }

    pub fn commit_visual(&self) {
        if let Err(e) = self.surface.commit_visual() {
            log::warn!("{e}");
        }
    }

    /// Follows a window resize: the swap chain, the canvas and the layer.
    pub fn resize(&mut self, size: [u32; 2]) {
        let size = [size[0].max(1), size[1].max(1)];
        if size == self.size {
            return;
        }
        let gpu = &self.shared.device.gpu;
        self.surface.resize(&gpu.device, size[0], size[1]);
        self.size = size;
        self.epoch += 1;
        self.readback = None;
        self.pending = None;
        match &mut self.refraction {
            // The window changed size under a live backdrop: the texture must be the source's new region, which the
            // owner sends the frames of after it handed over again. Until then nothing is drawn.
            Some(r) => {
                let canvas = Self::canvas_of(size, r.grow);
                self.backdrop = gpu.backdrop_texture(
                    "dbb-shell refraction backdrop",
                    canvas[0],
                    canvas[1],
                    BACKDROP_FORMAT,
                );
                r.has_frame = false;
                self.scene.set_backdrop(&self.backdrop);
                self.scene.set_output(SceneOutput::Layer {
                    origin: [r.grow as i32; 2],
                    size,
                    clear: clear(),
                });
            }
            None => {
                self.backdrop = gpu.target("dbb-shell overlay canvas", size[0], size[1]);
                self.scene.set_backdrop(&self.backdrop);
                self.scene.set_output(SceneOutput::Layer {
                    origin: [0, 0],
                    size,
                    clear: clear(),
                });
            }
        }
    }

    /// Copies the model into the scene. Everything the scene already has unchanged costs a comparison.
    pub fn sync(&mut self, content: &Content, look: &Look, dpi: u32) {
        let shared = self.shared.clone();
        let canvas = Canvas {
            window: self.size,
            grow: self.refraction.as_ref().map(|r| r.grow),
        };
        self.items.sync(
            &mut self.scene,
            &shared.device.gpu,
            content,
            look,
            dpi,
            canvas,
        );
        if crate::trace::enabled() {
            crate::memtrace::note_window(
                self.id,
                self.size,
                content.images.values().map(|i| i.rgba.len()).sum(),
            );
        }
    }

    /// Draws and presents a frame when the scene changed. Presenting is the first step of the frame tick (comp docs):
    /// the caller then sets the sprites and commits.
    pub fn present(&mut self) -> Result<Outcome, String> {
        // Refraction draws over a source frame: before the first one (or after a resize) there is nothing to refract.
        if self.refraction.as_ref().is_some_and(|r| !r.has_frame) {
            return Ok(Outcome::Idle);
        }
        let shared = self.shared.clone();
        let gpu = &shared.device.gpu;
        match self.scene.prepare(gpu) {
            Ok(false) => return Ok(Outcome::Idle),
            Ok(true) => {}
            Err(e) => return Err(e.to_string()),
        }
        let mut frame = None;
        for attempt in 0..2 {
            match self.surface.surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(t)
                | wgpu::CurrentSurfaceTexture::Suboptimal(t) => {
                    frame = Some(t);
                    break;
                }
                wgpu::CurrentSurfaceTexture::Outdated => self.surface.reconfigure(&gpu.device),
                wgpu::CurrentSurfaceTexture::Lost => {
                    if attempt == 1 {
                        shared.mark_lost("the swap chain stays lost after a reconfigure");
                        return Ok(Outcome::Lost);
                    }
                    self.surface.reconfigure(&gpu.device);
                }
                // Occluded, timeout, validation: nothing to draw into now.
                _ => break,
            }
        }
        let Some(frame) = frame else {
            // The scene already consumed its change flag; keep the frame owed.
            self.scene.backdrop_changed();
            return Ok(Outcome::Retry);
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let timed = match &mut self.timing {
            Some(t) => {
                t.collect(gpu);
                t.encode(&self.scene, &mut encoder, &view)
            }
            None => {
                self.scene.encode_layer(&mut encoder, &view, None);
                false
            }
        };
        // The backdrop copy first, in the same submit as the draw that reads it, but in its own command buffer.
        let (copy, held) = match self.record_pending() {
            Some((copy, held)) => (Some(copy), Some(held)),
            None => (None, None),
        };
        let copied = copy.is_some();
        gpu.queue.submit(copy.into_iter().chain([encoder.finish()]));
        drop(held);
        gpu.queue.present(frame);
        if let Some(t) = &mut self.timing {
            if timed {
                t.started(&self.scene);
            }
            let canvas = [self.backdrop.width(), self.backdrop.height()];
            t.presented(&self.scene, canvas, copied);
        }
        Ok(Outcome::Drawn)
    }
}

impl Drop for Render {
    fn drop(&mut self) {
        crate::memtrace::note_window_gone(self.id);
    }
}

#[cfg(test)]
mod tests;
