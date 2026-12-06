//! What a window event is: `Kind`, `Event`, the event constants and the counters (`EventStats`).

use std::sync::atomic::AtomicU64;

/// What happened to a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The foreground window changed.
    Foreground,
    /// The user started moving or resizing a window.
    MoveSizeStart,
    /// The user stopped moving or resizing a window.
    MoveSizeEnd,
    /// A window is being minimised.
    MinimizeStart,
    /// A window was restored from minimised.
    MinimizeEnd,
    /// A window was destroyed.
    Destroy,
    /// A window was shown.
    Show,
    /// A window was hidden.
    Hide,
    /// The z-order changed (`hwnd` is the desktop window).
    Reorder,
    /// A window moved or resized.
    Location,
    /// A window was cloaked.
    Cloaked,
    /// A window was uncloaked.
    Uncloaked,
}

pub(super) const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
pub(super) const EVENT_SYSTEM_MOVESIZESTART: u32 = 0x000A;
pub(super) const EVENT_SYSTEM_MOVESIZEEND: u32 = 0x000B;
pub(super) const EVENT_SYSTEM_MINIMIZESTART: u32 = 0x0016;
pub(super) const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x0017;
pub(super) const EVENT_OBJECT_DESTROY: u32 = 0x8001;
pub(super) const EVENT_OBJECT_SHOW: u32 = 0x8002;
pub(super) const EVENT_OBJECT_HIDE: u32 = 0x8003;
pub(super) const EVENT_OBJECT_REORDER: u32 = 0x8004;
pub(super) const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800B;
pub(super) const EVENT_OBJECT_CLOAKED: u32 = 0x8017;
pub(super) const EVENT_OBJECT_UNCLOAKED: u32 = 0x8018;
pub(super) const OBJID_WINDOW: i32 = 0;

impl Kind {
    /// True for events that can change which windows are behind a region, or their order.
    pub fn is_structural(self) -> bool {
        !matches!(
            self,
            Kind::Location | Kind::MoveSizeStart | Kind::MoveSizeEnd
        )
    }
}

/// What the hook thread hands to the handler.
#[derive(Clone, Copy, Debug)]
pub enum Event {
    /// A window event (already filtered to top-level windows).
    Window {
        /// What happened.
        kind: Kind,
        /// The window (`HWND` as an integer).
        hwnd: isize,
        /// When the hook callback was entered ([`qpc_100ns`] units), before the handler's own work:
        /// the time an animation counts from.
        at: i64,
    },
    /// A command posted with [`WinEventWatcher::post`].
    Command(usize),
    /// Window events may have been lost (a [`Scope::Shared`] watcher only): the hub put its hooks in again after they
    /// were off, or this watcher's queue overflowed and dropped location events. The handler should read the windows
    /// as they are now instead of trusting what it kept.
    Resync,
}

/// How many callbacks the system made and how many reached the handler.
///
/// For a [`Scope::All`] or [`Scope::Foreground`] watcher these are the callbacks of its own hooks. For a
/// [`Scope::Shared`] watcher there are no callbacks of its own: the hub thread takes them once for the whole process
/// (see [`callback_counts`], which therefore no longer grows with the number of watchers), and `callbacks` and
/// `delivered` both count the window events that reached this watcher's thread (the top-level window events that
/// passed the hub's filter, minus the ones it dropped).
#[derive(Debug, Default)]
pub struct EventStats {
    /// Every callback (any object: caret, cursor, child windows); shared watcher: the window events that reached it.
    pub callbacks: AtomicU64,
    /// Callbacks for a top-level window that the handler saw; shared watcher: as `callbacks`.
    pub delivered: AtomicU64,
    /// Location events the hub did not post because this watcher's queue was full (shared watcher).
    pub dropped: AtomicU64,
    /// Thread messages that could not be posted to the watcher's thread: the queue was full or the thread is gone
    /// (commands, hook switches, events of the hub).
    pub failed_posts: AtomicU64,
}

pub(super) type Handler = Box<dyn FnMut(Event)>;
