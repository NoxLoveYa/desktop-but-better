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
    atomic::{AtomicBool, AtomicU8, Ordering},
    Arc, Mutex,
};

use dbb_glass::{
    wgpu, GlassItem, Gpu, ImageId, ItemId, ItemKind, LayerPipelines, PrepareStats, Quad, RectF,
    Scene, SceneOutput,
};
use dbb_win::{
    backdrop::{
        share::FORMAT as BACKDROP_FORMAT, BackdropFrame, FrameData, GpuFrame, GpuHandles, OneShot,
    },
    comp::OverlayTarget,
    surface::{LayerDevice, PresentRequest, WindowSurface},
};

use super::content::{Content, PieceData, Slot};
use super::look::{overlay_params, Look, Snapped};
use super::refraction::{piece_params, reserve_of};

/// The device and what is built on it once.
pub struct Shared {
    device: LayerDevice,
    pipelines: LayerPipelines,
    lost: Arc<AtomicBool>,
    /// The LUID of the device's adapter (`None` when it cannot be read).
    luid: Option<i64>,
}

/// What the display-change check needs to know about the device the windows draw on.
struct Active {
    luid: Option<i64>,
    lost: Arc<AtomicBool>,
    /// The adapter the check last switched to: when the device is still not on it after the rebuild (wgpu cannot use that
    /// adapter) the same pick is not tried again.
    tried: Option<i64>,
}

impl Active {
    /// The display now picks `picked`: flags the device lost so that the windows build a new one, when that is another
    /// adapter than the device's and one not tried yet. `true` when it did.
    fn on_pick(&mut self, picked: Option<i64>) -> bool {
        if !dbb_win::gpu_pick::should_switch(self.luid, picked) || self.tried == picked {
            return false;
        }
        self.tried = picked;
        self.lost.store(true, Ordering::Release);
        true
    }
}

/// The device of the windows, for the check that runs on a pool thread (`CURRENT` is the UI thread's).
static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);
/// The one-shot timer that debounces `WM_DISPLAYCHANGE` bursts; made at the first display change.
static DISPLAY_CHECK: Mutex<Option<OneShot>> = Mutex::new(None);
/// The quiet time after the last display change before the adapter is picked again.
const DISPLAY_CHECK_DELAY_100NS: i64 = 10_000_000;

/// Tells the check which device the windows now use (keeping what it already tried).
fn track(shared: &Shared) {
    if let Ok(mut a) = ACTIVE.lock() {
        let tried = a.take().and_then(|a| a.tried);
        *a = Some(Active {
            luid: shared.luid,
            lost: shared.lost.clone(),
            tried,
        });
    }
}

/// `WM_DISPLAYCHANGE` (the UI thread): monitors came or went, so another adapter may drive them now. After a quiet second
/// a pool thread picks the adapter again ([`dbb_win::gpu_pick::display_adapter_luid`]; DXGI enumeration may wake a
/// discrete card, so never here), and a pick that is not the device's adapter makes the device be built again like after
/// a lost device. Nothing runs while the display stays as it is; a change before the first device exists changes nothing.
pub fn display_changed() {
    if !ACTIVE.lock().is_ok_and(|a| a.is_some()) {
        return;
    }
    let Ok(mut check) = DISPLAY_CHECK.lock() else {
        return;
    };
    if check.is_none() {
        match OneShot::new(recheck_adapter) {
            Ok(timer) => *check = Some(timer),
            Err(e) => {
                log::warn!("display change: no timer for the adapter check: {e}");
                return;
            }
        }
    }
    if let Some(timer) = check.as_ref() {
        timer.handle().arm(DISPLAY_CHECK_DELAY_100NS);
    }
}

/// The timer's callback (a pool thread).
fn recheck_adapter() {
    let picked = dbb_win::gpu_pick::display_adapter_luid();
    let switch = ACTIVE
        .lock()
        .ok()
        .and_then(|mut a| a.as_mut().map(|a| (a.luid, a.on_pick(picked))));
    if let Some((current, true)) = switch {
        log::warn!("display change: the monitors are now on adapter {picked:?}, the device is on {current:?}: building the device again");
        crate::memtrace::clear_device();
        crate::msgs::post_system();
    }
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
    // A pick still to come finds no device and does nothing (the timer stays: waiting for a callback here could take as
    // long as a DXGI enumeration).
    if let Ok(mut a) = ACTIVE.lock() {
        *a = None;
    }
    if let Some(timer) = DISPLAY_CHECK
        .lock()
        .ok()
        .as_ref()
        .and_then(|c| c.as_ref().map(OneShot::handle))
    {
        timer.disarm();
    }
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
    gpu.device
        .on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            let message = error.to_string();
            if seen.first_time(&message) {
                log::error!("wgpu validation/device error: {message}");
            }
        }));
    log::info!("glass GPU: {} ({:?})", gpu.info.name, gpu.info.backend);
    let pipelines = crate::trace::timed("LayerPipelines::new", || {
        LayerPipelines::new(&gpu.device, &gpu.queue)
    });
    crate::memtrace::snap("after the pipelines");
    let luid = dbb_win::gpu_pick::wgpu_luid(&device.adapter);
    Shared {
        device,
        pipelines,
        lost,
        luid,
    }
}

/// The device made from the first window's visual, on the calling thread: the way after a lost device, and when the
/// warm-up failed.
fn new_shared(
    overlay: &OverlayTarget,
    size: [u32; 2],
) -> Result<(Rc<Shared>, WindowSurface), String> {
    let (device, surface, choice) =
        crate::trace::timed("GPU instance + adapter + device + first surface", || {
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
        let Ok(mut seen) = self.0.lock() else {
            return true;
        };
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
    /// The UI is leaving (the warm-up was stuck, or the app is shutting down): a worker that finishes later drops what it
    /// made.
    Abandoned,
    /// The warm-up failed and its retries are used up: no device is made on the UI thread, the app leaves
    /// ([`warm_failed`]).
    Failed,
}

static WARM: Mutex<Warm<Box<Shared>>> = Mutex::new(Warm::Idle);

/// How many times a failed warm-up is started again on the worker thread before the UI gives up.
const WARM_RETRIES: u8 = 1;
static WARM_RETRIES_LEFT: AtomicU8 = AtomicU8::new(WARM_RETRIES);

/// A warm-up that runs this long is slow (`App::on_warm_deadline`): it is logged once and the windows keep waiting off
/// the UI thread. A healthy warm-up takes about 0.3 s; a cold driver cache took 17.5 s once. The guard keeps the Windows
/// taskbar meanwhile: it hides it only when a bar is visible (docs/shell-design.md 3.7).
pub const WARM_SLOW_MS: u32 = 4000;

/// A warm-up that runs this long is stuck, not slow: the UI leaves with an error exit and the guard starts a new one or
/// gives up and restores the taskbar.
pub const WARM_FATAL_MS: u32 = 60_000;
const _: () = assert!(WARM_SLOW_MS < WARM_FATAL_MS);

/// What the warm-up's deadline timer does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarmStep {
    /// The warm-up ended: nothing to do.
    Over,
    /// Still running at [`WARM_SLOW_MS`]: log it, check again in `rearm_ms`.
    Slow { rearm_ms: u32 },
    /// Still running at [`WARM_FATAL_MS`]: leave with an error.
    Fatal,
}

/// The deadline timer fired. `slow_seen`: the first deadline passed already.
pub fn warm_step(running: bool, slow_seen: bool) -> WarmStep {
    match (running, slow_seen) {
        (false, _) => WarmStep::Over,
        (true, false) => WarmStep::Slow {
            rearm_ms: WARM_FATAL_MS - WARM_SLOW_MS,
        },
        (true, true) => WarmStep::Fatal,
    }
}

/// The machine slept or woke while the warm-up ran: the time it slept is not the warm-up's, so the deadlines start over
/// (`Some(first deadline)` while it runs). Without it a sleep during a slow start ends the UI at the resume.
pub fn warm_restart(running: bool) -> Option<u32> {
    running.then_some(WARM_SLOW_MS)
}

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

/// The finished device, once. A failed warm-up gives nothing and stays in the slot for [`failure`]; a running, idle,
/// abandoned or failed slot is left as it is.
fn take<T>(slot: &Mutex<Warm<T>>) -> Option<T> {
    let mut w = slot.lock().ok()?;
    match std::mem::replace(&mut *w, Warm::Idle) {
        Warm::Ready(Ok(made)) => Some(made),
        other => {
            *w = other;
            None
        }
    }
}

/// What a failed warm-up asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarmFailure {
    /// No failure to handle.
    None,
    /// The slot is `Running` again: the caller starts the worker once more.
    Retried,
    /// Retries used up: the slot stays `Failed`.
    Failed,
}

/// Handles a failed result (`Ready(Err)`, a worker that errored, panicked or never started): a retry while `retries`
/// lasts, else `Failed`. A UI thread never builds the device itself: that is the very call that can block for 20 s.
fn failure<T>(slot: &Mutex<Warm<T>>, retries: &AtomicU8) -> WarmFailure {
    let Ok(mut w) = slot.lock() else {
        return WarmFailure::None;
    };
    match &*w {
        Warm::Ready(Err(e)) => {
            let left = retries.load(Ordering::SeqCst);
            if left > 0 {
                retries.store(left - 1, Ordering::SeqCst);
                log::warn!("GPU warm-up failed: {e}; starting it again");
                *w = Warm::Running;
                WarmFailure::Retried
            } else {
                log::error!("GPU warm-up failed again: {e}; the UI leaves");
                *w = Warm::Failed;
                WarmFailure::Failed
            }
        }
        Warm::Failed => WarmFailure::Failed,
        _ => WarmFailure::None,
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
        Self {
            slot,
            notify,
            done: false,
        }
    }

    fn finish(mut self, made: Result<T, String>) {
        self.done = true;
        if !store(self.slot, made) {
            log::warn!("GPU warm-up finished after the UI stopped waiting: its device is dropped");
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
/// A warm-up never makes the UI thread call the driver: it is waited for off-thread ([`warm_step`]) and abandoned
/// ([`abandon_warm_up`]) only when the UI leaves because it is stuck. One that fails (an error, a panic, no thread) is
/// started once more ([`failure`]); the second failure ends the UI too ([`warm_failed`]).
pub fn warm_up() {
    if let Ok(mut w) = WARM.lock() {
        *w = Warm::Running;
    }
    start_worker();
}

/// The worker thread of a warm-up whose slot is `Running`. A thread that cannot start is a failed warm-up.
fn start_worker() {
    let started = std::thread::Builder::new()
        .name("gpu-warm".into())
        .spawn(|| {
            let finisher = Finisher::new(&WARM, crate::msgs::post_system);
            let made =
                crate::trace::timed("GPU warm-up (instance, adapter, device, pipelines)", || {
                    LayerDevice::headless("dbb-shell").map(|d| Box::new(build_shared(d)))
                });
            finisher.finish(made);
        });
    if let Err(e) = started {
        store(&WARM, Err(format!("thread: {e}")));
        crate::msgs::post_system();
    }
}

/// The warm-up is still running: a window that wants its GPU side waits for the message that ends it.
pub fn warming() -> bool {
    is_running(&WARM)
}

/// A failed warm-up not handled yet, or one handled without a retry left.
fn has_failed<T>(slot: &Mutex<Warm<T>>) -> bool {
    slot.lock()
        .is_ok_and(|w| matches!(*w, Warm::Ready(Err(_)) | Warm::Failed))
}

/// `App::on_system`: a failed warm-up is started again once on the worker ([`WarmFailure::Retried`]); the second failure
/// is [`WarmFailure::Failed`], and the app leaves.
pub fn settle_warm_failure() -> WarmFailure {
    let outcome = failure(&WARM, &WARM_RETRIES_LEFT);
    if outcome == WarmFailure::Retried {
        start_worker();
    }
    outcome
}

/// The warm-up is stuck and the UI is leaving: a worker that finishes later drops what it made. `true` when it was still
/// running.
pub fn abandon_warm_up() -> bool {
    abandon(&WARM)
}

/// A swap chain for `overlay` on the shared device, making the device first when there is none (or only a lost one).
fn acquire(overlay: &OverlayTarget, size: [u32; 2]) -> Result<(Rc<Shared>, WindowSurface), String> {
    let current = CURRENT
        .with(|c| c.borrow().clone())
        .filter(|s| !s.is_lost());
    if let Some(shared) = current {
        let (surface, _) =
            shared
                .device
                .visual_surface(overlay, size, PresentRequest::AutoVsync)?;
        return Ok((shared, surface));
    }
    if warming() {
        return Err("the GPU is still warming up".into());
    }
    // A failed warm-up is never replaced by a device made on this thread (that call can block for 20 s): the app starts
    // it again, or leaves (`settle_warm_failure`, from the `WM_APP_SYSTEM` the worker posts).
    if has_failed(&WARM) {
        return Err("the GPU warm-up failed".into());
    }
    // The warm device was made without a surface: this is the first time it meets one. A surface it cannot make
    // (format, alpha mode, adapter that cannot present) sends the window to the old path with a device of its own.
    let warm = take(&WARM).and_then(|shared| {
        let shared = Rc::new(*shared);
        match shared
            .device
            .visual_surface(overlay, size, PresentRequest::AutoVsync)
        {
            Ok((surface, choice)) => {
                log::info!("glass GPU: present mode {:?}", choice.used);
                crate::memtrace::note_device(&shared.device.gpu.device);
                Some((shared, surface))
            }
            Err(e) => {
                log::warn!(
                    "GPU warm device cannot present to the first window: {e}; making a new device"
                );
                None
            }
        }
    });
    let (shared, surface) = match warm {
        Some(made) => made,
        None => new_shared(overlay, size)?,
    };
    track(&shared);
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

/// Where the model is drawn: a window of `window` px, and in refraction the canvas reaches `grow` px beyond it on every side
/// (`None` in option B, where the canvas is the window).
#[derive(Clone, Copy, Debug)]
struct Canvas {
    window: [u32; 2],
    grow: Option<u32>,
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
    /// `window`: the size of the window (the layer). `grow`: `None` in option B, where the canvas is the window and the
    /// glass is overlay-only; `Some(g)` in refraction, where the canvas is the window grown by `g` on every side and
    /// everything the model places (glass, quads) moves by `(g, g)` into canvas coordinates.
    fn sync(
        &mut self,
        scene: &mut Scene,
        gpu: &Gpu,
        content: &Content,
        look: &Look,
        dpi: u32,
        canvas: Canvas,
    ) {
        self.sync_glass(scene, content, look, dpi, canvas.window, canvas.grow);
        self.sync_images(scene, gpu, content);
        self.sync_quads(scene, content, canvas.grow.map_or(0.0, |g| g as f32));
    }

    /// Removes every glass item: the next `sync` makes them again as the other kind (overlay-only or full glass).
    fn reset_glass(&mut self, scene: &mut Scene) {
        for id in self.glass.drain(..).flatten() {
            scene.remove(id);
        }
    }

    fn sync_glass(
        &mut self,
        scene: &mut Scene,
        content: &Content,
        look: &Look,
        dpi: u32,
        window: [u32; 2],
        grow: Option<u32>,
    ) {
        if self.glass.len() < content.pieces.len() {
            self.glass.resize(content.pieces.len(), None);
        }
        let off = grow.map_or(0, |g| g as i32);
        for (i, p) in content.pieces.iter().enumerate() {
            let s = Snapped::of(p.rect);
            // The room to the edge of the canvas: the window's own, plus the growth in refraction.
            let room = s.room(window) + off;
            let size = [s.w as f32, s.h as f32];
            let c = s.centre();
            let centre = [c[0] + off, c[1] + off];
            let (params, reserve) = match grow {
                // A flat panel has no edge for an overlay to draw: the sprite shows alone.
                None if p.flat => (None, None),
                None => (overlay_params(look, size, p.radius, dpi, room), None),
                Some(_) => {
                    // The snapped piece: the glass edges fall on whole pixels, as the overlay's do.
                    let snapped = PieceData {
                        rect: RectF {
                            x: s.left as f32,
                            y: s.top as f32,
                            w: size[0],
                            h: size[1],
                        },
                        ..*p
                    };
                    (
                        piece_params(look, &snapped, dpi, room),
                        reserve_of(look, &snapped, dpi, room),
                    )
                }
            };
            match (params, self.glass[i]) {
                (Some(params), Some(id)) => {
                    scene.set_glass(id, &GlassItem { centre, params });
                    scene.set_reads_backdrop(id, p.reads_backdrop);
                    scene.set_visible(id, true);
                    if let Some(reserve) = reserve {
                        scene.reserve_glass(id, reserve);
                    }
                }
                (Some(params), None) => {
                    let id = scene.insert(i as i32, ItemKind::Glass(GlassItem { centre, params }));
                    scene.set_reads_backdrop(id, p.reads_backdrop);
                    if let Some(reserve) = reserve {
                        scene.reserve_glass(id, reserve);
                    }
                    self.glass[i] = Some(id);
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
    fn sync_quads(&mut self, scene: &mut Scene, content: &Content, off: f32) {
        for (slot, q) in &content.quads {
            // An image the model dropped is already gone from the quad, whatever the scene still holds.
            let image = q
                .image
                .filter(|s| content.images.contains_key(s))
                .and_then(|s| self.images.get(&s))
                .map(|(id, _)| *id);
            let rect = RectF {
                x: q.rect.x + off,
                y: q.rect.y + off,
                ..q.rect
            };
            let quad = Quad {
                rect,
                corner_radius_px: q.radius,
                fill: q.fill,
                image,
                opacity: q.opacity,
            };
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
}

const READ_WAITING: u8 = 0;
const READ_MAPPED: u8 = 1;
const READ_FAILED: u8 = 2;

/// One rectangle of a read: where it is in the canvas and in the buffer.
struct ReadPart {
    origin: [u32; 2],
    w: u32,
    h: u32,
    /// Byte offset in the buffer.
    offset: u64,
    /// Bytes per row in the buffer (a multiple of 256).
    padded: u32,
}

impl ReadPart {
    /// The rectangle's pixels, BGRA, tightly packed.
    fn pixels(&self, mapped: &[u8]) -> Vec<u8> {
        let row = (self.w * 4) as usize;
        let start = self.offset as usize;
        let mut out = Vec::with_capacity(row * self.h as usize);
        for r in 0..self.h as usize {
            let at = start + r * self.padded as usize;
            out.extend_from_slice(&mapped[at..at + row]);
        }
        out
    }
}

/// A read of canvas rectangles into a buffer, mapped asynchronously.
struct Readback {
    buffer: wgpu::Buffer,
    parts: Vec<ReadPart>,
    state: Arc<AtomicU8>,
    epoch: u64,
}

/// At least one rectangle `[x, y, w, h]`, every one non-empty and inside a texture of `size`.
fn rects_fit(rects: &[[i32; 4]], size: [u32; 2]) -> bool {
    let (cw, ch) = (size[0] as i32, size[1] as i32);
    !rects.is_empty()
        && rects
            .iter()
            .all(|&[x, y, w, h]| x >= 0 && y >= 0 && w >= 1 && h >= 1 && x + w <= cw && y + h <= ch)
}

/// Copies `rects` (`[x, y, w, h]`, all inside `texture`) into one buffer in one submit and asks for it to be mapped,
/// without waiting. `spare` is a buffer of an earlier read to use again when it is big enough (taken only then).
/// `None` for no rectangle or one outside the texture.
fn begin_read(
    gpu: &Gpu,
    texture: &wgpu::Texture,
    rects: &[[i32; 4]],
    spare: &mut Option<wgpu::Buffer>,
    epoch: u64,
) -> Option<Readback> {
    if !rects_fit(rects, [texture.width(), texture.height()]) {
        return None;
    }
    let mut parts = Vec::with_capacity(rects.len());
    let mut total = 0u64;
    for &[x, y, w, h] in rects {
        let padded = (w as u32 * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        // Rows are padded to 256 bytes, so every part starts on the alignment the copy needs.
        parts.push(ReadPart {
            origin: [x as u32, y as u32],
            w: w as u32,
            h: h as u32,
            offset: total,
            padded,
        });
        total += u64::from(padded) * h as u64;
    }
    let buffer = match spare.take() {
        Some(b) if b.size() >= total => b,
        _ => gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("luma readback"),
            size: total,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        }),
    };
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    for p in &parts {
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: p.origin[0],
                    y: p.origin[1],
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: p.offset,
                    bytes_per_row: Some(p.padded),
                    rows_per_image: Some(p.h),
                },
            },
            wgpu::Extent3d {
                width: p.w,
                height: p.h,
                depth_or_array_layers: 1,
            },
        );
    }
    gpu.queue.submit([encoder.finish()]);
    let state = Arc::new(AtomicU8::new(READ_WAITING));
    let done = state.clone();
    buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        done.store(
            if r.is_ok() { READ_MAPPED } else { READ_FAILED },
            Ordering::Release,
        );
    });
    Some(Readback {
        buffer,
        parts,
        state,
        epoch,
    })
}

/// What a look at a read found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReadLook {
    Waiting,
    Ready,
    Failed,
}

/// Lets wgpu run the callbacks that are due (`PollType::Poll`: it never waits) and says how the read stands.
fn look_at_read(gpu: &Gpu, rb: &Readback) -> ReadLook {
    let _ = gpu.device.poll(wgpu::PollType::Poll);
    match rb.state.load(Ordering::Acquire) {
        READ_WAITING => ReadLook::Waiting,
        READ_MAPPED => ReadLook::Ready,
        _ => ReadLook::Failed,
    }
}

/// The pixels of a mapped read, and its buffer, unmapped, for the next read.
fn finish_read(rb: Readback) -> Option<(Vec<Vec<u8>>, wgpu::Buffer)> {
    let mapped = rb.buffer.slice(..).get_mapped_range().ok()?;
    let out = rb.parts.iter().map(|p| p.pixels(&mapped)).collect();
    drop(mapped);
    rb.buffer.unmap();
    Some((out, rb.buffer))
}

/// What [`Render::poll_readback`] found.
#[derive(Debug)]
pub enum ReadState {
    /// No read in flight (or it went stale or failed).
    Idle,
    /// The GPU has not finished it yet.
    Waiting,
    /// The pixels of every rectangle, in the order asked.
    Done(Vec<Vec<u8>>),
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
        })
    }

    pub fn is_lost(&self) -> bool {
        self.shared.is_lost()
    }

    /// This render draws full glass over a live backdrop.
    pub fn refracting(&self) -> bool {
        self.refraction.is_some()
    }

    /// The device a backdrop source imports its textures into.
    pub fn gpu_handles(&self) -> GpuHandles {
        GpuHandles {
            device: self.shared.device.gpu.device.clone(),
        }
    }

    /// What the last `present` prepared (allocation counters, passes): tests and the log.
    pub fn stats(&self) -> PrepareStats {
        self.scene.stats()
    }

    /// The present mode of the swap chain now.
    pub fn present_mode(&self) -> wgpu::PresentMode {
        self.surface.config.present_mode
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

    /// Copies the pending ring frame into the backdrop texture now, in a submit of its own: for what reads the texture
    /// before the next frame is drawn.
    fn flush_pending(&mut self) {
        let Some((copy, held)) = self.record_pending() else {
            return;
        };
        self.shared.device.gpu.queue.submit([copy]);
        drop(held);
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
        self.flush_pending();
        let gpu = &self.shared.device.gpu;
        self.readback = begin_read(
            gpu,
            &self.backdrop,
            rects,
            &mut self.read_buffer,
            self.epoch,
        );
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
        self.scene.encode_layer(&mut encoder, &view, None);
        // The backdrop copy first, in the same submit as the draw that reads it, but in its own command buffer.
        let (mut buffers, held) = match self.record_pending() {
            Some((copy, held)) => (vec![copy], Some(held)),
            None => (Vec::new(), None),
        };
        buffers.push(encoder.finish());
        gpu.queue.submit(buffers);
        drop(held);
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
mod tests;
