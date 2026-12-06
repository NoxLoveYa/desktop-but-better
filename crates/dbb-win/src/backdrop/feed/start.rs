//! `WindowFeed::start`: the capture device, the ring, the handler and the session, made in stages.

use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex, OnceLock, Weak,
};

use windows::{
    core::IInspectable, Foundation::TypedEventHandler, Graphics::Capture::GraphicsCaptureItem,
};

use super::{
    handler::{Handler, HandlerCell},
    FeedKeep, FeedParams, LaidOut, Shared, Steps, Target, WindowFeed, POOL_BUFFERS,
};
use crate::{
    backdrop::{
        anim::probe::LandingProbe,
        capture::{
            item_for_window, lock, CaptureSession, D3d, IntervalSwitch, Reader, SessionOptions,
        },
        device_pool::{self, Removal, Taken},
        error::{win32, BackdropError, Result},
        gate::{Event, Pace, PoolWait},
        share::{GpuHandles, SharedRing},
        source::{SourceCounters, Wake},
        tap::FrameTap,
        timer::OneShot,
    },
    monitor::MonitorInfo,
};

impl WindowFeed {
    /// Starts a session on the mirror window of `params`. With a `gpu`, frames stay on the GPU
    /// ([`SharedRing`]); without it they are read back. The capture device and the ring of `keep` are used again when
    /// they fit (same adapter, same size) and made otherwise; `keep` holds what this session uses afterwards. Each
    /// step is timed into `steps`.
    pub fn start(
        params: FeedParams,
        counters: Arc<SourceCounters>,
        keep: &mut FeedKeep,
        steps: &mut Steps,
    ) -> Result<Self> {
        Self::start_with(params, counters, keep, steps, true)
    }

    /// [`start`](Self::start); `idle_slow` false keeps the capture interval at the owner's value (the behaviour before the
    /// slow interval of a quiet spell, for a before / after measurement).
    pub(crate) fn start_with(
        params: FeedParams,
        counters: Arc<SourceCounters>,
        keep: &mut FeedKeep,
        steps: &mut Steps,
        idle_slow: bool,
    ) -> Result<Self> {
        let FeedParams {
            hwnd,
            region,
            tag,
            monitor,
            wake,
            gpu,
            tap,
            interval_100ns,
            pixel_gate,
            recheck_100ns,
            probe,
            cancelled,
        } = params;
        // A quiet spell runs the capture at the recheck interval ([`Pace`]): only where a spell exists at all (the GPU path
        // with the pixel gate) and is longer than the interval the owner asked for.
        let pace = (idle_slow && gpu.is_some() && pixel_gate && recheck_100ns > interval_100ns)
            .then(|| Arc::new(IntervalSwitch::new(interval_100ns, recheck_100ns)));
        let shared = new_shared(tag, pace);
        let stop = Arc::new(Event::new(true).map_err(win32("CreateEventW"))?);
        // The GPU path: the capture device must be on the glass's adapter, and the shared ring is
        // made on it before the session starts.
        let size = (region.w, region.h);
        // Before the device is taken: a removal of it that is heard from then on must not be wiped.
        counters.reset_closed();
        let removal = Removal::new(counters.clone(), wake.clone());
        let (d3d, ring, epoch) =
            open_device(gpu.as_ref(), size, keep, &removal, &cancelled, steps)?;
        *lock(&shared.target) = Target {
            ring: ring.clone(),
            epoch,
            live: true,
        };
        let (closed_counters, closed_wake) = (counters.clone(), wake.clone());
        let parts = HandlerParts {
            monitor,
            tap,
            pixel_gate,
            recheck_100ns,
            probe,
            gpu: gpu.is_some(),
        };
        let (handler, timer, slot_wait) =
            new_handler(parts, &shared, counters, wake, &stop, &d3d, ring.as_ref());
        let item = steps.time("capture item", || item_for_window(hwnd))?;
        let closed_hook = watch_closed(&item, closed_counters, closed_wake);
        let session = steps.time("capture session", || {
            start_session(d3d, item, interval_100ns, handler)
        })?;
        // Without the timer that ends a quiet spell the interval would stay slow: it is never set.
        if let (Some(pace), Some(_)) = (&shared.pace, &timer) {
            pace.attach(session.interval_setter());
            shared.region.attach(pace);
        }
        Ok(Self {
            shared,
            timer,
            slot_wait,
            session: Some(session),
            ring,
            // The device and the ring belong to the feed from here on: they are parked with it.
            keep: std::mem::take(keep),
            size,
            closed_hook,
            stop,
        })
    }
}

/// What the pool thread and the UI thread share, at the start of a session.
fn new_shared(tag: Arc<LaidOut>, pace: Option<Arc<IntervalSwitch>>) -> Arc<Shared> {
    Arc::new(Shared {
        region: tag,
        pace,
        target: Mutex::new(Target {
            ring: None,
            epoch: 0,
            live: true,
        }),
        slot: Mutex::new(None),
        spare: Mutex::new(Vec::new()),
        seq: AtomicU64::new(0),
        forget: AtomicBool::new(false),
        restart: AtomicBool::new(false),
    })
}

/// The capture device and, on the GPU path, the ring and its epoch: those of `keep` when they fit, made otherwise.
/// `removal` is told when the driver removes the device; a start waiting for another one's device ends when `cancelled`
/// is set.
fn open_device(
    gpu: Option<&GpuHandles>,
    size: (u32, u32),
    keep: &mut FeedKeep,
    removal: &Removal,
    cancelled: &AtomicBool,
    steps: &mut Steps,
) -> Result<(D3d, Option<Arc<SharedRing>>, u64)> {
    let mut epoch = 0;
    let (d3d, ring) = match gpu {
        Some(handles) => {
            let luid = handles.adapter_luid()?;
            let key = (luid.LowPart, luid.HighPart);
            // A ring belongs to its device: a device of another adapter, or one the driver removed (every ring on it is
            // dead), goes back to the pool (a removed one is released there) and takes its ring with it.
            if keep
                .d3d
                .as_ref()
                .is_some_and(|lease| lease.key() != key || lease.is_removed())
            {
                keep.release_device();
            }
            let d3d = match keep.d3d.as_ref() {
                Some(lease) => lease.d3d().clone(),
                None => {
                    // The device of the adapter is shared with every other mirror ([`device_pool`]).
                    let lease =
                        match device_pool::take(key, removal, || cancelled.load(Ordering::Acquire))
                        {
                            Taken::Lease(lease) => lease,
                            Taken::Make(making) => {
                                let d3d = steps.time("capture device", || D3d::on_adapter(luid))?;
                                making.adopt(d3d, removal)
                            }
                            Taken::Cancelled => {
                                return Err(BackdropError::Missing("the start was cancelled"))
                            }
                        };
                    let d3d = lease.d3d().clone();
                    keep.d3d = Some(lease);
                    d3d
                }
            };
            let ring = match keep.ring.as_ref().filter(|r| r.size() == size) {
                Some(ring) => {
                    epoch = ring.discard_pending();
                    ring.clone()
                }
                None => {
                    keep.ring = None;
                    let ring =
                        steps.time("shared ring", || SharedRing::new(handles, &d3d, size))?;
                    epoch = ring.epoch();
                    keep.ring = Some(ring.clone());
                    ring
                }
            };
            (d3d, Some(ring))
        }
        None => (steps.time("capture device", D3d::new)?, None),
    };
    Ok((d3d, ring, epoch))
}

/// What the handler takes from the feed's parameters.
struct HandlerParts {
    monitor: MonitorInfo,
    tap: Option<Arc<dyn FrameTap>>,
    pixel_gate: bool,
    recheck_100ns: i64,
    probe: Option<Arc<LandingProbe>>,
    /// The GPU path is on.
    gpu: bool,
}

/// The handler of a session behind its cell, with the timer and the wait it arms (the cell is told to them through a
/// slot, set once the cell exists).
fn new_handler(
    parts: HandlerParts,
    shared: &Arc<Shared>,
    counters: Arc<SourceCounters>,
    wake: Wake,
    stop: &Arc<Event>,
    d3d: &D3d,
    ring: Option<&Arc<SharedRing>>,
) -> (Arc<HandlerCell>, Option<OneShot>, Option<PoolWait>) {
    // The timer that ends a quiet spell ([`Handler::hold_skipped`]): made once for the session, armed only while a
    // dropped frame waits. Without a timer no frame is ever dropped unchecked.
    let slot: Arc<OnceLock<Weak<HandlerCell>>> = Arc::new(OnceLock::new());
    let timer = recheck_timer(
        &slot,
        shared.pace.clone(),
        parts.gpu && parts.pixel_gate && parts.recheck_100ns > 0,
    );
    // The wait that writes a frame again when the ring had no slot for it ([`Handler::keep_blocked`]), on every
    // GPU path feed. Without it such a frame is dropped.
    let slot_wait = slot_wait(&slot, ring);
    let handler = Handler {
        shared: shared.clone(),
        counters,
        wake,
        monitor: parts.monitor,
        reader: Reader::default(),
        published: 0,
        plan: None,
        tap: parts.tap,
        pixel_gate: parts.pixel_gate,
        gate: None,
        gate_refused: None,
        last_seen: None,
        quiet: None,
        recheck_100ns: parts.recheck_100ns,
        probe: parts.probe,
        stop: stop.clone(),
        d3d: d3d.clone(),
        // Only with the timer: it ends the slow interval.
        held: Pace::new(shared.pace.clone().filter(|_| timer.is_some())),
        kept: Default::default(),
        timer: timer.as_ref().map(OneShot::handle),
        blocked: Default::default(),
        slot_wait: slot_wait.as_ref().map(PoolWait::handle),
    };
    let handler = Arc::new(HandlerCell(Mutex::new(handler)));
    let _ = slot.set(Arc::downgrade(&handler));
    (handler, timer, slot_wait)
}

/// The one-shot timer that checks the kept frame at the end of a quiet spell: it reaches the handler through `slot`.
/// `None` when `wanted` is false or no timer could be made. It also wakes a pool thread for the fast interval that the UI
/// thread asked for ([`WindowFeed::kick`]): `pace` is set before the handler's lock, which a frame may hold for a while.
fn recheck_timer(
    slot: &Arc<OnceLock<Weak<HandlerCell>>>,
    pace: Option<Arc<IntervalSwitch>>,
    wanted: bool,
) -> Option<OneShot> {
    if !wanted {
        return None;
    }
    let slot = slot.clone();
    OneShot::new(move || {
        if let Some(pace) = &pace {
            pace.take_wanted();
        }
        if let Some(cell) = slot.get().and_then(Weak::upgrade) {
            lock(&cell.0).on_deadline();
        }
    })
    .map_err(|e| log::warn!("feed: no recheck timer, every frame is checked: {e}"))
    .ok()
}

/// The wait on fence B of `ring` for the frame that found no slot: it reaches the handler through `slot`. `None` on the
/// CPU path (no ring) or when no wait could be made. Its event is closed only once fence B is past the values registered
/// on it, so the wait holds the ring (and fence B) until then.
fn slot_wait(
    slot: &Arc<OnceLock<Weak<HandlerCell>>>,
    ring: Option<&Arc<SharedRing>>,
) -> Option<PoolWait> {
    let ring = ring?.clone();
    let slot = slot.clone();
    PoolWait::fenced(
        move || {
            if let Some(cell) = slot.get().and_then(Weak::upgrade) {
                lock(&cell.0).on_slot_free();
            }
        },
        move || ring.completed_b(),
    )
    .map_err(|e| log::warn!("feed: no slot wait, a frame that finds no slot is dropped: {e}"))
    .ok()
}

/// Starts the capture session on `item`: `handler` sees every frame on the pool's threads.
fn start_session(
    d3d: D3d,
    item: GraphicsCaptureItem,
    interval_100ns: i64,
    handler: Arc<HandlerCell>,
) -> Result<CaptureSession> {
    CaptureSession::start(
        d3d,
        item,
        SessionOptions {
            min_update_100ns: Some(interval_100ns),
            buffers: POOL_BUFFERS,
            every_frame: false,
            dirty_report: true,
        },
        move |d3d, frame| lock(&handler.0).on_frame(d3d, frame),
    )
}

/// Hears the item close: it closes when the secure desktop takes over (Win+L, a UAC prompt) or the window is gone;
/// the session then delivers nothing more, and the owner needs to hear of it (it cannot tell that from an idle
/// desktop). The item and the token to take the handler off again.
fn watch_closed(
    item: &GraphicsCaptureItem,
    counters: Arc<SourceCounters>,
    wake: Wake,
) -> Option<(GraphicsCaptureItem, i64)> {
    item.Closed(
        &TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
            counters.closed.store(true, Ordering::Release);
            wake.call();
            Ok(())
        }),
    )
    .ok()
    .map(|token| (item.clone(), token))
}
