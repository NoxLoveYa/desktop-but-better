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
mod tests {
    //! The model-to-scene contract on a headless device (no window, no desktop): what `Items::sync` puts into a real
    //! `Scene`, that it draws once and then nothing, and what the overlay layer holds. Skipped when there is no DX12
    //! adapter.

    use super::*;
    use crate::glass_window::content::QuadSpec;
    use dbb_glass::{Alpha, Fill, RectF};
    use std::sync::atomic::AtomicUsize;

    /// A top bar window at 100 %: the 37 px strip plus the 4 px film.
    const WINDOW: [u32; 2] = [1920, 41];

    struct Rig {
        gpu: Gpu,
        scene: Scene,
        items: Items,
        content: Content,
        look: Look,
        window: [u32; 2],
        grow: Option<u32>,
    }

    fn rig() -> Option<Rig> {
        rig_sized(WINDOW, None)
    }

    /// A rig for a window of `window` px; with `grow` the canvas is the window grown by it on every side (refraction).
    fn rig_sized(window: [u32; 2], grow: Option<u32>) -> Option<Rig> {
        let gpu = Gpu::new(wgpu::Backends::DX12).ok()?;
        let pipelines = LayerPipelines::new(&gpu.device, &gpu.queue);
        let g = grow.unwrap_or(0);
        let backdrop = gpu.target("test canvas", window[0] + 2 * g, window[1] + 2 * g);
        if grow.is_some() {
            // A refraction canvas holds the backdrop: mid grey, opaque.
            let grey = vec![128u8; ((window[0] + 2 * g) * (window[1] + 2 * g) * 4) as usize];
            gpu.queue.write_texture(
                backdrop.as_image_copy(),
                &grey,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some((window[0] + 2 * g) * 4),
                    rows_per_image: Some(window[1] + 2 * g),
                },
                wgpu::Extent3d {
                    width: window[0] + 2 * g,
                    height: window[1] + 2 * g,
                    depth_or_array_layers: 1,
                },
            );
        }
        let output = SceneOutput::Layer {
            origin: [g as i32; 2],
            size: window,
            clear: clear(),
        };
        let scene = Scene::new(&gpu, &pipelines, &backdrop, output);
        Some(Rig {
            gpu,
            scene,
            items: Items::default(),
            content: Content::default(),
            look: Look::default(),
            window,
            grow,
        })
    }

    fn rect(x: f32, w: f32) -> RectF {
        RectF {
            x,
            y: 5.0,
            w,
            h: 32.0,
        }
    }

    impl Rig {
        fn sync(&mut self) {
            let canvas = Canvas {
                window: self.window,
                grow: self.grow,
            };
            self.items.sync(
                &mut self.scene,
                &self.gpu,
                &self.content,
                &self.look,
                96,
                canvas,
            );
        }

        /// Syncs, prepares, and says whether a frame is owed.
        fn owed(&mut self) -> bool {
            self.sync();
            self.scene.prepare(&self.gpu).expect("prepare")
        }

        fn draw(&mut self) -> Vec<u8> {
            let target = self
                .gpu
                .target("test layer", self.window[0], self.window[1]);
            let view = target.create_view(&wgpu::TextureViewDescriptor::default());
            let mut enc = self
                .gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            self.scene.encode_layer(&mut enc, &view, None);
            self.gpu.queue.submit([enc.finish()]);
            self.gpu.read_rgba8(&target)
        }

        fn alpha(px: &[u8], x: u32, y: u32) -> u8 {
            px[((y * WINDOW[0] + x) * 4 + 3) as usize]
        }
    }

    // The luma read: no waiting, every rectangle in one buffer.

    /// A texture whose texel `(x, y)` is `[x, y, 7, 255]`.
    fn gradient(gpu: &Gpu, w: u32, h: u32) -> wgpu::Texture {
        let texture = gpu.backdrop_texture("test backdrop", w, h, BACKDROP_FORMAT);
        let mut data = Vec::new();
        for y in 0..h {
            for x in 0..w {
                data.extend_from_slice(&[x as u8, y as u8, 7, 255]);
            }
        }
        gpu.queue.write_texture(
            texture.as_image_copy(),
            &data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        texture
    }

    /// Looks (never waits) until the read is ready; the bound only keeps a broken driver from hanging the test.
    fn collect(gpu: &Gpu, rb: Readback) -> Option<(Vec<Vec<u8>>, wgpu::Buffer)> {
        for _ in 0..200_000 {
            match look_at_read(gpu, &rb) {
                ReadLook::Waiting => std::thread::yield_now(),
                ReadLook::Ready => return finish_read(rb),
                ReadLook::Failed => return None,
            }
        }
        panic!("the read never finished");
    }

    #[test]
    fn one_read_copies_every_rectangle_and_is_collected_without_waiting() {
        let Ok(gpu) = Gpu::new(wgpu::Backends::DX12) else {
            eprintln!("no DX12 adapter: skipped");
            return;
        };
        let texture = gradient(&gpu, 80, 60);
        let mut spare = None;
        // Two rectangles of different widths (different padded rows) in one buffer.
        let rb = begin_read(
            &gpu,
            &texture,
            &[[2, 3, 5, 4], [10, 20, 40, 2]],
            &mut spare,
            7,
        )
        .expect("inside the texture");
        assert_eq!(rb.epoch, 7);
        let (pixels, buffer) = collect(&gpu, rb).expect("mapped");
        assert_eq!(pixels.len(), 2);
        assert_eq!(pixels[0].len(), 5 * 4 * 4);
        assert_eq!(
            &pixels[0][..4],
            &[2, 3, 7, 255],
            "the first texel of the first rectangle"
        );
        assert_eq!(
            &pixels[0][(5 + 4) * 4..][..4],
            &[6, 4, 7, 255],
            "row 1, column 4"
        );
        assert_eq!(pixels[1].len(), 40 * 2 * 4);
        assert_eq!(
            &pixels[1][..4],
            &[10, 20, 7, 255],
            "the second rectangle starts where its own rows do"
        );
        assert_eq!(
            &pixels[1][(40 + 39) * 4..][..4],
            &[49, 21, 7, 255],
            "its last texel"
        );

        // The buffer is used again by the next read of the same size or smaller, and not by a bigger one.
        let size = buffer.size();
        spare = Some(buffer);
        let again = begin_read(&gpu, &texture, &[[0, 0, 3, 3]], &mut spare, 8).expect("inside");
        assert!(
            spare.is_none() && again.buffer.size() == size,
            "the spare buffer was reused"
        );
        let (_, buffer) = collect(&gpu, again).expect("mapped");
        spare = Some(buffer);
        let bigger = begin_read(&gpu, &texture, &[[0, 0, 80, 60]], &mut spare, 9).expect("inside");
        assert!(
            bigger.buffer.size() > size,
            "a bigger read makes a bigger buffer"
        );
    }

    #[test]
    fn a_read_outside_the_texture_or_without_rectangles_starts_nothing() {
        let Ok(gpu) = Gpu::new(wgpu::Backends::DX12) else {
            eprintln!("no DX12 adapter: skipped");
            return;
        };
        let texture = gradient(&gpu, 80, 60);
        let mut spare = None;
        assert!(begin_read(&gpu, &texture, &[], &mut spare, 0).is_none());
        for bad in [[-1, 0, 5, 5], [0, 0, 0, 5], [76, 0, 5, 5], [0, 58, 5, 5]] {
            assert!(
                begin_read(&gpu, &texture, &[[0, 0, 5, 5], bad], &mut spare, 0).is_none(),
                "{bad:?}"
            );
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
        assert!(
            is_running(&slot),
            "taking from a running warm-up leaves it running"
        );

        assert!(store(&slot, Ok(7)));
        assert!(!is_running(&slot), "a finished warm-up ends the wait");
        assert_eq!(take(&slot), Some(7));
        assert!(
            matches!(*slot.lock().unwrap(), Warm::Idle),
            "the result is handed over once"
        );
        assert_eq!(take(&slot), None);
    }

    #[test]
    fn a_failed_warm_up_is_retried_once_then_fails_and_never_hands_over_a_device() {
        let slot = running();
        let retries = AtomicU8::new(1);
        assert_eq!(
            failure(&slot, &retries),
            WarmFailure::None,
            "running: nothing failed"
        );
        assert!(store(&slot, Err("no adapter".into())));
        assert!(!is_running(&slot), "failed or not, the wait is over");
        assert!(
            has_failed(&slot),
            "windows do not build a device of their own meanwhile"
        );
        assert_eq!(take(&slot), None, "no device handed over");
        assert!(has_failed(&slot), "take leaves the failure for the app");

        assert_eq!(failure(&slot, &retries), WarmFailure::Retried);
        assert!(is_running(&slot), "the worker runs again: windows wait");
        assert_eq!(
            failure(&slot, &retries),
            WarmFailure::None,
            "one retry per failure"
        );

        assert!(store(&slot, Err("no adapter".into())));
        assert_eq!(
            failure(&slot, &retries),
            WarmFailure::Failed,
            "the second failure ends the UI"
        );
        assert!(has_failed(&slot) && !is_running(&slot));
        assert_eq!(
            failure(&slot, &retries),
            WarmFailure::Failed,
            "and stays failed"
        );
        assert_eq!(take(&slot), None);
    }

    #[test]
    fn a_retried_warm_up_that_succeeds_hands_over_its_device() {
        let slot = running();
        let retries = AtomicU8::new(1);
        assert!(store(&slot, Err("driver".into())));
        assert_eq!(failure(&slot, &retries), WarmFailure::Retried);
        assert!(store(&slot, Ok(4)));
        assert!(!has_failed(&slot));
        assert_eq!(take(&slot), Some(4));
    }

    #[test]
    fn the_deadlines_start_over_when_the_machine_sleeps_or_wakes_during_a_warm_up() {
        assert_eq!(warm_restart(true), Some(WARM_SLOW_MS));
        assert_eq!(
            warm_restart(false),
            None,
            "nothing to restart once it ended"
        );
    }

    #[test]
    fn a_slow_warm_up_is_waited_for_then_stuck_ends_the_ui_and_a_finished_one_is_left_alone() {
        // The first deadline of a start with a cold driver cache: log it, keep waiting for the rest of the 60 s.
        assert_eq!(
            warm_step(true, false),
            WarmStep::Slow {
                rearm_ms: WARM_FATAL_MS - WARM_SLOW_MS
            }
        );
        // The second: stuck. Never "build the device on the UI thread": the only ways out are the result or the exit.
        assert_eq!(warm_step(true, true), WarmStep::Fatal);
        // Finished at any point (even right before the timer fired): nothing happens.
        assert_eq!(warm_step(false, false), WarmStep::Over);
        assert_eq!(warm_step(false, true), WarmStep::Over);
    }

    #[test]
    fn a_slow_result_is_still_taken_after_the_slow_deadline() {
        // 17.5 s on the worker: the wait is not abandoned at the first deadline, so the device is used.
        let slot = running();
        assert!(is_running(&slot), "still waiting after the slow deadline");
        assert!(store(&slot, Ok(7)));
        assert!(!is_running(&slot));
        assert_eq!(take(&slot), Some(7));
    }

    #[test]
    fn an_abandoned_warm_up_ends_the_wait_and_drops_a_late_result() {
        let slot = running();
        assert!(abandon(&slot), "it was still running");
        assert!(
            !is_running(&slot),
            "windows stop waiting and take the synchronous path"
        );
        assert!(
            !store(&slot, Ok(1)),
            "a worker finishing late has nowhere to put its device"
        );
        assert!(matches!(*slot.lock().unwrap(), Warm::Abandoned));
        assert_eq!(take(&slot), None);
        assert!(
            matches!(*slot.lock().unwrap(), Warm::Abandoned),
            "taking does not undo the abandonment"
        );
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
        assert_eq!(
            NOTIFIED.load(Ordering::SeqCst),
            before + 1,
            "finish notifies once, its drop does not"
        );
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
        assert_eq!(
            NOTIFIED.load(Ordering::SeqCst),
            before + 1,
            "and the UI was told"
        );
        assert_eq!(take(&slot), None);
        assert!(has_failed(&slot), "a panic is a failed warm-up");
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
    fn a_display_change_flags_the_device_lost_only_for_another_known_adapter_not_tried_before() {
        let lost = Arc::new(AtomicBool::new(false));
        let mut active = Active {
            luid: Some(1),
            lost: lost.clone(),
            tried: None,
        };
        assert!(
            !active.on_pick(Some(1)),
            "the monitors are on the device's adapter"
        );
        assert!(
            !active.on_pick(None),
            "nothing drives the monitors: keep the device"
        );
        assert!(!lost.load(Ordering::Acquire));
        assert!(
            active.on_pick(Some(2)),
            "the monitors moved to another card"
        );
        assert!(
            lost.load(Ordering::Acquire),
            "the windows build a new device"
        );
        // The rebuilt device (tracked again with what was tried) is still on adapter 1: wgpu cannot use adapter 2.
        let lost = Arc::new(AtomicBool::new(false));
        let mut again = Active {
            luid: Some(1),
            lost: lost.clone(),
            tried: active.tried,
        };
        assert!(!again.on_pick(Some(2)), "the same pick is not tried twice");
        assert!(again.on_pick(Some(3)), "a different pick is");
        assert!(lost.load(Ordering::Acquire));
        // A device whose adapter is unknown is never replaced.
        let mut unknown = Active {
            luid: None,
            lost: Arc::new(AtomicBool::new(false)),
            tried: None,
        };
        assert!(!unknown.on_pick(Some(2)));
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
        assert_eq!(
            (stats.passes, stats.dependent_glass, stats.textures_created),
            (1, 0, 0),
            "overlay: one pass, no blur"
        );

        let px = rig.draw();
        assert!(
            Rig::alpha(&px, 116, 5) > 0,
            "the hairline on the top row of the left island"
        );
        assert_eq!(
            &px[((20 * WINDOW[0] + 116) * 4) as usize..][..4],
            &[0, 0, 0, 0],
            "the body is DWM's: nothing drawn inside"
        );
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
        rig.content.set_piece(
            0,
            RectF {
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 41.0,
            },
            16.0,
        );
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
    fn a_flat_piece_draws_no_edge_even_flush_with_the_window_and_a_plate_beside_it_still_does() {
        let Some(mut rig) = rig() else { return };
        // The top bar's strip: the whole window, square. Its sprite is the glass; the overlay has nothing to add.
        let whole = RectF {
            x: 0.0,
            y: 0.0,
            w: WINDOW[0] as f32,
            h: WINDOW[1] as f32,
        };
        rig.content.set_piece(0, whole, 0.0);
        assert!(rig.content.set_piece_flat(0, true));
        // A plate inside it is normal glass.
        rig.content.set_piece(
            1,
            RectF {
                x: 100.0,
                y: 6.0,
                w: 120.0,
                h: 28.0,
            },
            14.0,
        );
        assert!(rig.owed());
        assert_eq!(rig.items.glass[0], None, "no overlay for a flat piece");
        assert!(rig.items.glass[1].is_some(), "the plate keeps its rim");
        let px = rig.draw();
        for (x, y) in [
            (0, 0),
            (WINDOW[0] - 1, 0),
            (0, WINDOW[1] - 1),
            (WINDOW[0] - 1, WINDOW[1] - 1),
            (500, 0),
            (500, WINDOW[1] - 1),
        ] {
            assert_eq!(
                Rig::alpha(&px, x, y),
                0,
                "nothing at the edge of the strip, ({x}, {y})"
            );
        }
        assert!(Rig::alpha(&px, 160, 6) > 0, "the plate's hairline");
        // Back to normal glass: flush with the window it has no room, as before.
        assert!(rig.content.set_piece_flat(0, false));
        rig.owed();
        assert_eq!(rig.items.glass[0], None);
        // The flat flag is not reset by moving the piece.
        assert!(rig.content.set_piece_flat(0, true));
        rig.content.set_piece(
            0,
            RectF {
                w: whole.w - 1.0,
                ..whole
            },
            0.0,
        );
        assert!(rig.content.pieces[0].flat);
    }

    /// The top bar's glass pieces as the bar makes them: the strip when `strip` (flat, the whole window), then a plate for
    /// every element (the hover rectangles of the real layout, all toggles on, drawn in as `compose::plates` does).
    fn top_bar_pieces(strip: bool) -> Vec<(RectF, f32, bool)> {
        use crate::top_bar::compose::{self, Inputs, Measure};
        use crate::top_bar::tray_row::TrayRow;
        use dbb_win::{glyph::Glyph, text::TextStyle};

        struct Ruler;
        impl Measure for Ruler {
            fn image(&self, text: &str, _: TextStyle) -> Option<[i32; 2]> {
                (!text.is_empty()).then(|| [7 * text.chars().count() as i32 + 4, 21])
            }
        }
        let inputs = Inputs {
            window_w: TOP_BAR[0] as i32,
            strip_h: TOP_BAR[1] as i32,
            dpi: 96,
            name: Some("Finder".into()),
            title: Some("Documents".into()),
            clock: "Fri 4 Dec 21:42".into(),
            bell: true,
            volume: Some(Glyph::Speaker2),
            network: Some(Glyph::Wifi3),
            battery: Some(crate::battery::Item {
                glyph: Glyph::Battery4,
                text: "83%".into(),
            }),
            tray: Some(TrayRow {
                expanded: false,
                icons: 3,
            }),
        };
        let frame = compose::compose(&inputs, &Ruler);
        let all = dbb_config::ItemBackground {
            windows: true,
            app: true,
            clock: true,
            tray: true,
            volume: true,
            network: true,
            battery: true,
            bell: true,
        };
        let plates = compose::plates(&frame, &all, TOP_BAR[1] as i32, 96);
        let rect = |p: &crate::bar::Piece| RectF {
            x: p.rect.left as f32,
            y: p.rect.top as f32,
            w: p.rect.width() as f32,
            h: p.rect.height() as f32,
        };
        let strip = compose::background(strip, TOP_BAR[0] as i32, TOP_BAR[1] as i32);
        strip
            .iter()
            .map(|p| (rect(p), p.radius as f32, true))
            .chain(
                plates
                    .iter()
                    .map(|(_, p)| (rect(p), p.radius as f32, false)),
            )
            .collect()
    }

    /// A top bar window (37 px, no film) in refraction: the canvas is the window grown by `GROW`.
    const TOP_BAR: [u32; 2] = [1920, 37];

    /// Plans the pieces of a top bar in refraction with the plates (and the strip) reading the plain backdrop or not, and
    /// returns what the scene planned: `(dependent glass, passes, textures made)`.
    fn plan_top_bar(rig: &mut Rig, strip: bool, reads_backdrop: bool) -> (u32, u32, u32) {
        rig.items.reset_glass(&mut rig.scene);
        rig.content.truncate_pieces(0);
        for (i, (rect, radius, flat)) in top_bar_pieces(strip).into_iter().enumerate() {
            rig.content.set_piece(i, rect, radius);
            rig.content.set_piece_flat(i, flat);
            rig.content.set_piece_reads_backdrop(i, reads_backdrop);
        }
        assert!(rig.owed());
        assert!(
            rig.items.glass.iter().all(Option::is_some),
            "every piece has its glass"
        );
        let s = rig.scene.stats();
        (s.dependent_glass, s.passes, s.textures_created)
    }

    #[test]
    fn the_top_bar_plates_and_strip_read_the_backdrop_and_none_is_dependent() {
        let Some(mut rig) = rig_sized(TOP_BAR, Some(GROW)) else {
            eprintln!("no DX12 adapter: skipped");
            return;
        };
        for strip in [false, true] {
            // The control: plates that touch each other, or lie on the strip, are dependent glass without the flag.
            let (before, passes_before, textures_before) = plan_top_bar(&mut rig, strip, false);
            assert!(before > 0, "strip {strip}: the layout does make dependent glass when the pieces do not ask for the backdrop");
            let (dependent, passes, textures) = plan_top_bar(&mut rig, strip, true);
            eprintln!("top bar, strip {strip}: dependent {before} -> {dependent}, passes {passes_before} -> {passes}, textures {textures_before} -> {textures}");
            assert_eq!(dependent, 0, "strip {strip}");
            // One blur (two passes) per piece and one pass for the layer: no work texture, no composite blur.
            let pieces = top_bar_pieces(strip).len() as u32;
            assert_eq!(passes, 2 * pieces + 1, "strip {strip}");
            assert!(
                passes < passes_before && textures <= textures_before,
                "strip {strip}"
            );
        }
        rig.gpu.wait();
        assert_eq!(rig.gpu.error_count(), 0, "wgpu reported errors");
    }

    #[test]
    fn the_flat_strips_corner_pixels_are_those_of_its_interior() {
        // The owner's bar (scale 0.75: 28 px high, refraction, strip and a plate): the strip's own glass leaves no bright
        // or seamed pixel at a corner. A white square seen there came from the backdrop (a window in the mirror), not
        // from the strip.
        const W: [u32; 2] = [2560, 28];
        for plate in [false, true] {
            let Some(mut rig) = rig_sized(W, Some(32)) else {
                return;
            };
            rig.content.set_piece(
                0,
                RectF {
                    x: 0.0,
                    y: 0.0,
                    w: W[0] as f32,
                    h: W[1] as f32,
                },
                0.0,
            );
            rig.content.set_piece_flat(0, true);
            rig.content.set_piece_reads_backdrop(0, true);
            if plate {
                rig.content.set_piece(
                    1,
                    RectF {
                        x: 1200.0,
                        y: 2.0,
                        w: 120.0,
                        h: 24.0,
                    },
                    12.0,
                );
                rig.content.set_piece_reads_backdrop(1, true);
            }
            assert!(rig.owed());
            let target = rig.gpu.target("probe layer", W[0], W[1]);
            let view = target.create_view(&wgpu::TextureViewDescriptor::default());
            let mut enc = rig
                .gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            rig.scene.encode_layer(&mut enc, &view, None);
            rig.gpu.queue.submit([enc.finish()]);
            let px = rig.gpu.read_rgba8(&target);
            let at = |x: u32, y: u32| {
                let i = ((y * W[0] + x) * 4) as usize;
                [px[i], px[i + 1], px[i + 2], px[i + 3]]
            };
            let inner = at(100, 14);
            assert_eq!(inner[3], 255, "plate {plate}: the strip is opaque");
            for (x, y) in [
                (0, 0),
                (1, 0),
                (0, 1),
                (8, 8),
                (W[0] - 1, 0),
                (0, W[1] - 1),
                (W[0] - 1, W[1] - 1),
                (100, 0),
                (100, W[1] - 1),
            ] {
                assert_eq!(at(x, y), inner, "plate {plate}: corner pixel ({x}, {y})");
            }
        }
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
        assert_eq!(
            Rig::alpha(&px, 960, 5),
            0,
            "the second island's hairline is gone"
        );
    }

    #[test]
    fn images_and_quads_follow_the_model_and_go_in_the_right_order() {
        let Some(mut rig) = rig() else { return };
        let white = vec![255u8; 8 * 8 * 4];
        rig.content
            .set_image(0, &white, 8, 8, Alpha::Straight)
            .unwrap();
        rig.content.set_quad(
            3,
            QuadSpec {
                z: 100,
                rect: RectF {
                    x: 40.0,
                    y: 10.0,
                    w: 8.0,
                    h: 8.0,
                },
                radius: 2.0,
                fill: Fill::Solid([1.0; 4]),
                image: Some(0),
                opacity: 1.0,
            },
        );
        rig.content.set_piece(0, rect(6.0, 220.0), 16.0);
        assert!(rig.owed());
        let px = rig.draw();
        assert_eq!(
            Rig::alpha(&px, 44, 14),
            255,
            "the icon is drawn over the glass"
        );
        assert!(!rig.owed());

        // The icon changes: one more frame. The quad then goes, and the image with it (quad first).
        rig.content
            .set_image(0, &vec![0u8; 8 * 8 * 4], 8, 8, Alpha::Straight)
            .unwrap();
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

    // Refraction: full glass over a backdrop texture bigger than the window, and animated glass that allocates nothing.

    const DOCK_WINDOW: [u32; 2] = [700, 150];
    const GROW: u32 = 40;

    /// The dock's glass at width `w`, `h` high, centred in the window and 6 px above its bottom edge; its bounds are the
    /// widest the dock gets (what `dock::ui` gives `set_glass_bounds`).
    fn dock_piece(rig: &mut Rig, w: f32, h: f32) {
        let x = ((DOCK_WINDOW[0] as f32 - w) / 2.0).round();
        rig.content.set_piece(
            0,
            RectF {
                x,
                y: 144.0 - h,
                w,
                h,
            },
            20.0,
        );
        rig.content.set_piece_bounds(
            0,
            Some(RectF {
                x: 50.0,
                y: 90.0,
                w: 600.0,
                h: 54.0,
            }),
        );
    }

    #[test]
    fn the_magnifying_dock_in_refraction_allocates_nothing_after_its_first_frame() {
        let Some(mut rig) = rig_sized(DOCK_WINDOW, Some(GROW)) else {
            eprintln!("no DX12 adapter: skipped");
            return;
        };
        dock_piece(&mut rig, 400.0, 54.0);
        assert!(rig.owed(), "the first frame is owed");
        let first = rig.scene.stats();
        assert!(
            first.textures_created > 0,
            "the blur chain is made once: {first:?}"
        );
        assert_eq!(first.dependent_glass, 0);

        let mut retargeted = 0;
        for w in (402..=600).step_by(2).chain((300..=598).rev().step_by(5)) {
            dock_piece(&mut rig, w as f32, 54.0);
            assert!(rig.owed(), "width {w}");
            let s = rig.scene.stats();
            assert_eq!(
                (s.textures_created, s.gpu_objects_created),
                (0, 0),
                "width {w}: {s:?}"
            );
            retargeted += s.blur_retargeted;
        }
        assert!(
            retargeted > 100,
            "the chain followed the glass instead of being rebuilt: {retargeted}"
        );
        // Nothing moves: no frame at all.
        assert!(!rig.owed());
        rig.gpu.wait();
        assert_eq!(rig.gpu.error_count(), 0, "wgpu reported errors");
    }

    #[test]
    fn the_height_of_an_animated_glass_does_not_rebuild_the_blur_either() {
        let Some(mut rig) = rig_sized(DOCK_WINDOW, Some(GROW)) else {
            return;
        };
        dock_piece(&mut rig, 400.0, 54.0);
        assert!(rig.owed());
        for h in [52.0, 50.0, 48.0, 54.0, 46.0] {
            dock_piece(&mut rig, 400.0, h);
            assert!(rig.owed(), "height {h}");
            let s = rig.scene.stats();
            assert_eq!(
                (s.textures_created, s.gpu_objects_created),
                (0, 0),
                "height {h}: {s:?}"
            );
        }
    }

    /// The control of the two tests above: the same animation with the blur left to `resolve` (sigma follows the height)
    /// rebuilds the chain, so the tests do see an allocation when there is one.
    #[test]
    fn unpinned_glass_rebuilds_its_blur_when_its_height_changes() {
        let Some(mut rig) = rig_sized(DOCK_WINDOW, Some(GROW)) else {
            return;
        };
        let look = Look::default();
        let unpinned = |h: f32| {
            crate::glass_window::look::glass_params(&look, [400.0, h], 20.0, 96, 40).expect("fits")
        };
        let id = rig.scene.insert(
            0,
            ItemKind::Glass(GlassItem {
                centre: [GROW as i32 + 350, GROW as i32 + 117],
                params: unpinned(54.0),
            }),
        );
        assert!(rig.scene.prepare(&rig.gpu).unwrap());
        let mut created = 0;
        for h in [52.0, 50.0, 48.0] {
            rig.scene.set_glass(
                id,
                &GlassItem {
                    centre: [GROW as i32 + 350, GROW as i32 + 117],
                    params: unpinned(h),
                },
            );
            assert!(rig.scene.prepare(&rig.gpu).unwrap());
            created += rig.scene.stats().textures_created;
        }
        assert!(
            created > 0,
            "an unpinned height change makes new blur textures"
        );
    }

    #[test]
    fn refraction_draws_the_body_that_option_b_leaves_to_dwm() {
        let Some(mut rig) = rig_sized(DOCK_WINDOW, Some(GROW)) else {
            return;
        };
        dock_piece(&mut rig, 400.0, 54.0);
        assert!(rig.owed());
        let px = rig.draw();
        let at = |x: u32, y: u32| &px[((y * DOCK_WINDOW[0] + x) * 4) as usize..][..4];
        // The middle of the glass (window pixels): drawn, over the grey backdrop, opaque.
        assert_eq!(at(350, 117)[3], 255, "refraction draws the body");
        assert!(
            at(350, 117)[0] > 40,
            "a veiled grey, not black: {:?}",
            at(350, 117)
        );
        // Outside the glass and its shadow, nothing.
        assert_eq!(at(5, 5)[3], 0);
        rig.gpu.wait();
        assert_eq!(rig.gpu.error_count(), 0, "wgpu reported errors");
    }

    #[test]
    fn switching_the_item_kind_makes_the_glass_again_without_leaking_items() {
        let Some(mut rig) = rig_sized(DOCK_WINDOW, Some(GROW)) else {
            return;
        };
        for _ in 0..20 {
            dock_piece(&mut rig, 400.0, 54.0);
            assert!(rig.owed());
            assert_eq!(rig.items.glass.iter().flatten().count(), 1);
            rig.items.reset_glass(&mut rig.scene);
            assert!(rig.items.glass.is_empty(), "every glass item is removed");
        }
    }
}
