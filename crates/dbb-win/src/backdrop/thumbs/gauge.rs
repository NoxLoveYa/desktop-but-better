//! What DWM is asked to compose for each mirror (docs/gpu-pass.md): how many thumbnails are showing and how many pixels
//! they cover. Read once a second by the shell's `DBB_TRACE` thread; off (one relaxed load per layout change) otherwise.

use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    Arc, Mutex, Weak,
};

static ENABLED: AtomicBool = AtomicBool::new(false);
static GAUGES: Mutex<Vec<Weak<Gauge>>> = Mutex::new(Vec::new());

/// Turns the bookkeeping on (the shell does it when `DBB_TRACE` is set).
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

pub(super) fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// The numbers of one [`ThumbSet`](super::ThumbSet).
pub(super) struct Gauge {
    dest: isize,
    registered: AtomicU32,
    shown: AtomicU32,
    source_area: AtomicU64,
    dest_area: AtomicU64,
}

/// One mirror's thumbnails at the moment of the reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThumbReading {
    /// The mirror window (`HWND` as an integer).
    pub mirror: isize,
    /// Thumbnails registered with DWM.
    pub registered: u32,
    /// Of those, the ones DWM is told to draw (not hidden, not a placeholder, inside the region).
    pub shown: u32,
    /// Pixels DWM reads from the shown windows (their sources, shadows included).
    pub source_area: u64,
    /// Pixels DWM writes into the mirror (the shown destinations).
    pub dest_area: u64,
}

impl Gauge {
    /// A gauge for the mirror window `dest`, listed for [`readings`].
    pub(super) fn register(dest: isize) -> Arc<Self> {
        let gauge = Arc::new(Self {
            dest,
            registered: AtomicU32::new(0),
            shown: AtomicU32::new(0),
            source_area: AtomicU64::new(0),
            dest_area: AtomicU64::new(0),
        });
        if let Ok(mut all) = GAUGES.lock() {
            all.retain(|w| w.strong_count() > 0);
            all.push(Arc::downgrade(&gauge));
        }
        gauge
    }

    /// The new totals, from the thumbnails' `(source area, destination area)` of the shown ones.
    pub(super) fn set(&self, registered: usize, shown: impl Iterator<Item = (u64, u64)>) {
        let (mut n, mut source, mut dest) = (0u32, 0u64, 0u64);
        for (s, d) in shown {
            n += 1;
            source += s;
            dest += d;
        }
        self.registered.store(registered as u32, Ordering::Relaxed);
        self.shown.store(n, Ordering::Relaxed);
        self.source_area.store(source, Ordering::Relaxed);
        self.dest_area.store(dest, Ordering::Relaxed);
    }
}

/// The thumbnails of every live mirror, by mirror window.
pub fn readings() -> Vec<ThumbReading> {
    let Ok(all) = GAUGES.lock() else {
        return Vec::new();
    };
    let mut out: Vec<ThumbReading> = all
        .iter()
        .filter_map(Weak::upgrade)
        .map(|g| ThumbReading {
            mirror: g.dest,
            registered: g.registered.load(Ordering::Relaxed),
            shown: g.shown.load(Ordering::Relaxed),
            source_area: g.source_area.load(Ordering::Relaxed),
            dest_area: g.dest_area.load(Ordering::Relaxed),
        })
        .collect();
    out.sort_by_key(|r| r.mirror);
    out
}
