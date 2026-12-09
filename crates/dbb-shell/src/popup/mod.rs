//! The popup host (docs/shell-design.md 4.1 "Menu, popover", 9 "Contracts", W11): glass windows that take the foreground
//! while they are open, and give it back when they close. Menus use it (`menu`); the calendar and the status popovers
//! of later packages are other [`Content`]s on the same host.
//!
//! # What the host does
//!
//! * **Windows.** One `GlassWindow` in popup mode per level of the content (a menu and its submenus are a cascade). The
//!   first one is activatable and has the keyboard; the others never activate, so the first keeps the foreground.
//!   All the windows exist from [`open`] on (hidden until the content asks for them) because a procedure cannot reach
//!   the app's `CompHost` later.
//! * **Foreground.** `open` remembers the foreground window, takes the foreground and the mouse capture. On close the
//!   foreground goes back to the remembered window, unless it already went elsewhere (the user clicked another program).
//! * **Dismissal.** An outside click (the capture delivers it, also over our own bars; the click is swallowed), loss of
//!   activation or focus, loss of the capture while another program is in front, `WM_CLOSE` (Alt+F4), a display, DPI or
//!   work-area change, and [`dismiss`], which a bar calls when it is clicked. Escape and picks belong to the content.
//! * **Input.** Raw messages become [`Event`]s in screen pixels and go to the content, one at a time. A window
//!   procedure never touches the host: it pushes onto a queue and the queue is drained outside any borrow, so a message
//!   sent during `SetWindowPos`/`ShowWindow` cannot re-enter a handler (the rule of `msgs`).
//!
//! The content decides what is where ([`Plan`]: one glass rectangle per level) and what is drawn ([`Content::paint`]).
//!
//! # Pinned popups
//!
//! A popover can be **pinned** (`Content::take_pin_request`): it moves out of the one active slot into a list of pinned
//! hosts, each with its own windows and content, so opening a menu or another popover leaves it open. A pinned popup
//! holds neither the foreground nor the mouse capture (its input window is `WS_EX_NOACTIVATE`: clicks reach it through
//! `MA_NOACTIVATE`), so an outside click, a focus loss or a display change does not close it. The first press on it
//! makes it take the foreground (`Mode::Pinned { engaged }`) so the keyboard works; it lets go when the user goes
//! elsewhere. Its mouse-leave comes from `TrackMouseEvent`, a press holds the capture until the button goes up. The app
//! hides pinned popups while a fullscreen app runs on their monitor and closes them with the monitor (`sync_pinned`).
//! The rules are in `pin` (pure); this file does the windows.
//!
//! # Refraction
//!
//! With `glass.mode = refraction` the popup windows refract like the dock (docs/shell-design.md 5.3): each shown window
//! of a popup runs its own `GlassWindow` mode machine and source, and option B shows from the first frame of the popup
//! until the source's first frame. The app tells the host what it knows (`set_backdrop_facts`: the setting, the monitors,
//! the fullscreen apps) and passes on the source's wake-ups and deadlines (`on_backdrop_wake`, `on_backdrop_deadline`,
//! `backdrop_deadline`). The host feeds each window its monitor, and draws the content again when the scheme that follows
//! the backdrop changes. A popup's source leaves every window of our process out of its backdrop (the tracker's
//! `skip_own_process`). Each level of a cascade has its own source; a level that closes is suspended, not destroyed.
//!
//! # The pool
//!
//! Every capture session leaks about 0.56 MB inside Windows, so a popup does not make its windows when it opens and
//! destroy them when it closes: the windows of a closed popup that hold a source are **parked** (hidden, the source
//! suspended) in a small pool (`pool`), and the next popup takes them. Windows are made in 128 px buckets so a parked
//! session fits the next popup; the pool is released a minute after its last use, when refraction ends or when the
//! monitors change.

pub mod backdrop;
mod control;
mod dispatch;
mod frame;
mod handle;
mod host;
mod input;
mod keys;
mod options;
pub mod pin;
pub mod place;
pub mod pool;
pub mod screen;
pub(crate) mod text;
mod window;

pub use keys::shift_down;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::time::Instant;

use dbb_config::FpsRatio;
use dbb_glass::RectF;
use dbb_win::{backdrop::Rect, comp::CompHost, frame_clock::FrameClock};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{KillTimer, SetTimer},
    },
};

pub use control::{
    backdrop_deadline, close_pinned, content_changed, dismiss, dismiss_all, drop_gpu,
    on_backdrop_deadline, on_backdrop_wake, open, open_pinned, pinned_ids, redraw,
    retry_refraction, send_key, set_backdrop_facts, set_look, sync_pinned, time_changed,
};
pub use dispatch::{any_open, is_open, return_handover};
use pin::{Hosts, Mode, Windowed};
pub use place::Anchor;

use crate::glass_window::{GlassWindow, Look};
const CLASS_INPUT: PCWSTR = w!("DesktopButBetter.PopupInput");
/// The id of the one timer a popup has (on the first window).
const TIMER_ID: usize = 0x5050;
/// `SPI_SETWORKAREA` and `SPI_SETHIGHCONTRAST`: the `WM_SETTINGCHANGE` values that move or repaint the world under us.
const SPI_SETWORKAREA: usize = 0x2F;
const SPI_SETHIGHCONTRAST: usize = 0x43;
/// `WM_MOUSELEAVE` (the `TrackMouseEvent` notification; the constant lives in a feature we do not use).
const WM_MOUSELEAVE: u32 = 0x02A3;

/// The input window `window` belongs to an open popup that asks for text (`Content::wants_text`): the message loop calls
/// `TranslateMessage` for its key messages, and for nobody else's.
pub fn wants_text(window: isize) -> bool {
    window != 0 && text::TEXT_WINDOW.get() == window
}

/// The app's `motion.fps_ratio`, for the frame limit of the popups' motion (`Content::animating`). Called wherever the
/// app tells the bars and the dock; read when a motion starts.
pub fn set_fps_ratio(ratio: FpsRatio) {
    frame::RATIO.with_borrow_mut(|r| *r = ratio);
}

/// What opening a popup needs from the app.
pub struct Context<'a> {
    /// The composition host of the UI thread.
    pub host: &'a CompHost,
    /// The glass look in use (settings and system), as the bars have it.
    pub look: Look,
}

/// An input event for the content. Positions are screen pixels (virtual desktop).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    MouseMove {
        x: i32,
        y: i32,
    },
    /// A button went down on the glass (a press outside the glass dismisses the popup before the content sees it).
    /// `primary`: the left button; the right button is not. The middle button arrives here as a non-primary press too,
    /// unless the content asks for [`Event::MiddleDown`] ([`Content::wants_middle`]).
    MouseDown {
        x: i32,
        y: i32,
        primary: bool,
    },
    MouseUp {
        x: i32,
        y: i32,
        primary: bool,
    },
    /// The middle button went down / up on the glass. Only for a content with [`Content::wants_middle`]; the others hear
    /// a non-primary `MouseDown` / `MouseUp`, as before.
    MiddleDown {
        x: i32,
        y: i32,
    },
    MiddleUp {
        x: i32,
        y: i32,
    },
    /// The wheel turned with the pointer at (`x`, `y`): `delta` in wheel units (120 per notch, positive away from the
    /// user).
    Wheel {
        x: i32,
        y: i32,
        delta: i32,
    },
    /// Alt went up. Only for a content with [`Content::wants_alt_keys`].
    AltUp,
    /// A key went down: the virtual-key code (`VK_*`).
    Key(u32),
    /// A key that was already down went down again (auto-repeat: bit 30 of `WM_KEYDOWN`'s `lParam`), for a content that
    /// asks for text ([`Content::wants_text`]). Every other content hears the repeat as [`Event::Key`], as before, so
    /// holding an arrow key still moves a menu; a text content gets the two apart (a held Enter must never act twice).
    KeyRepeat(u32),
    /// A character was typed (not control characters). A surrogate pair arrives as the one character it is.
    Char(char),
    /// One tick of the popup's frame clock, only while [`Content::animating`] is `true`: `now` is the compositor's time
    /// (QPC, 100 ns) to evaluate the animation at. The host draws after it only when the monitor's frame limit says a
    /// frame is due (the tick that ends the run always draws). `now == i64::MAX` means "finish now" (no clock could be
    /// made, see [`Content::animating`]).
    Frame {
        now: i64,
    },
    /// The timer the content armed ran out.
    Timer,
    /// The mouse capture or the focus was lost while the popup keeps the foreground: a press or a drag in progress
    /// will not get its button-up, so the content lets it go.
    CaptureLost,
}

/// What the content wants done with the popup's one timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerRequest {
    Keep,
    Cancel,
    /// Starts (or restarts) the timer: one `Event::Timer` after this many milliseconds.
    Arm(u32),
}

/// What the content answers to an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reply {
    /// Something visible changed: ask for the plan and paint again.
    pub redraw: bool,
    /// The popup is done (a pick, Escape on the last level).
    pub close: bool,
    pub timer: TimerRequest,
}

impl Reply {
    pub const IDLE: Reply = Reply {
        redraw: false,
        close: false,
        timer: TimerRequest::Keep,
    };
}

/// One window of a popup: the glass rectangle in screen pixels, its corner radius and the transparent film around it
/// that the shadow lives in (all device pixels). The window is the glass grown by `margin` on every side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub glass: Rect,
    pub radius: i32,
    pub margin: i32,
}

impl Plan {
    /// The window rectangle: the glass and its film.
    pub fn outer(&self) -> Rect {
        Rect {
            left: self.glass.left - self.margin,
            top: self.glass.top - self.margin,
            right: self.glass.right + self.margin,
            bottom: self.glass.bottom + self.margin,
        }
    }

    /// The glass in window pixels.
    pub fn glass_in_window(&self) -> RectF {
        RectF {
            x: self.margin as f32,
            y: self.margin as f32,
            w: self.glass.width() as f32,
            h: self.glass.height() as f32,
        }
    }
}

/// Why a popup closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseReason {
    /// The content asked for it (a pick, Escape).
    Content,
    /// The host did: an outside click, focus loss, display change, [`dismiss`].
    Dismissed,
}

/// What a popup shows and how it reacts. One implementation per kind of popup.
pub trait Content {
    /// The most windows `plan` will ever return (all are made up front).
    fn max_levels(&self) -> usize;
    /// The glass rectangles wanted now, first level first. Asked at the start and after every `redraw`.
    fn plan(&mut self) -> Vec<Plan>;
    /// Sets the model of window `level` (glass piece, quads, text). `glass` is the glass rectangle in window pixels.
    /// Called after every `redraw`; setters only mark what changed, so repeating is free. `look` is the look this
    /// window is drawn with: in refraction under `glass.scheme = auto` its scheme is the one the backdrop under this
    /// window chose, so the content draws again (this call) whenever it moves.
    fn paint(&mut self, level: usize, window: &mut GlassWindow, glass: RectF, look: &Look);
    fn event(&mut self, event: Event) -> Reply;
    /// The system time or time zone changed (not an `Event`: a menu's timer is not a clock). Nothing by default.
    fn time_changed(&mut self) -> Reply {
        Reply::IDLE
    }
    /// Something outside the popup that it shows changed (the volume popover: the volume, the mute or the devices). The
    /// content reads it again and says whether it must be drawn. Nothing by default.
    fn external_changed(&mut self) -> Reply {
        Reply::IDLE
    }
    /// The pick that closed the popup opens another popup at once: the host then keeps the foreground away from the
    /// user's window (it would flip there and back) and the next popup returns it. Asked when the content closed it.
    fn hands_over(&self) -> bool {
        false
    }
    /// The pick that closed the popup lets another program take the foreground (a tray icon's app opens its menu from the
    /// message the pick posted, and the menu needs the foreground): the host does not give it back to the user's window,
    /// which would race the app's `SetForegroundWindow`. Asked when the content closed it. Nothing by default.
    fn gives_foreground(&self) -> bool {
        false
    }
    /// A display, DPI or work-area change just reached the popup, and it is the content's own doing (the launcher's panel
    /// moved its window to a monitor with another scale): the host keeps the popup open. Asked at every such change, which
    /// otherwise closes it. `false` by default.
    fn expects_system_change(&mut self) -> bool {
        false
    }
    /// The popup is on screen: the timer it wants from the start (the calendar's midnight). No timer by default.
    fn opened(&mut self) -> TimerRequest {
        TimerRequest::Keep
    }
    /// A pinned popup went off the screen (`shown == false`: a fullscreen app runs on its monitor, also when it opened
    /// that way) or came back. A content that polls or subscribes while it is open stops while nothing is on screen and
    /// answers the timer it wants now (`Cancel` to stop its tick, `Arm` to resume). Nothing by default.
    fn visibility(&mut self, shown: bool) -> TimerRequest {
        let _ = shown;
        TimerRequest::Keep
    }
    /// The popup is gone (windows destroyed, foreground returned). A pick is posted to the app from here.
    fn closed(&mut self, reason: CloseReason);
    /// Keep option B (plain glass) for this popup whatever `glass.mode` says: no refraction source is made for it.
    /// `true` by default.
    fn refracts(&self) -> bool {
        true
    }
    /// Show only the input window for now (it takes the foreground as usual; the glass window stays empty and
    /// off the screen). Asked at open and after every redraw: the content shows the glass by answering `false` with
    /// `redraw` (a timer is the usual trigger). `false` by default.
    fn glass_hidden(&self) -> bool {
        false
    }
    /// The popup takes the Alt keys: `WM_SYSKEYDOWN` becomes `Event::Key`, Alt going up `Event::AltUp`, and neither
    /// reaches `DefWindowProc`, so Alt alone never opens a system menu. Alt+F4 still closes the popup. Asked once, at open.
    /// `false` by default: the system keeps them.
    fn wants_alt_keys(&self) -> bool {
        false
    }
    /// The middle button arrives as `Event::MiddleDown` / `MiddleUp` instead of a non-primary `MouseDown` / `MouseUp`.
    /// `false` by default. A press of any button outside the glass dismisses the popup either way.
    fn wants_middle(&self) -> bool {
        false
    }
    /// The first window asked for the foreground and `taken` says whether it got it (`false`: the keyboard does not reach
    /// the popup; the host logged it). Called when the first window is shown. Nothing by default.
    fn foreground_result(&mut self, taken: bool) {
        let _ = taken;
    }
    /// A window of the popup was activated, which raises it within the topmost band: a content that has topmost windows
    /// of its own over the popup (a thumbnail layer) raises them again. Also worth doing in [`Content::opened`].
    /// Nothing by default.
    fn raised(&mut self) {}
    /// A press on this popup, while it is pinned, makes it take the foreground so the keyboard reaches it. `false`: it
    /// never activates and clicks reach it through `MA_NOACTIVATE` only (the dock's hover preview: the user's window
    /// keeps the foreground and the keyboard). `true` by default.
    fn engages(&self) -> bool {
        true
    }
    /// The widget this popup shows when it can be pinned: the pinned list holds one popup per widget, and asking for the
    /// widget again while it is pinned closes it. `None` (a menu) cannot be pinned.
    fn pin_id(&self) -> Option<&'static str> {
        None
    }
    /// Closing this popup tells the dock (`dock::wm::POPUP_CLOSED`) that a menu may be over, so an auto-hiding dock lets go
    /// of its hold. `false` for a popup that holds the dock by another way and is no menu: the dock's hover preview. Its
    /// close, when the user right-clicks an icon, comes before the menu opens and would drop the hold the menu just took.
    /// `true` by default.
    fn announces_close(&self) -> bool {
        true
    }
    /// A pinned popup that `sync_pinned` closes, instead of hiding it, when a fullscreen app runs on its monitor: it is
    /// tied to something the fullscreen app hides too (the dock's hover preview), and hidden it would hold that for good.
    /// `false` by default.
    fn closes_when_hidden(&self) -> bool {
        false
    }
    /// The user asked to pin (`Some(true)`) or unpin (`Some(false)`) the popup. Asked after every event and taken.
    fn take_pin_request(&mut self) -> Option<bool> {
        None
    }
    /// The popup has a text field: its input window gets `WM_CHAR` (`wants_text`), the system caret and the IME follow
    /// [`Content::caret`]. Asked at open and after every event. `false` by default.
    fn wants_text(&self) -> bool {
        false
    }
    /// Where the text is being typed, in screen pixels: the caret's rectangle (its height is the line's). The host puts a
    /// hidden system caret and the IME's windows there (`text`), asked after every redraw while `wants_text`, and only
    /// calls the system when the rectangle changed. `None` by default: no caret.
    fn caret(&self) -> Option<Rect> {
        None
    }
    /// The content moves (an open or close motion): the host holds a frame clock and sends [`Event::Frame`] on every tick
    /// until this turns `false`, which is asked after every event. Nothing runs at rest. `false` by default.
    ///
    /// When the host cannot make a frame clock it sends one [`Event::Frame`] with `now == i64::MAX` instead: "finish
    /// now", the content jumps to the end state of its motion (so it must not do arithmetic on `now` that can overflow,
    /// and must stop animating).
    fn animating(&self) -> bool {
        false
    }
}

// --- the host ---------------------------------------------------------------------------------------------------

/// A message of an input window, reduced to what the host cares about. Screen positions already.
#[derive(Clone, Copy, Debug)]
enum Raw {
    Event(Event),
    /// An event for the active popup only, from the app (`send_key`): pinned popups never hear it.
    ToActive(Event),
    /// Activation, focus or capture was lost.
    Lost,
    /// A window of the popup was activated.
    Activated,
    /// A close request of a window (Alt+F4) or the end of the app: the popup is over, pinned or not.
    Dismiss,
    /// A bar was clicked, or something asked for another popup: the active popup is over; pinned ones stay.
    DismissActive,
    /// A display, DPI or work-area change: an active popup is over, a pinned one is laid out again by the app.
    System,
    /// The pointer left a pinned popup's input window (`TrackMouseEvent`).
    Leave,
    /// The system time or time zone changed.
    TimeChanged,
    /// The GPU warm-up ended: windows that opened while it ran draw their overlay now.
    Redraw,
    /// What the content shows changed outside (`Content::external_changed`).
    External,
    /// The look the bars have changed (`set_look`).
    Look(Look),
    /// A refraction source has a frame (`on_backdrop_wake`).
    Backdrop,
    /// The deadline of a refraction window passed (`on_backdrop_deadline`).
    BackdropDeadline,
    /// The facts refraction depends on changed (`set_backdrop_facts`).
    Facts,
    /// A retry trigger: a source that failed starts again (`retry_refraction`).
    Retry,
    /// A tick of a popup's frame clock (`WPARAM` and `LPARAM` of the message, see `dbb_win::frame_clock::Frame`).
    Frame {
        wp: usize,
        lp: isize,
    },
}

/// A raw message and the input window it came from (0: for every popup, the app's broadcasts).
#[derive(Clone, Copy, Debug)]
struct Msg {
    win: isize,
    raw: Raw,
}

struct Host {
    content: Box<dyn Content>,
    windows: Vec<GlassWindow>,
    /// The size each window has had while this popup is open (`pool::window_size`): a window does not shrink meanwhile.
    floors: Vec<(i32, i32)>,
    visible: Vec<bool>,
    plans: Vec<Plan>,
    look: Look,
    /// The foreground window when the popup opened, or when a pinned popup was clicked (0: none).
    previous: isize,
    timer: Timer,
    /// The popup has the mouse capture: all its life when active, the length of a press when pinned.
    captured: bool,
    mode: Mode,
    /// A pinned popup is off the screen while a fullscreen app runs on its monitor.
    hidden: bool,
    /// `TrackMouseEvent` is armed on the first window (a pinned popup learns that the pointer left).
    tracking: bool,
    /// The content hid the glass at the last layout (`Content::glass_hidden`): only the input window shows.
    veiled: bool,
    /// The frame clock and its pacing, made when the content first animates (`host::motion`).
    pacer: Option<frame::Pacer<FrameClock>>,
    /// The frame clock could not be made (logged once): a content that animates is told to finish at once instead.
    no_clock: bool,
    /// Where the caret and the IME windows were put last (`host::motion`).
    caret: text::CaretTracker,
}

impl pin::Tagged for Host {
    fn tag(&self) -> Option<&'static str> {
        self.content.pin_id()
    }
}

impl Windowed for Host {
    fn owns(&self, window: isize) -> bool {
        Host::owns(self, window)
    }

    fn previous(&self) -> isize {
        self.previous
    }
}

/// What a host asks the list for after a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Stay,
    Close(CloseReason),
    /// The active popup becomes pinned.
    Pin,
    /// The pinned popup becomes the active one.
    Unpin,
}

/// Where the pointer is reported to be after it left a pinned popup: far from every control.
const FAR: i32 = -100_000;

/// The popup's one timer, on its first input window. `SetTimer` repeats until it is killed, so a timer that fired
/// must be killed (the content arms it again if it wants another tick): an open menu would wake every
/// `SUBMENU_DELAY_MS` otherwise.
#[derive(Default)]
struct Timer {
    armed: bool,
}

impl Timer {
    /// Starts (or restarts) the timer: one `WM_TIMER` after `ms` milliseconds, then every `ms` until [`Timer::kill`].
    fn arm(&mut self, window: HWND, ms: u32) {
        // SAFETY: our window; setting the same timer id again restarts it.
        unsafe { SetTimer(Some(window), TIMER_ID, ms.max(1), None) };
        self.armed = true;
    }

    fn kill(&mut self, window: HWND) {
        if self.armed {
            // SAFETY: our window.
            let _ = unsafe { KillTimer(Some(window), TIMER_ID) };
            self.armed = false;
        }
    }

    /// The timer fired: it is over until the content arms it again.
    fn fired(&mut self, window: HWND) {
        self.kill(window);
    }
}

/// How long a handed-over foreground window stays valid: the next popup is asked for by a posted message.
const HANDOVER_MS: u128 = 1000;

thread_local! {
    /// The window to return the foreground to, left by a popup whose pick opens another one (`Content::hands_over`).
    static HANDOVER: Cell<Option<(isize, Instant)>> = const { Cell::new(None) };
    /// The popups of the thread: the active one and the pinned ones.
    static HOSTS: RefCell<Hosts<Host>> = const { RefCell::new(Hosts::new()) };
    static QUEUE: RefCell<VecDeque<Msg>> = const { RefCell::new(VecDeque::new()) };
    static PUMPING: Cell<bool> = const { Cell::new(false) };
    /// What the app last told the popups about refraction (`set_backdrop_facts`). Default: option B.
    static FACTS: RefCell<backdrop::Facts> = RefCell::new(backdrop::Facts::default());
    /// The windows of closed popups that hold a refraction source, parked for the next popup (see `pool`).
    static POOL: RefCell<pool::Pool<GlassWindow>> = const { RefCell::new(pool::Pool::new()) };
}

#[cfg(test)]
mod tests;
