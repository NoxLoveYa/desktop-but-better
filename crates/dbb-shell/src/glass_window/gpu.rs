//! The wgpu side of the glass windows: one device for every window of the process, and per window a swap chain in the
//! DirectComposition visual plus a `dbb_glass::Scene` that draws the overlay glass and the content into it
//! (docs/shell-design.md 5.1, 5.5).
//!
//! * [`Shared`]: instance, adapter, device, pipelines. Made by the first window that draws, found again by the others
//!   (`acquire`). A device that was lost (driver reset, adapter removed) is flagged by wgpu's callback, which posts
//!   `WM_APP_SYSTEM`; every window then drops its [`Render`] and builds a new one from its CPU model on the next draw,
//!   and the first of them makes a new `Shared`.
//! * [`Render`]: the swap chain, the scene and the maps from model slots to scene items. `sync` copies the model into
//!   the scene (the scene ignores what did not change), `present` draws a frame only when the scene says something
//!   changed: an idle bar presents nothing.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use dbb_glass::{wgpu, GlassItem, Gpu, ImageId, ItemId, ItemKind, LayerPipelines, Quad, Scene, SceneOutput};
use dbb_win::{
    comp::OverlayTarget,
    surface::{LayerDevice, PresentRequest, WindowSurface},
};

use super::content::{Content, Slot};
use super::look::{overlay_params, Look, Snapped};

/// The device and what is built on it once.
pub struct Shared {
    device: LayerDevice,
    pipelines: LayerPipelines,
    lost: Arc<AtomicBool>,
}

impl Shared {
    pub fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }

    /// Flags the device as lost (a surface that stays `Lost` after a reconfigure) and asks the app to redraw.
    fn mark_lost(&self, why: &str) {
        if !self.lost.swap(true, Ordering::AcqRel) {
            log::error!("GPU device treated as lost: {why}");
        }
        crate::memtrace::clear_device();
        crate::msgs::post_system();
    }
}

thread_local! {
    /// The device of this (the UI) thread's windows.
    static CURRENT: RefCell<Option<Rc<Shared>>> = const { RefCell::new(None) };
}

/// Drops the shared device (at shutdown, after the windows are gone).
pub fn release() {
    CURRENT.with(|c| c.borrow_mut().take());
    // A worker still running (or a result nobody took) must not outlive the shutdown holding a device.
    if let Ok(mut w) = WARM.lock() {
        *w = Warm::Abandoned;
    }
    crate::memtrace::clear_device();
}

/// True when the shared device exists and was flagged lost: the app asks every window to redraw.
pub fn device_lost() -> bool {
    CURRENT.with(|c| c.borrow().as_ref().is_some_and(|s| s.is_lost()))
}

/// The device with its lost flag and its pipelines.
fn build_shared(device: LayerDevice) -> Shared {
    let gpu = &device.gpu;
    // The device is told to the memory trace when a window takes it (`acquire`, `new_shared`), not here: this runs on
    // the worker too, whose device may be dropped unused.
    crate::memtrace::snap("after the device");
    let lost = Arc::new(AtomicBool::new(false));
    let flag = lost.clone();
    gpu.device.set_device_lost_callback(move |reason, message| {
        // Dropping the device on purpose reports `Destroyed`; only real losses matter.
        if matches!(reason, wgpu::DeviceLostReason::Destroyed) {
            return;
        }
        log::error!("GPU device lost ({reason:?}): {message}");
        flag.store(true, Ordering::Release);
        crate::memtrace::clear_device();
        crate::msgs::post_system();
    });
    // dbb-glass prints uncaptured errors to stderr (the tools want that); the shell has no console: the log gets each
    // distinct message once.
    let seen = ErrorsOnce::default();
    gpu.device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
        let message = error.to_string();
        if seen.first_time(&message) {
            log::error!("wgpu validation/device error: {message}");
        }
    }));
    log::info!("glass GPU: {} ({:?})", gpu.info.name, gpu.info.backend);
    let pipelines = crate::trace::timed("LayerPipelines::new", || LayerPipelines::new(&gpu.device, &gpu.queue));
    crate::memtrace::snap("after the pipelines");
    Shared { device, pipelines, lost }
}

/// The device made from the first window's visual, on the calling thread: the way after a lost device, and when the
/// warm-up failed.
fn new_shared(overlay: &OverlayTarget, size: [u32; 2]) -> Result<(Rc<Shared>, WindowSurface), String> {
    let (device, surface, choice) = crate::trace::timed("GPU instance + adapter + device + first surface", || {
        LayerDevice::from_visual(overlay, size, "dbb-shell", PresentRequest::AutoVsync)
    })?;
    log::info!("glass GPU: present mode {:?}", choice.used);
    crate::memtrace::note_device(&device.gpu.device);
    Ok((Rc::new(build_shared(device)), surface))
}

/// Remembers the messages already logged: a driver that fails every frame says it once.
#[derive(Default)]
struct ErrorsOnce(Mutex<std::collections::HashSet<String>>);

impl ErrorsOnce {
    /// More distinct messages than this are not remembered (and so all logged): they are not one repeated error.
    const LIMIT: usize = 64;

    fn first_time(&self, message: &str) -> bool {
        let Ok(mut seen) = self.0.lock() else { return true };
        if seen.contains(message) {
            return false;
        }
        if seen.len() < Self::LIMIT {
            seen.insert(message.to_owned());
        }
        true
    }
}

/// The slot between the worker thread of [`warm_up`] and the UI thread. `T` is the finished device (a type parameter so
/// the state machine is tested without a GPU).
enum Warm<T> {
    /// No warm-up was started, or its result was taken.
    Idle,
    Running,
    Ready(Result<T, String>),
    /// The UI thread stopped waiting (the deadline passed, or the app is shutting down): windows make their own device,
    /// and a worker that finishes later drops what it made.
    Abandoned,
}

static WARM: Mutex<Warm<Box<Shared>>> = Mutex::new(Warm::Idle);

/// How long the windows wait for the warm-up before they stop waiting (`App::on_warm_deadline`). A healthy warm-up takes
/// about 0.3 s; the deadline only matters when a driver call hangs or the worker died.
pub const WARM_DEADLINE_MS: u32 = 4000;

/// The worker's result goes into the slot; `false` when the slot was abandoned (the caller drops `made`).
fn store<T>(slot: &Mutex<Warm<T>>, made: Result<T, String>) -> bool {
    let Ok(mut w) = slot.lock() else { return false };
    if matches!(*w, Warm::Abandoned) {
        return false;
    }
    *w = Warm::Ready(made);
    true
}

/// Windows wait while the worker runs.
fn is_running<T>(slot: &Mutex<Warm<T>>) -> bool {
    slot.lock().is_ok_and(|w| matches!(*w, Warm::Running))
}

/// Stops the wait: `true` when the worker was still running. A result already stored stays for `take`.
fn abandon<T>(slot: &Mutex<Warm<T>>) -> bool {
    let Ok(mut w) = slot.lock() else { return false };
    if matches!(*w, Warm::Running) {
        *w = Warm::Abandoned;
        return true;
    }
    false
}

/// The finished device, once. A failed warm-up gives nothing; a running, idle or abandoned slot is left as it is.
fn take<T>(slot: &Mutex<Warm<T>>) -> Option<T> {
    let mut w = slot.lock().ok()?;
    match std::mem::replace(&mut *w, Warm::Idle) {
        Warm::Ready(Ok(made)) => Some(made),
        Warm::Ready(Err(e)) => {
            log::warn!("GPU warm-up failed: {e}; making the device on the first draw");
            None
        }
        other => {
            *w = other;
            None
        }
    }
}

/// Held by the worker: writes the result, or `Err("panicked")` when the worker unwinds before it did, and tells the UI
/// thread either way.
struct Finisher<'a, T> {
    slot: &'a Mutex<Warm<T>>,
    notify: fn(),
    done: bool,
}

impl<'a, T> Finisher<'a, T> {
    fn new(slot: &'a Mutex<Warm<T>>, notify: fn()) -> Self {
        Self { slot, notify, done: false }
    }

    fn finish(mut self, made: Result<T, String>) {
        self.done = true;
        if !store(self.slot, made) {
            log::warn!("GPU warm-up finished after the windows stopped waiting: its device is dropped");
        }
        (self.notify)();
    }
}

impl<T> Drop for Finisher<'_, T> {
    fn drop(&mut self) {
        if !self.done {
            store(self.slot, Err("panicked".into()));
            (self.notify)();
        }
    }
}

/// Starts making the instance, adapter, device and pipelines on a worker thread (about 0.3 s, most of it in the driver).
/// The windows are created and laid out meanwhile; their first draw takes the result (`acquire`), and a window that
/// asks before it is ready waits ([`warming`]) and is redrawn by the `WM_APP_SYSTEM` the worker posts when it is done.
/// A warm-up that does not end in [`WARM_DEADLINE_MS`] is abandoned ([`abandon_warm_up`]).
pub fn warm_up() {
    if let Ok(mut w) = WARM.lock() {
        *w = Warm::Running;
    }
    let started = std::thread::Builder::new().name("gpu-warm".into()).spawn(|| {
        let finisher = Finisher::new(&WARM, crate::msgs::post_system);
        let made = crate::trace::timed("GPU warm-up (instance, adapter, device, pipelines)", || {
            LayerDevice::headless("dbb-shell").map(|d| Box::new(build_shared(d)))
        });
        finisher.finish(made);
    });
    if let Err(e) = started {
        log::warn!("GPU warm-up thread: {e}; the device is made on the first draw");
        if let Ok(mut w) = WARM.lock() {
            *w = Warm::Idle;
        }
    }
}

/// The warm-up is still running: a window that wants its GPU side waits for the message that ends it.
pub fn warming() -> bool {
    is_running(&WARM)
}

/// The warm-up did not end in time: windows stop waiting and make their device on the UI thread (a driver that really
/// hangs then hangs where the guard's `WM_NULL` check sees it). `true` when it was still running.
pub fn abandon_warm_up() -> bool {
    abandon(&WARM)
}

/// A swap chain for `overlay` on the shared device, making the device first when there is none (or only a lost one).
fn acquire(overlay: &OverlayTarget, size: [u32; 2]) -> Result<(Rc<Shared>, WindowSurface), String> {
    let current = CURRENT.with(|c| c.borrow().clone()).filter(|s| !s.is_lost());
    if let Some(shared) = current {
        let (surface, _) = shared.device.visual_surface(overlay, size, PresentRequest::AutoVsync)?;
        return Ok((shared, surface));
    }
    if warming() {
        return Err("the GPU is still warming up".into());
    }
    // The warm device was made without a surface: this is the first time it meets one. A surface it cannot make
    // (format, alpha mode, adapter that cannot present) sends the window to the old path with a device of its own.
    let warm = take(&WARM).and_then(|shared| {
        let shared = Rc::new(*shared);
        match shared.device.visual_surface(overlay, size, PresentRequest::AutoVsync) {
            Ok((surface, choice)) => {
                log::info!("glass GPU: present mode {:?}", choice.used);
                crate::memtrace::note_device(&shared.device.gpu.device);
                Some((shared, surface))
            }
            Err(e) => {
                log::warn!("GPU warm device cannot present to the first window: {e}; making a new device");
                None
            }
        }
    });
    let (shared, surface) = match warm {
        Some(made) => made,
        None => new_shared(overlay, size)?,
    };
    CURRENT.with(|c| *c.borrow_mut() = Some(shared.clone()));
    Ok((shared, surface))
}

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

/// The scene items made from the model, by slot. `sync` is the whole contract between the model and the scene: it
/// leaves the scene untouched (so `prepare` says "nothing to draw") when the model did not change.
#[derive(Default)]
struct Items {
    /// Overlay glass per piece (`None`: it did not fit, or is not made yet).
    glass: Vec<Option<ItemId>>,
    images: BTreeMap<Slot, (ImageId, u64)>,
    quads: BTreeMap<Slot, ItemId>,
}

impl Items {
    fn sync(&mut self, scene: &mut Scene, gpu: &Gpu, content: &Content, look: &Look, dpi: u32, canvas: [u32; 2]) {
        self.sync_glass(scene, content, look, dpi, canvas);
        self.sync_images(scene, gpu, content);
        self.sync_quads(scene, content);
    }

    fn sync_glass(&mut self, scene: &mut Scene, content: &Content, look: &Look, dpi: u32, canvas: [u32; 2]) {
        if self.glass.len() < content.pieces.len() {
            self.glass.resize(content.pieces.len(), None);
        }
        for (i, p) in content.pieces.iter().enumerate() {
            let s = Snapped::of(p.rect);
            let params = overlay_params(look, [s.w as f32, s.h as f32], p.radius, dpi, s.room(canvas));
            match (params, self.glass[i]) {
                (Some(params), Some(id)) => {
                    scene.set_glass(id, &GlassItem { centre: s.centre(), params });
                    scene.set_visible(id, true);
                }
                (Some(params), None) => {
                    let item = GlassItem { centre: s.centre(), params };
                    self.glass[i] = Some(scene.insert(i as i32, ItemKind::Glass(item)));
                }
                // Too little room around the piece (or no area): the sprite shows alone.
                (None, Some(id)) => scene.set_visible(id, false),
                (None, None) => {}
            }
        }
        for id in self.glass.drain(content.pieces.len()..).flatten() {
            scene.remove(id);
        }
    }

    fn sync_images(&mut self, scene: &mut Scene, gpu: &Gpu, content: &Content) {
        for (slot, data) in &content.images {
            let [w, h] = data.size;
            match self.images.get(slot).copied() {
                Some((_, version)) if version == data.version => {}
                Some((id, _)) => match scene.replace_image(gpu, id, &data.rgba, w, h, data.alpha) {
                    Ok(()) => {
                        self.images.insert(*slot, (id, data.version));
                    }
                    Err(e) => log::warn!("image {slot:?}: {e}"),
                },
                None => match scene.add_image(gpu, &data.rgba, w, h, data.alpha) {
                    Ok(id) => {
                        self.images.insert(*slot, (id, data.version));
                    }
                    Err(e) => log::warn!("image {slot:?}: {e}"),
                },
            }
        }
    }

    /// Quads, then the removal of the quads and images the model no longer has (quads first: the scene refuses to
    /// free an image a quad still names).
    fn sync_quads(&mut self, scene: &mut Scene, content: &Content) {
        for (slot, q) in &content.quads {
            // An image the model dropped is already gone from the quad, whatever the scene still holds.
            let image = q
                .image
                .filter(|s| content.images.contains_key(s))
                .and_then(|s| self.images.get(&s))
                .map(|(id, _)| *id);
            let quad = Quad { rect: q.rect, corner_radius_px: q.radius, fill: q.fill, image, opacity: q.opacity };
            match self.quads.get(slot) {
                Some(id) => {
                    scene.set_quad(*id, &quad);
                    scene.set_z(*id, q.z);
                }
                None => {
                    let id = scene.insert(q.z, ItemKind::Quad(quad));
                    self.quads.insert(*slot, id);
                }
            }
        }
        self.quads.retain(|slot, id| {
            let keep = content.quads.contains_key(slot);
            if !keep {
                scene.remove(*id);
            }
            keep
        });
        self.images.retain(|slot, (id, _)| {
            let keep = content.images.contains_key(slot);
            if !keep {
                if let Err(e) = scene.remove_image(*id) {
                    log::warn!("image {slot:?}: {e}");
                }
            }
            keep
        });
    }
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
}

impl Render {
    /// A swap chain in `overlay`'s visual and an empty scene, `size` window pixels.
    pub fn new(overlay: &OverlayTarget, size: [u32; 2]) -> Result<Self, String> {
        static NEXT_ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
        let size = [size[0].max(1), size[1].max(1)];
        let (shared, surface) = acquire(overlay, size)?;
        let gpu = &shared.device.gpu;
        let backdrop = gpu.target("dbb-shell overlay canvas", size[0], size[1]);
        let scene = Scene::new(gpu, &shared.pipelines, &backdrop, SceneOutput::Layer { origin: [0, 0], size, clear: clear() });
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        crate::memtrace::note_window(id, size, 0);
        Ok(Self { shared, surface, scene, backdrop, size, items: Items::default(), id })
    }

    pub fn is_lost(&self) -> bool {
        self.shared.is_lost()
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
        self.backdrop = gpu.target("dbb-shell overlay canvas", size[0], size[1]);
        self.scene.set_backdrop(&self.backdrop);
        self.scene.set_output(SceneOutput::Layer { origin: [0, 0], size, clear: clear() });
        self.size = size;
    }

    /// Copies the model into the scene. Everything the scene already has unchanged costs a comparison.
    pub fn sync(&mut self, content: &Content, look: &Look, dpi: u32) {
        let shared = self.shared.clone();
        self.items.sync(&mut self.scene, &shared.device.gpu, content, look, dpi, self.size);
        if crate::trace::enabled() {
            crate::memtrace::note_window(self.id, self.size, content.images.values().map(|i| i.rgba.len()).sum());
        }
    }

    /// Draws and presents a frame when the scene changed. Presenting is the first step of the frame tick (comp docs):
    /// the caller then sets the sprites and commits.
    pub fn present(&mut self) -> Result<Outcome, String> {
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
                wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => {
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
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        self.scene.encode_layer(&mut encoder, &view, None);
        gpu.queue.submit([encoder.finish()]);
        gpu.queue.present(frame);
        Ok(Outcome::Drawn)
    }
}

impl Drop for Render {
    fn drop(&mut self) {
        crate::memtrace::note_window_gone(self.id);
    }
}


#[cfg(test)]
mod tests {
    //! The model-to-scene contract on a headless device (no window, no desktop): what `Items::sync` puts into a real
    //! `Scene`, that it draws once and then nothing, and what the overlay layer holds. Skipped when there is no DX12
    //! adapter.

    use super::*;
    use crate::glass_window::content::QuadSpec;
    use std::sync::atomic::AtomicUsize;
    use dbb_glass::{Alpha, Fill, RectF};

    /// A top bar window at 100 %: the 37 px strip plus the 4 px film.
    const WINDOW: [u32; 2] = [1920, 41];

    struct Rig {
        gpu: Gpu,
        scene: Scene,
        items: Items,
        content: Content,
        look: Look,
    }

    fn rig() -> Option<Rig> {
        let gpu = Gpu::new(wgpu::Backends::DX12).ok()?;
        let pipelines = LayerPipelines::new(&gpu.device, &gpu.queue);
        let backdrop = gpu.target("test canvas", WINDOW[0], WINDOW[1]);
        let scene = Scene::new(&gpu, &pipelines, &backdrop, SceneOutput::Layer { origin: [0, 0], size: WINDOW, clear: clear() });
        Some(Rig { gpu, scene, items: Items::default(), content: Content::default(), look: Look::default() })
    }

    fn rect(x: f32, w: f32) -> RectF {
        RectF { x, y: 5.0, w, h: 32.0 }
    }

    impl Rig {
        fn sync(&mut self) {
            self.items.sync(&mut self.scene, &self.gpu, &self.content, &self.look, 96, WINDOW);
        }

        /// Syncs, prepares, and says whether a frame is owed.
        fn owed(&mut self) -> bool {
            self.sync();
            self.scene.prepare(&self.gpu).expect("prepare")
        }

        fn draw(&mut self) -> Vec<u8> {
            let target = self.gpu.target("test layer", WINDOW[0], WINDOW[1]);
            let view = target.create_view(&wgpu::TextureViewDescriptor::default());
            let mut enc = self.gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            self.scene.encode_layer(&mut enc, &view, None);
            self.gpu.queue.submit([enc.finish()]);
            self.gpu.read_rgba8(&target)
        }

        fn alpha(px: &[u8], x: u32, y: u32) -> u8 {
            px[((y * WINDOW[0] + x) * 4 + 3) as usize]
        }
    }

    // The warm-up slot, on local slots holding a number instead of a device.

    fn running() -> Mutex<Warm<u32>> {
        Mutex::new(Warm::Running)
    }

    #[test]
    fn a_running_warm_up_makes_windows_wait_and_a_result_ends_the_wait() {
        let slot = running();
        assert!(is_running(&slot), "windows wait while the worker runs");
        assert_eq!(take(&slot), None);
        assert!(is_running(&slot), "taking from a running warm-up leaves it running");

        assert!(store(&slot, Ok(7)));
        assert!(!is_running(&slot), "a finished warm-up ends the wait");
        assert_eq!(take(&slot), Some(7));
        assert!(matches!(*slot.lock().unwrap(), Warm::Idle), "the result is handed over once");
        assert_eq!(take(&slot), None);
    }

    #[test]
    fn a_failed_warm_up_hands_over_nothing() {
        let slot = running();
        assert!(store(&slot, Err("no adapter".into())));
        assert!(!is_running(&slot), "failed or not, the wait is over");
        assert_eq!(take(&slot), None, "no device: the window makes its own");
        assert!(matches!(*slot.lock().unwrap(), Warm::Idle));
    }

    #[test]
    fn an_abandoned_warm_up_ends_the_wait_and_drops_a_late_result() {
        let slot = running();
        assert!(abandon(&slot), "it was still running");
        assert!(!is_running(&slot), "windows stop waiting and take the synchronous path");
        assert!(!store(&slot, Ok(1)), "a worker finishing late has nowhere to put its device");
        assert!(matches!(*slot.lock().unwrap(), Warm::Abandoned));
        assert_eq!(take(&slot), None);
        assert!(matches!(*slot.lock().unwrap(), Warm::Abandoned), "taking does not undo the abandonment");
        assert!(!abandon(&slot), "nothing left to abandon");
    }

    #[test]
    fn abandoning_after_the_result_arrived_keeps_the_result() {
        let slot = running();
        assert!(store(&slot, Ok(3)));
        assert!(!abandon(&slot));
        assert_eq!(take(&slot), Some(3));
    }

    static NOTIFIED: AtomicUsize = AtomicUsize::new(0);
    fn notify() {
        NOTIFIED.fetch_add(1, Ordering::SeqCst);
    }

    #[test]
    fn the_finisher_stores_the_result_and_tells_the_ui_once() {
        let slot = running();
        let before = NOTIFIED.load(Ordering::SeqCst);
        Finisher::new(&slot, notify).finish(Ok(5));
        assert_eq!(NOTIFIED.load(Ordering::SeqCst), before + 1, "finish notifies once, its drop does not");
        assert_eq!(take(&slot), Some(5));
    }

    #[test]
    fn a_worker_that_panics_leaves_an_error_not_a_running_slot() {
        let slot = running();
        let before = NOTIFIED.load(Ordering::SeqCst);
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _finisher = Finisher::new(&slot, notify);
            panic!("driver crash");
        }));
        assert!(caught.is_err());
        assert!(!is_running(&slot), "the wait is over");
        assert!(matches!(&*slot.lock().unwrap(), Warm::Ready(Err(e)) if e == "panicked"));
        assert_eq!(NOTIFIED.load(Ordering::SeqCst), before + 1, "and the UI was told");
        assert_eq!(take(&slot), None);
    }

    #[test]
    fn a_worker_finishing_after_the_deadline_leaves_the_slot_abandoned() {
        let slot = running();
        assert!(abandon(&slot));
        Finisher::new(&slot, notify).finish(Ok(9));
        assert!(matches!(*slot.lock().unwrap(), Warm::Abandoned));
        assert_eq!(take(&slot), None);

        // A panic after the deadline does not bring the slot back to life either.
        let slot = running();
        assert!(abandon(&slot));
        drop(Finisher::new(&slot, notify));
        assert!(matches!(*slot.lock().unwrap(), Warm::Abandoned));
    }

    #[test]
    fn an_uncaptured_error_is_logged_once_per_distinct_message() {
        let seen = ErrorsOnce::default();
        assert!(seen.first_time("a"));
        assert!(!seen.first_time("a"));
        assert!(seen.first_time("b"));
        assert!(!seen.first_time("b"));
        assert!(!seen.first_time("a"));
    }

    #[test]
    fn two_islands_draw_in_one_pass_and_an_unchanged_model_draws_nothing() {
        let Some(mut rig) = rig() else {
            eprintln!("no DX12 adapter: skipped");
            return;
        };
        rig.content.set_piece(0, rect(6.0, 220.0), 16.0);
        rig.content.set_piece(1, rect(870.0, 180.0), 16.0);
        assert!(rig.owed(), "the first frame is owed");
        let stats = rig.scene.stats();
        assert_eq!((stats.passes, stats.dependent_glass, stats.textures_created), (1, 0, 0), "overlay: one pass, no blur");

        let px = rig.draw();
        assert!(Rig::alpha(&px, 116, 5) > 0, "the hairline on the top row of the left island");
        assert_eq!(&px[((20 * WINDOW[0] + 116) * 4) as usize..][..4], &[0, 0, 0, 0], "the body is DWM's: nothing drawn inside");
        assert!(Rig::alpha(&px, 116, 37) > 0, "the film under the island");
        assert_eq!(Rig::alpha(&px, 400, 20), 0, "nothing between the islands");

        // The same model again: no frame. This is the "0 presents while idle" of the milestone.
        assert!(!rig.owed());
        assert!(!rig.owed());
        // One pixel wider: a frame, rewritten in place (no texture made).
        rig.content.set_piece(0, rect(6.0, 221.0), 16.0);
        assert!(rig.owed());
        assert_eq!(rig.scene.stats().textures_created, 0);
        assert!(!rig.owed());
    }

    #[test]
    fn a_piece_without_room_has_no_overlay_and_is_not_an_error() {
        let Some(mut rig) = rig() else { return };
        // Flush with the window edge: the draw rect would leave the canvas, which the scene refuses.
        rig.content.set_piece(0, RectF { x: 0.0, y: 0.0, w: 100.0, h: 41.0 }, 16.0);
        rig.content.set_piece(1, rect(300.0, 100.0), 16.0);
        assert!(rig.owed());
        assert_eq!(rig.items.glass[0], None);
        assert!(rig.items.glass[1].is_some());
        // Back inside: the overlay appears.
        rig.content.set_piece(0, rect(6.0, 100.0), 16.0);
        assert!(rig.owed());
        assert!(rig.items.glass[0].is_some());
    }

    #[test]
    fn a_dropped_piece_leaves_the_scene() {
        let Some(mut rig) = rig() else { return };
        rig.content.set_piece(0, rect(6.0, 220.0), 16.0);
        rig.content.set_piece(1, rect(870.0, 180.0), 16.0);
        assert!(rig.owed());
        rig.content.truncate_pieces(1);
        assert!(rig.owed());
        assert_eq!(rig.items.glass.len(), 1);
        let px = rig.draw();
        assert_eq!(Rig::alpha(&px, 960, 5), 0, "the second island's hairline is gone");
    }

    #[test]
    fn images_and_quads_follow_the_model_and_go_in_the_right_order() {
        let Some(mut rig) = rig() else { return };
        let white = vec![255u8; 8 * 8 * 4];
        rig.content.set_image(0, &white, 8, 8, Alpha::Straight).unwrap();
        rig.content.set_quad(
            3,
            QuadSpec { z: 100, rect: RectF { x: 40.0, y: 10.0, w: 8.0, h: 8.0 }, radius: 2.0, fill: Fill::Solid([1.0; 4]), image: Some(0), opacity: 1.0 },
        );
        rig.content.set_piece(0, rect(6.0, 220.0), 16.0);
        assert!(rig.owed());
        let px = rig.draw();
        assert_eq!(Rig::alpha(&px, 44, 14), 255, "the icon is drawn over the glass");
        assert!(!rig.owed());

        // The icon changes: one more frame. The quad then goes, and the image with it (quad first).
        rig.content.set_image(0, &vec![0u8; 8 * 8 * 4], 8, 8, Alpha::Straight).unwrap();
        assert!(rig.owed());
        rig.content.clear_quad(3);
        rig.content.clear_image(0);
        assert!(rig.owed());
        assert!(rig.items.quads.is_empty() && rig.items.images.is_empty());
        let px = rig.draw();
        assert_eq!(Rig::alpha(&px, 44, 14), 0);
        rig.gpu.wait();
        assert_eq!(rig.gpu.error_count(), 0, "wgpu reported errors");
    }
}
