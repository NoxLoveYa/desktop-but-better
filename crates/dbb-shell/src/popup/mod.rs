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

#![allow(dead_code)] // first callers: the menu wiring (W14) and the popovers (M3)

pub mod backdrop;
pub mod pin;
pub mod place;
pub mod pool;
pub mod screen;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::time::Instant;

use dbb_glass::{RectF, Shape};
use dbb_win::{
    backdrop::Rect,
    comp::CompHost,
    hit_test::{glass_spans, Span},
};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        Graphics::Gdi::ClientToScreen,
        UI::{
            Input::KeyboardAndMouse::{
                GetCapture, ReleaseCapture, SetCapture, TrackMouseEvent, TME_CANCEL, TME_LEAVE,
                TRACKMOUSEEVENT,
            },
            WindowsAndMessaging::{
                DefWindowProcW, GetForegroundWindow, GetWindowLongPtrW, IsIconic, IsWindow,
                IsWindowVisible, KillTimer, SetForegroundWindow, SetTimer, GWL_EXSTYLE,
                WM_ACTIVATE, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_DISPLAYCHANGE, WM_DPICHANGED,
                WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP,
                WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL,
                WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER, WS_EX_NOACTIVATE,
            },
        },
    },
};

use pin::{Hosts, Lost, Mode, Windowed};
pub use place::Anchor;

use crate::glass_window::{GlassWindow, Look, PopupSpec};

const CLASS_INPUT: PCWSTR = w!("DesktopButBetter.PopupInput");
/// The id of the one timer a popup has (on the first window).
const TIMER_ID: usize = 0x5050;
/// `SPI_SETWORKAREA` and `SPI_SETHIGHCONTRAST`: the `WM_SETTINGCHANGE` values that move or repaint the world under us.
const SPI_SETWORKAREA: usize = 0x2F;
const SPI_SETHIGHCONTRAST: usize = 0x43;
/// `WM_MOUSELEAVE` (the `TrackMouseEvent` notification; the constant lives in a feature we do not use).
const WM_MOUSELEAVE: u32 = 0x02A3;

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
    /// `primary`: the left button.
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
    /// The wheel turned with the pointer at (`x`, `y`): `delta` in wheel units (120 per notch, positive away from the
    /// user).
    Wheel {
        x: i32,
        y: i32,
        delta: i32,
    },
    /// A key went down: the virtual-key code (`VK_*`).
    Key(u32),
    /// A character was typed (not control characters).
    Char(char),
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
    /// The popup is on screen: the timer it wants from the start (the calendar's midnight). No timer by default.
    fn opened(&mut self) -> TimerRequest {
        TimerRequest::Keep
    }
    /// The popup is gone (windows destroyed, foreground returned). A pick is posted to the app from here.
    fn closed(&mut self, reason: CloseReason);
    /// The widget this popup shows when it can be pinned: the pinned list holds one popup per widget, and asking for the
    /// widget again while it is pinned closes it. `None` (a menu) cannot be pinned.
    fn pin_id(&self) -> Option<&'static str> {
        None
    }
    /// The user asked to pin (`Some(true)`) or unpin (`Some(false)`) the popup. Asked after every event and taken.
    fn take_pin_request(&mut self) -> Option<bool> {
        None
    }
}

// --- the host ---------------------------------------------------------------------------------------------------

/// A message of an input window, reduced to what the host cares about. Screen positions already.
#[derive(Clone, Copy, Debug)]
enum Raw {
    Event(Event),
    /// Activation, focus or capture was lost.
    Lost,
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

fn hwnd(h: isize) -> HWND {
    HWND(h as *mut _)
}

/// Runs `f` with the messages of the popup windows held back, then handles them: windows made or destroyed inside `f`
/// send messages (activation, focus, capture) that must not reach a handler while the host list is half changed.
fn held<R>(f: impl FnOnce() -> R) -> R {
    let outer = PUMPING.replace(true);
    let result = f();
    if !outer {
        PUMPING.set(false);
        pump();
    }
    result
}

/// Opens `content` as the active popup: windows made, shown, the foreground and the mouse taken. Closes the active popup
/// that is open; pinned popups stay.
pub fn open(ctx: &Context<'_>, content: Box<dyn Content>) -> Result<(), String> {
    // First, before anything can fail: the handover is used once, by this open, whatever comes of it.
    let handover = take_handover();
    dismiss();
    // The foreground may be a pinned popup the user clicked: what to go back to is the window it took it from.
    let handover = handover.or_else(|| pinned_previous(foreground_now()));
    let result = held(|| {
        Host::build(ctx, content, handover, Mode::Active, &[]).map(|host| {
            let displaced = HOSTS.with(|h| h.borrow_mut().open_active(host));
            debug_assert!(displaced.is_none(), "dismiss left an active popup");
        })
    });
    if result.is_err() {
        // No popup will give the foreground back: do it here.
        if let Some(window) = handover {
            restore_foreground(window);
        }
    }
    result
}

/// Opens `content` already pinned: shown where it is, never activated. Nothing happens when its widget is pinned already.
/// `fullscreen`: the devices with a fullscreen app (as in [`sync_pinned`]): on one of them it starts hidden.
pub fn open_pinned(
    ctx: &Context<'_>,
    content: Box<dyn Content>,
    fullscreen: &[String],
) -> Result<(), String> {
    if let Some(id) = content.pin_id() {
        // Before any window is made.
        if HOSTS
            .try_with(|h| h.try_borrow().is_ok_and(|h| h.has_pinned(id)))
            .unwrap_or(false)
        {
            return Ok(());
        }
    }
    held(|| {
        let host = Host::build(
            ctx,
            content,
            None,
            Mode::Pinned { engaged: false },
            fullscreen,
        )?;
        if let Some(duplicate) = HOSTS.with(|h| h.borrow_mut().add_pinned(host)) {
            duplicate.close(CloseReason::Dismissed);
        }
        Ok(())
    })
}

/// Closes the active popup, if any, without a pick (a bar was clicked, another popup is asked for). Pinned popups stay.
pub fn dismiss() {
    if is_open() {
        dispatch(Raw::DismissActive);
    }
}

/// Closes every popup, pinned ones too: the app ends. The pool of parked windows goes with them.
pub fn dismiss_all() {
    if any_open() {
        dispatch(Raw::Dismiss);
    }
    clear_pool();
}

/// Releases every parked window (their sources stop, on threads of their own).
fn clear_pool() {
    let gone = POOL
        .try_with(|p| {
            p.try_borrow_mut()
                .map(|mut p| p.drain())
                .unwrap_or_default()
        })
        .unwrap_or_default();
    release(gone);
}

/// Releases the parked windows that have waited out [`pool::KEEP`]. The app's deadline timer calls it (see
/// [`backdrop_deadline`]).
fn sweep_pool() {
    let now = Instant::now();
    let gone = POOL
        .try_with(|p| {
            p.try_borrow_mut()
                .map(|mut p| p.expire(now))
                .unwrap_or_default()
        })
        .unwrap_or_default();
    release(gone);
}

/// Drops windows: their mirrors stop (the capture sessions and hook threads end on a thread of their own, the windows
/// are destroyed here) and the messages that destroying sends are held until the list is whole again.
fn release(windows: Vec<GlassWindow>) {
    if !windows.is_empty() {
        log::debug!("popup pool: {} window(s) released", windows.len());
        held(|| drop(windows));
    }
}

/// Closes the pinned popup of widget `id`, if there is one (asking for a pinned widget again closes it). `true` when
/// one was closed.
pub fn close_pinned(id: &str) -> bool {
    let host = HOSTS
        .try_with(|h| h.try_borrow_mut().ok().and_then(|mut h| h.take_pinned(id)))
        .ok()
        .flatten();
    match host {
        Some(host) => {
            held(|| host.close(CloseReason::Dismissed));
            true
        }
        None => false,
    }
}

/// The widgets that are pinned now.
pub fn pinned_ids() -> Vec<&'static str> {
    HOSTS
        .try_with(|h| {
            h.try_borrow()
                .map(|h| h.pinned.iter().filter_map(|p| p.content.pin_id()).collect())
                .unwrap_or_default()
        })
        .unwrap_or_default()
}

/// The monitors changed or a fullscreen app came or went. `present`: the devices that exist now; `fullscreen`: the ones
/// with a fullscreen app. A pinned popup on a monitor that is gone closes; one on a monitor with a fullscreen app is
/// hidden (bars drop out of topmost there, a popup would stay over the app) and comes back with it.
pub fn sync_pinned(present: &[String], fullscreen: &[String]) {
    // Held from the first borrow: hiding a window sends messages (activation, capture) that would reach `pump` while the
    // list is borrowed, and be lost; held, they wait in the queue until the borrow is over.
    held(|| {
        let gone: Vec<Host> = HOSTS
            .try_with(|h| {
                let Ok(mut hosts) = h.try_borrow_mut() else {
                    return Vec::new();
                };
                let mut gone = Vec::new();
                let mut i = 0;
                while i < hosts.pinned.len() {
                    // No device: the popup is on no monitor at all (its monitor was removed).
                    match hosts.pinned[i].device() {
                        Some(device) if present.contains(&device) => {
                            let hide = fullscreen.contains(&device);
                            hosts.pinned[i].set_hidden(hide);
                            i += 1;
                        }
                        _ => gone.push(hosts.pinned.remove(i)),
                    }
                }
                gone
            })
            .unwrap_or_default();
        for host in gone {
            host.close(CloseReason::Dismissed);
        }
    });
}

/// Tells the open popups, if any, that the system time or time zone changed. Not from inside the message that reports it
/// (the sender may be waiting): post it to the app and call this from there.
pub fn time_changed() {
    if any_open() {
        dispatch(Raw::TimeChanged);
    }
}

/// Tells the open popups, if any, that what they show changed outside them (the volume, from the audio worker's message).
pub fn content_changed() {
    if any_open() {
        dispatch(Raw::External);
    }
}

/// The look the open popups, if any, are drawn with changed (a system setting, the scheme their dock follows from the
/// backdrop). Drawn again only when it differs from the one in use.
pub fn set_look(look: Look) {
    if any_open() {
        dispatch(Raw::Look(look));
    }
}

/// The GPU became ready (or the wait for it was given up): open popups that were drawn without their overlay draw it
/// now. Called from the app's `WM_APP_SYSTEM` handler, not from a window procedure.
pub fn redraw() {
    if any_open() {
        dispatch(Raw::Redraw);
    }
}

/// The facts refraction depends on (the setting, the environment, the monitors, the fullscreen apps, the bars' windows).
/// Remembered for the popups that open later; the open ones follow at once (a source starts, pauses or stops). Called by
/// the app wherever it tells the bars (`App::sync_refraction`). The same facts again change nothing.
pub fn set_backdrop_facts(facts: backdrop::Facts) {
    // `Some(keeps_pool)` when the facts changed.
    let changed = FACTS
        .try_with(|f| {
            let mut f = f.borrow_mut();
            if *f == facts {
                return None;
            }
            let keeps_pool = f.keeps_pool(&facts);
            *f = facts;
            Some(keeps_pool)
        })
        .unwrap_or(None);
    let Some(keeps_pool) = changed else { return };
    if !keeps_pool {
        clear_pool();
    }
    if any_open() {
        dispatch(Raw::Facts);
    }
}

/// A refraction source of a popup has a frame (or its capture closed): the popup windows take the frame of their own
/// source. Called from the app's backdrop wake-up, for every source of the process.
pub fn on_backdrop_wake() {
    wake_parked();
    if any_open() {
        dispatch(Raw::Backdrop);
    }
}

/// The deadline timer fired: a capped frame, a first-frame wait or a fade step of a popup window is due.
pub fn on_backdrop_deadline() {
    sweep_pool();
    if any_open() {
        dispatch(Raw::BackdropDeadline);
    }
}

/// The earliest instant a popup window needs the thread for its refraction (see `GlassWindow::backdrop_deadline`), or
/// the pool needs it to release a parked window; `None` while nothing waits, which is always so without an open popup
/// and a parked window.
pub fn backdrop_deadline() -> Option<Instant> {
    let open = HOSTS
        .try_with(|h| {
            let hosts = h.try_borrow().ok()?;
            hosts
                .active
                .iter()
                .chain(hosts.pinned.iter())
                .filter_map(Host::backdrop_deadline)
                .min()
        })
        .ok()
        .flatten();
    let parked = POOL
        .try_with(|p| p.try_borrow().ok().and_then(|p| p.deadline()))
        .ok()
        .flatten();
    [open, parked].into_iter().flatten().min()
}

/// A retry trigger (unlock, display change): a popup whose source failed starts it again.
pub fn retry_refraction() {
    if any_open() {
        dispatch(Raw::Retry);
    }
}

/// `window` has the mouse capture.
fn holds_capture(window: isize) -> bool {
    // SAFETY: a plain call.
    window != 0 && unsafe { GetCapture() }.0 as isize == window
}

/// Releases the mouse capture when `window` holds it; a capture another window took is left alone.
fn release_capture_of(window: isize) {
    if holds_capture(window) {
        // SAFETY: a plain call.
        let _ = unsafe { ReleaseCapture() };
    }
}

fn foreground_now() -> isize {
    // SAFETY: a plain call.
    unsafe { GetForegroundWindow() }.0 as isize
}

/// The window a pinned popup took the foreground from, when `foreground` is one of its windows.
fn pinned_previous(foreground: isize) -> Option<isize> {
    if foreground == 0 {
        return None;
    }
    HOSTS
        .try_with(|h| {
            h.try_borrow()
                .ok()?
                .pinned
                .iter()
                .find(|p| p.owns(foreground))
                .map(|p| p.previous)
                .filter(|p| *p != 0)
        })
        .ok()
        .flatten()
}

/// The window a closed popup left for the next one to return the foreground to, once.
fn take_handover() -> Option<isize> {
    let (window, at) = HANDOVER.with(Cell::take)?;
    // SAFETY: a plain call with a handle by value; a stale handle fails.
    let alive = window != 0 && unsafe { IsWindow(Some(hwnd(window))) }.as_bool();
    (alive && at.elapsed().as_millis() < HANDOVER_MS).then_some(window)
}

/// The popup that was to open (and take over the handed-over window) will not: gives the foreground back to the window
/// the closed popup left, once. Nothing happens without a fresh handover.
pub fn return_handover() {
    if let Some(window) = take_handover() {
        restore_foreground(window);
    }
}

/// `SetForegroundWindow(window)` when it is still a window the user can be given back (alive, visible, not minimised).
fn restore_foreground(window: isize) {
    if window == 0 {
        return;
    }
    let prev = hwnd(window);
    // SAFETY: plain calls with a handle by value; a stale handle fails.
    unsafe {
        if IsWindow(Some(prev)).as_bool()
            && IsWindowVisible(prev).as_bool()
            && !IsIconic(prev).as_bool()
        {
            let _ = SetForegroundWindow(prev);
        }
    }
}

/// An active popup is open (or being handled right now). Pinned popups do not count: the dock's auto-hide and the
/// menus ask whether something holds the foreground.
pub fn is_open() -> bool {
    // An error means the thread-local is being destroyed (the host's windows send messages while it drops): no popup.
    HOSTS
        .try_with(|h| h.try_borrow().map_or(true, |hosts| hosts.active.is_some()))
        .unwrap_or(false)
}

/// A popup is open, active or pinned (or being handled right now).
pub fn any_open() -> bool {
    HOSTS
        .try_with(|h| {
            h.try_borrow().map_or(true, |hosts| {
                hosts.active.is_some() || !hosts.pinned.is_empty()
            })
        })
        .unwrap_or(false)
}

fn dispatch(raw: Raw) {
    dispatch_from(0, raw);
}

fn dispatch_from(win: isize, raw: Raw) {
    // The queue is gone during thread-local destruction: the message has nobody to handle it.
    if QUEUE
        .try_with(|q| q.borrow_mut().push_back(Msg { win, raw }))
        .is_err()
    {
        return;
    }
    pump();
}

/// Handles the queued messages one at a time, outside any borrow of the hosts. Not re-entered: a message that arrives
/// while a handler runs (sent by `SetWindowPos`, `ShowWindow`...) is picked up by the loop already running.
fn pump() {
    if PUMPING.replace(true) {
        return;
    }
    while let Some(msg) = QUEUE
        .try_with(|q| q.borrow_mut().pop_front())
        .ok()
        .flatten()
    {
        let closed = HOSTS.try_with(|h| {
            // The host list is borrowed by whoever called us: the message waits for the next pump, in its place.
            let Ok(mut hosts) = h.try_borrow_mut() else {
                return None;
            };
            Some(step(&mut hosts, msg, &foreground_now))
        });
        let closed = match closed {
            Ok(Some(closed)) => closed,
            Ok(None) => {
                let _ = QUEUE.try_with(|q| q.borrow_mut().push_front(msg));
                break;
            }
            // The thread-local is being destroyed: nobody to handle it.
            Err(_) => Vec::new(),
        };
        for (host, reason) in closed {
            host.close(reason);
        }
    }
    PUMPING.set(false);
}

/// Gives `msg` to the popups it is for (the one window's, or every popup's) and applies what they ask the list for. The
/// popups that are over are returned, out of the list, to be closed outside the borrow.
fn step(
    hosts: &mut Hosts<Host>,
    msg: Msg,
    foreground: &dyn Fn() -> isize,
) -> Vec<(Host, CloseReason)> {
    let mut closed = Vec::new();
    let for_it = |host: &Host| msg.win == 0 || host.owns(msg.win);
    // A press that makes a pinned popup take the foreground: the window to go back to is the user's, resolved through the
    // list before anything is activated (the foreground may be another pinned popup that is about to let it go).
    let user_window = if matches!(msg.raw, Raw::Event(Event::MouseDown { .. }))
        && hosts.pinned.iter().any(&for_it)
    {
        hosts.user_window(foreground()).unwrap_or(0)
    } else {
        0
    };
    // A pin request comes from an event of one window, so the active popup and the pinned ones are never both asking
    // to move in one message.
    let active = match hosts.active.as_mut() {
        Some(host) if for_it(host) => host.handle(msg.raw, 0),
        _ => Outcome::Stay,
    };
    let mut pinned = Vec::new();
    for (i, host) in hosts.pinned.iter_mut().enumerate() {
        if for_it(host) {
            let outcome = host.handle(msg.raw, user_window);
            if outcome != Outcome::Stay {
                pinned.push((i, outcome));
            }
        }
    }
    // Last to first, so the indexes of the ones still to do stay right.
    for (i, outcome) in pinned.into_iter().rev() {
        match outcome {
            Outcome::Close(reason) => closed.push((hosts.pinned.remove(i), reason)),
            Outcome::Unpin => {
                hosts.pinned[i].unpin(user_window);
                closed.extend(
                    hosts
                        .unpin(i)
                        .map(|displaced| (displaced, CloseReason::Dismissed)),
                );
            }
            Outcome::Stay | Outcome::Pin => {}
        }
    }
    match active {
        Outcome::Close(reason) => closed.extend(hosts.active.take().map(|host| (host, reason))),
        Outcome::Pin => {
            if let Some(host) = hosts.active.as_mut() {
                host.pin();
            }
            hosts.pin_active();
        }
        Outcome::Stay | Outcome::Unpin => {}
    }
    closed
}

impl Host {
    /// `handover`: the window the previous popup left to return to (its pick opened this one), taken by `open`.
    /// `fullscreen`: a pinned popup on one of these devices starts hidden (nothing is shown over the fullscreen app).
    fn build(
        ctx: &Context<'_>,
        mut content: Box<dyn Content>,
        handover: Option<isize>,
        mode: Mode,
        fullscreen: &[String],
    ) -> Result<Self, String> {
        let plans = content.plan();
        let first = plans
            .first()
            .ok_or("popup: the content has no window")?
            .outer();
        let n = content.max_levels().max(plans.len()).max(1);
        let active = !mode.is_pinned();
        // The window of each level, in buckets (`pool`): a level that is not planned yet has the first one's size.
        let wanted: Vec<Rect> = (0..n)
            .map(|i| pool::bucketed(plans.get(i).map_or(first, Plan::outer)))
            .collect();
        let sizes: Vec<(i32, i32)> = wanted.iter().map(|r| pool::size_of(*r)).collect();
        // Windows of closed popups first: each has a source whose session is already paid for.
        let mut parked = take_parked(&sizes, Self::device_of(&plans).as_deref());
        let mut windows = Vec::with_capacity(n);
        let mut floors = Vec::with_capacity(n);
        for (i, rect) in wanted.iter().enumerate() {
            // A pinned popup never activates until it is clicked (`engage`).
            let activatable = i == 0 && active;
            // A parked window whose source ended meanwhile (the capture closed) has nothing to keep: a new one takes its place.
            let window = match parked[i].take().filter(GlassWindow::has_source) {
                Some(mut window) => {
                    window.set_activatable(activatable);
                    // A window that is a little larger than the popup needs keeps its size (no new session).
                    let have = pool::size_of(window.rect());
                    floors.push(if pool::fits(have, sizes[i]) {
                        have
                    } else {
                        (0, 0)
                    });
                    Ok(window)
                }
                None => {
                    floors.push((0, 0));
                    GlassWindow::new_popup(
                        ctx.host,
                        &PopupSpec {
                            input_class: CLASS_INPUT,
                            input_proc,
                            activatable,
                        },
                        *rect,
                    )
                }
            };
            match window {
                Ok(window) => windows.push(window),
                Err(e) => {
                    // What was taken waits for the next popup instead of being lost.
                    park_windows(
                        windows
                            .into_iter()
                            .chain(parked.into_iter().flatten())
                            .collect(),
                        &|_| false,
                        None,
                    );
                    return Err(e);
                }
            }
        }
        // The window the previous popup left to return to (its pick opened this one), else the foreground now. A pinned
        // popup takes nothing, so has nothing to return.
        let previous = if active {
            handover.unwrap_or_else(foreground_now)
        } else {
            0
        };
        let mut host = Host {
            content,
            visible: vec![false; n],
            windows,
            floors,
            plans: Vec::new(),
            look: ctx.look,
            previous,
            timer: Timer::default(),
            captured: false,
            mode,
            hidden: false,
            tracking: false,
        };
        host.hidden =
            mode.is_pinned() && Host::device_of(&plans).is_some_and(|d| fullscreen.contains(&d));
        host.sync(plans);
        let timer = host.content.opened();
        host.apply_timer(timer);
        if active {
            host.capture();
        }
        Ok(host)
    }

    /// The first window owns the mouse; released by `release` or `close`.
    fn capture(&mut self) {
        // SAFETY: our window.
        unsafe { SetCapture(hwnd(self.windows[0].input_hwnd())) };
        self.captured = true;
    }

    /// This popup's first window has the mouse capture now (not just "it was taken once").
    fn has_capture(&self) -> bool {
        holds_capture(self.windows[0].input_hwnd())
    }

    /// Lets go of the capture, only if it is still this popup's: another window may hold it by now (a menu, a drag).
    fn release(&mut self) {
        if self.captured {
            release_capture_of(self.windows[0].input_hwnd());
            self.captured = false;
        }
    }

    /// One of the popup's windows is `window` (an input window or a visible one).
    fn owns(&self, window: isize) -> bool {
        window != 0
            && self
                .windows
                .iter()
                .any(|w| w.hwnd() == window || w.input_hwnd() == window)
    }

    /// The monitor (`\\.\DISPLAY1`) the popup is on, by the middle of its first glass. `None`: on no monitor.
    fn device(&self) -> Option<String> {
        Self::device_of(&self.plans)
    }

    fn device_of(plans: &[Plan]) -> Option<String> {
        let glass = plans.first()?.glass;
        screen::device_at(
            (glass.left + glass.right) / 2,
            (glass.top + glass.bottom) / 2,
        )
    }

    /// A pinned popup goes off the screen (a fullscreen app on its monitor) or comes back.
    fn set_hidden(&mut self, hidden: bool) {
        if self.hidden == hidden {
            return;
        }
        self.hidden = hidden;
        if hidden {
            for (window, visible) in self.windows.iter_mut().zip(&mut self.visible) {
                if *visible {
                    window.hide_popup();
                    *visible = false;
                }
            }
            self.release();
            self.tracking = false;
        } else {
            // Back where it is, in the plans it had.
            let plans = std::mem::take(&mut self.plans);
            self.sync(plans);
        }
    }

    /// The active popup becomes pinned: the mouse and the foreground go back, nothing is held.
    fn pin(&mut self) {
        self.release();
        self.windows[0].set_activatable(false);
        // SAFETY: a plain call.
        let nobody_in_front = unsafe { GetForegroundWindow() }.0.is_null();
        if pin::should_restore(
            self.previous,
            false,
            false,
            self.foreground_is_ours(),
            nobody_in_front,
        ) {
            restore_foreground(self.previous);
        }
        self.previous = 0;
        self.mode = self.mode.pin();
    }

    /// The pinned popup becomes the active one: it takes the foreground and the mouse like a popup just opened.
    /// `user_window`: the window the user had (`Hosts::user_window`), 0 when unknown.
    fn unpin(&mut self, user_window: isize) {
        self.mode = self.mode.unpin();
        self.windows[0].set_activatable(true);
        if !self.foreground_is_ours() {
            if user_window != 0 {
                self.previous = user_window;
            }
            if !self.windows[0].activate() {
                log::warn!("popup: the foreground was not given to the unpinned popup; keyboard input will not reach it");
            }
        }
        self.release();
        self.capture();
    }

    /// A press on a pinned popup: it takes the foreground so the keyboard reaches it, remembering the window it took it
    /// from (`user_window`, see `Hosts::user_window`: never another pinned popup). It lets go when the user goes elsewhere
    /// (`disengage`).
    fn engage(&mut self, user_window: isize) {
        if !self.foreground_is_ours() && user_window != 0 {
            self.previous = user_window;
        }
        self.windows[0].set_activatable(true);
        if !self.windows[0].activate() {
            log::warn!("popup: the foreground was not given to the pinned popup; keyboard input will not reach it");
        }
        self.mode = Mode::Pinned { engaged: true };
    }

    fn disengage(&mut self) {
        // The foreground went elsewhere (to the user's program, or to another pinned popup that took the window over):
        // nothing is left to give back.
        self.previous = 0;
        self.windows[0].set_activatable(false);
        self.mode = Mode::Pinned { engaged: false };
    }

    /// What a pinned popup does with the pointer: it learns that the pointer left, and a press holds the capture until the
    /// button goes up (a slider drag goes on outside the popup).
    fn pinned_pointer(&mut self, event: Event, user_window: isize) {
        match event {
            Event::MouseMove { .. } if !self.tracking => {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd(self.windows[0].input_hwnd()),
                    dwHoverTime: 0,
                };
                // SAFETY: a live local and our window; the message `WM_MOUSELEAVE` comes once.
                self.tracking = unsafe { TrackMouseEvent(&mut track) }.is_ok();
            }
            Event::MouseDown { .. } => {
                if self.mode.press_engages() {
                    self.engage(user_window);
                }
                if !self.captured || !self.has_capture() {
                    self.capture();
                }
            }
            Event::MouseUp { .. } => self.release(),
            _ => {}
        }
    }

    /// Puts the windows where `plans` says, paints them and shows the ones that are new. Hides the ones past the end.
    fn sync(&mut self, plans: Vec<Plan>) {
        if self.hidden {
            // Nothing is on screen (a fullscreen app): drawn when it comes back (`set_hidden`).
            self.plans = plans;
            return;
        }
        let n = plans.len().min(self.windows.len());
        for (i, plan) in plans.iter().take(n).enumerate() {
            // The window is the glass and its film grown to whole buckets: a new size of the glass inside the bucket
            // changes nothing under the source (no new session, no new swap chain).
            let outer = pool::bucketed(plan.outer());
            let size = pool::window_size(pool::size_of(outer), self.floors[i]);
            self.floors[i] = size;
            let outer = Rect {
                right: outer.left + size.0,
                bottom: outer.top + size.1,
                ..outer
            };
            let moved = self.plans.get(i) != Some(plan);
            let window = &mut self.windows[i];
            window.set_look(self.look);
            if let Err(e) = window.move_to(outer) {
                log::warn!("popup: move_to: {e}");
            }
            // The monitor (and the fullscreen app on it) of a window that is new or moved; before the draw, so a source
            // for the right monitor starts when the window shows.
            if moved {
                feed(window, plan.glass);
            }
            let spans = rounded_spans(
                plan.glass.width(),
                plan.glass.height(),
                plan.radius,
                plan.margin,
            );
            if let Err(e) = window.set_input(&spans) {
                log::warn!("popup: set_input: {e}");
            }
            // The look in use: with the scheme of the backdrop while refraction follows it.
            let look = *window.look();
            self.content.paint(i, window, plan.glass_in_window(), &look);
            window.draw();
            if !self.visible[i] && !self.hidden {
                if !window.show_popup(i == 0 && !self.mode.is_pinned()) {
                    log::warn!("popup: the foreground was not given to the popup, not even by joining the foreground thread; keyboard input will not reach it");
                }
                self.visible[i] = true;
            }
        }
        for i in n..self.windows.len() {
            if self.visible[i] {
                self.windows[i].hide_popup();
                self.visible[i] = false;
            }
        }
        self.plans = plans;
    }

    /// The facts changed: every window takes the monitor it is on, the fullscreen state and the setting again.
    fn feed_all(&mut self) {
        for (i, window) in self.windows.iter_mut().enumerate() {
            if let Some(plan) = self.plans.get(i).or(self.plans.first()) {
                feed(window, plan.glass);
            }
        }
        self.after_backdrop();
    }

    /// A source woke the thread, a deadline passed or the facts changed: when that moved the scheme a window is drawn
    /// with (the backdrop's luma, or back to the app's after a fall back to option B) the content is drawn again.
    fn after_backdrop(&mut self) {
        // Every window's flag is taken (not `any`, which stops at the first).
        let mut changed = false;
        for window in &mut self.windows {
            changed |= window.take_look_changed();
        }
        if changed {
            self.repaint();
        }
    }

    /// The content again for the plans it has, with the look each window is drawn with now. Nothing moves.
    fn repaint(&mut self) {
        if self.hidden {
            return;
        }
        for (i, plan) in self.plans.iter().enumerate().take(self.windows.len()) {
            if !self.visible[i] {
                continue;
            }
            let window = &mut self.windows[i];
            let look = *window.look();
            self.content.paint(i, window, plan.glass_in_window(), &look);
            window.draw();
        }
    }

    /// The earliest deadline of the refraction of this popup's windows.
    fn backdrop_deadline(&self) -> Option<Instant> {
        self.windows
            .iter()
            .filter_map(GlassWindow::backdrop_deadline)
            .min()
    }

    fn over_glass(&self, x: i32, y: i32) -> bool {
        self.plans.iter().any(|p| {
            x >= p.glass.left && x < p.glass.right && y >= p.glass.top && y < p.glass.bottom
        })
    }

    /// One of the popup's own windows is the foreground window.
    fn foreground_is_ours(&self) -> bool {
        // SAFETY: a plain call.
        let fg = unsafe { GetForegroundWindow() }.0 as isize;
        fg != 0
            && self
                .windows
                .iter()
                .any(|w| w.hwnd() == fg || w.input_hwnd() == fg)
    }

    /// What the popup asks the list for: `Close` when it is over, `Pin` or `Unpin` when the user asked to move it.
    /// `user_window`: for a press on a pinned popup, the window the user had (see `Hosts::user_window`), else 0.
    fn handle(&mut self, raw: Raw, user_window: isize) -> Outcome {
        let reply = match raw {
            Raw::Dismiss => return Outcome::Close(CloseReason::Dismissed),
            Raw::DismissActive => {
                return if self.mode.is_pinned() {
                    Outcome::Stay
                } else {
                    Outcome::Close(CloseReason::Dismissed)
                };
            }
            Raw::System => {
                return if self.mode.system_change_closes() {
                    Outcome::Close(CloseReason::Dismissed)
                } else {
                    Outcome::Stay
                };
            }
            Raw::Lost => {
                // The capture may be what went: a flag that says "held" would keep a pinned popup from taking it again.
                if self.captured && !self.has_capture() {
                    self.captured = false;
                }
                match self.mode.on_lost(self.foreground_is_ours()) {
                    Lost::Close => return Outcome::Close(CloseReason::Dismissed),
                    // The user went to another program: a pinned popup lets the foreground go and stays.
                    Lost::Disengage => {
                        self.disengage();
                        self.content.event(Event::CaptureLost)
                    }
                    // The popup keeps the foreground but lost the mouse capture (or focus): the button-up that would end a
                    // press or a drag may never arrive.
                    Lost::Stay => self.content.event(Event::CaptureLost),
                }
            }
            Raw::Leave => {
                self.tracking = false;
                self.content.event(Event::MouseMove { x: FAR, y: FAR })
            }
            Raw::Event(Event::MouseDown { x, y, .. })
                if self.mode.outside_press_closes() && !self.over_glass(x, y) =>
            {
                return Outcome::Close(CloseReason::Dismissed);
            }
            Raw::Event(event) => {
                if event == Event::Timer {
                    let window = self.timer_window();
                    self.timer.fired(window);
                }
                if self.mode.is_pinned() {
                    self.pinned_pointer(event, user_window);
                }
                self.content.event(event)
            }
            Raw::TimeChanged => self.content.time_changed(),
            Raw::External => self.content.external_changed(),
            Raw::Redraw => {
                // A window with nothing owed costs a flag test.
                for window in &mut self.windows {
                    window.draw();
                }
                return Outcome::Stay;
            }
            Raw::Look(look) => {
                if look != self.look {
                    self.look = look;
                    Reply {
                        redraw: true,
                        ..Reply::IDLE
                    }
                } else {
                    return Outcome::Stay;
                }
            }
            Raw::Backdrop => {
                for window in &mut self.windows {
                    window.on_backdrop_wake();
                }
                self.after_backdrop();
                return Outcome::Stay;
            }
            Raw::BackdropDeadline => {
                for window in &mut self.windows {
                    window.on_backdrop_deadline();
                }
                self.after_backdrop();
                return Outcome::Stay;
            }
            Raw::Facts => {
                self.feed_all();
                return Outcome::Stay;
            }
            Raw::Retry => {
                for window in &mut self.windows {
                    window.retry_refraction();
                }
                self.after_backdrop();
                return Outcome::Stay;
            }
        };
        if reply.close {
            return Outcome::Close(CloseReason::Content);
        }
        if reply.redraw {
            let plans = self.content.plan();
            if plans.is_empty() {
                return Outcome::Close(CloseReason::Content);
            }
            self.sync(plans);
        }
        self.apply_timer(reply.timer);
        match self.content.take_pin_request() {
            Some(true) if !self.mode.is_pinned() => Outcome::Pin,
            Some(false) if self.mode.is_pinned() => Outcome::Unpin,
            _ => Outcome::Stay,
        }
    }

    /// The window the timer runs on.
    fn timer_window(&self) -> HWND {
        hwnd(self.windows[0].input_hwnd())
    }

    fn apply_timer(&mut self, request: TimerRequest) {
        let window = self.timer_window();
        match request {
            TimerRequest::Keep => {}
            TimerRequest::Cancel => self.timer.kill(window),
            TimerRequest::Arm(ms) => self.timer.arm(window, ms),
        }
    }

    /// Releases everything, returns the foreground and tells the content. The host is already out of `HOST`.
    fn close(mut self, reason: CloseReason) {
        let window = self.timer_window();
        self.timer.kill(window);
        self.release();
        // A pick that opens another popup at once keeps the foreground away from the user's window (it would flip
        // there and straight back): the next popup takes over the window to return to.
        let handed_over = reason == CloseReason::Content && self.content.hands_over();
        if handed_over {
            HANDOVER.with(|h| h.set(Some((self.previous, Instant::now()))));
        }
        // Back to the window the user had, but only if nobody else took the foreground since (a click on another
        // program is the user's choice and stays). A pinned popup that was not clicked never took it.
        // SAFETY: a plain call.
        let nobody_in_front = unsafe { GetForegroundWindow() }.0.is_null();
        // A pick that hands the foreground to an app (its tray menu) is not given back: the app takes it itself, and a
        // restore here would run between its grant and its `SetForegroundWindow`, or after it.
        let to_app = reason == CloseReason::Content && self.content.gives_foreground();
        if pin::should_restore(
            self.previous,
            handed_over,
            to_app,
            self.foreground_is_ours(),
            nobody_in_front,
        ) {
            restore_foreground(self.previous);
        }
        let mut content = std::mem::replace(&mut self.content, Box::new(Gone));
        // A source that was waiting for a frame leaves its deadline behind: the app sets its timer again (a menu that
        // closes before its first frame cancels the start with its windows, and no timer stays armed for it).
        let waiting = self.backdrop_deadline().is_some();
        let device = self.device();
        let windows = std::mem::take(&mut self.windows);
        let visible = std::mem::take(&mut self.visible);
        if self.tracking {
            if let Some(first) = windows.first() {
                cancel_tracking(first.input_hwnd());
            }
        }
        // Our windows come off the screen first (a plain hide each), then the pick is reported: a content that hands the
        // foreground to an app (its grant and its posts) must come last, with nothing of ours left that could take it back.
        // Nothing slow stands between the click and the app hearing of it: the pool, the hook threads and the destroying of
        // windows follow the report.
        let closed = pool::close_and_report(
            windows,
            &|i| visible.get(i).copied().unwrap_or(false),
            |ids| {
                forget_messages_of(ids);
                content.closed(reason);
            },
        );
        // The windows that hold a session wait for the next popup; the others go.
        let parked = store_closed(closed, device);
        if waiting || parked {
            // The app sets its one deadline timer again: a parked window is released after `pool::KEEP`.
            crate::msgs::post_backdrop();
        }
        crate::msgs::post_popup_closed();
    }
}

/// `TrackMouseEvent` on `window` is cancelled: no `WM_MOUSELEAVE` comes for it later (the window may belong to another
/// popup by then).
fn cancel_tracking(window: isize) {
    let mut track = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_CANCEL | TME_LEAVE,
        hwndTrack: hwnd(window),
        dwHoverTime: 0,
    };
    // SAFETY: a live local and a window of ours; a window that is gone fails.
    let _ = unsafe { TrackMouseEvent(&mut track) };
}

/// Drops what is queued for `windows`: the messages that hiding them sent (activation, focus, capture) are for a popup that
/// is over, and the next popup may own these very windows.
fn forget_messages_of(windows: &[isize]) {
    let _ = QUEUE.try_with(|q| {
        q.borrow_mut()
            .retain(|m| m.win == 0 || !windows.contains(&m.win))
    });
}

/// The windows of a popup that closed (`shown(i)`: window `i` is on screen): hidden, then the ones that hold a refraction
/// source go to the pool, with their images, quads and text dropped and their mirror suspended (as for a fullscreen app:
/// no thumbnails, no hooks, no frames). The rest are destroyed. `true` when one was parked.
fn park_windows(
    windows: Vec<GlassWindow>,
    shown: &dyn Fn(usize) -> bool,
    device: Option<String>,
) -> bool {
    // A window that has no source (never shown, refraction off, failed) has no session worth keeping.
    let closed = pool::close_windows(windows, shown);
    forget_messages_of(&closed.ids);
    store_closed(closed, device)
}

/// Parks the windows [`pool::close_windows`] sorted to keep and releases the rest. `true` when one was parked.
fn store_closed(closed: pool::Closed<GlassWindow>, device: Option<String>) -> bool {
    let now = Instant::now();
    let pool::Closed { keep, dropped, .. } = closed;
    let parked = !keep.is_empty();
    let mut over = Vec::new();
    let _ = POOL.try_with(|p| match p.try_borrow_mut() {
        Ok(mut p) => {
            for (window, size) in keep {
                over.extend(p.park(window, size, device.clone(), now));
            }
        }
        Err(_) => over.extend(keep.into_iter().map(|(window, _)| window)),
    });
    if parked {
        log::debug!(
            "popup pool: {} window(s) parked, {} released; capture sessions so far {}",
            POOL.try_with(|p| p.try_borrow().map_or(0, |p| p.len()))
                .unwrap_or(0),
            over.len() + dropped.len(),
            dbb_win::backdrop::capture::sessions_started()
        );
    }
    release(over);
    release(dropped);
    parked
}

impl pool::Parkable for GlassWindow {
    fn hide(&mut self) {
        self.hide_popup();
    }

    fn holds_source(&self) -> bool {
        self.has_source()
    }

    fn make_ready(&mut self) {
        self.clear_overlay();
        self.set_activatable(false);
    }

    fn size(&self) -> (i32, i32) {
        pool::size_of(self.rect())
    }

    fn ids(&self) -> [isize; 2] {
        self.hwnds()
    }
}

/// One parked window for each level of `sizes` (the pool's matching, `pool::Pool::take`); `None` where there is none.
fn take_parked(sizes: &[(i32, i32)], device: Option<&str>) -> Vec<Option<GlassWindow>> {
    let none = || sizes.iter().map(|_| None).collect();
    POOL.try_with(|p| {
        p.try_borrow_mut()
            .map_or_else(|_| none(), |mut p| p.take(sizes, device))
    })
    .unwrap_or_else(|_| none())
}

/// The parked windows hear the app's wake-up too: a start that ended while a window was parked is adopted (its session
/// is parked) instead of waiting for the next popup.
fn wake_parked() {
    let _ = POOL.try_with(|p| {
        if let Ok(mut p) = p.try_borrow_mut() {
            for window in p.iter_mut() {
                window.on_backdrop_wake();
            }
        }
    });
}

/// Stands in for the content while the host is torn down.
struct Gone;

impl Content for Gone {
    fn max_levels(&self) -> usize {
        0
    }
    fn plan(&mut self) -> Vec<Plan> {
        Vec::new()
    }
    fn paint(&mut self, _: usize, _: &mut GlassWindow, _: RectF, _: &Look) {}
    fn event(&mut self, _: Event) -> Reply {
        Reply::IDLE
    }
    fn closed(&mut self, _: CloseReason) {}
}

/// Gives `window` the facts of the monitor `glass` (screen pixels) is on: the setting and the environment, the fullscreen
/// state and the monitor for the source. Option B stays until all of it is known. The facts are copied out first: no
/// borrow of them is held while the window starts, restarts or stops a source.
fn feed(window: &mut GlassWindow, glass: Rect) {
    let device = screen::device_at(
        (glass.left + glass.right) / 2,
        (glass.top + glass.bottom) / 2,
    );
    let facts = FACTS.try_with(|f| {
        let f = f.borrow();
        (f.place(device.as_deref()), f.setting, f.env_ok)
    });
    let Ok((place, setting, env_ok)) = facts else {
        return;
    };
    window.set_monitor(place.monitor);
    window.set_fullscreen(place.fullscreen);
    window.set_refraction(setting, env_ok);
}

// --- shape of the input region ----------------------------------------------------------------------------------

/// The input window's region for glass of `w` x `h` with corner `radius`, in a window that has `margin` of film on
/// every side: the pixels of the rounded rectangle and nothing else (the film takes no input).
pub fn rounded_spans(w: i32, h: i32, radius: i32, margin: i32) -> Vec<Span> {
    if w <= 0 || h <= 0 {
        return Vec::new();
    }
    let shape = Shape {
        half_w: w as f32 / 2.0,
        half_h: h as f32 / 2.0,
        radius: radius as f32,
    };
    glass_spans(&shape, w as u32, h as u32)
        .into_iter()
        .map(|s| (s.0 + margin, s.1 + margin, s.2 + margin, s.3 + margin))
        .collect()
}

// --- the window procedure of the input windows -------------------------------------------------------------------

fn point(hwnd: HWND, lp: LPARAM) -> (i32, i32) {
    let mut p = POINT {
        x: (lp.0 & 0xFFFF) as u16 as i16 as i32,
        y: ((lp.0 >> 16) & 0xFFFF) as u16 as i16 as i32,
    };
    // SAFETY: `p` is a live local; on failure the client position stays (it is wrong only for a dying window).
    let _ = unsafe { ClientToScreen(hwnd, &mut p) };
    (p.x, p.y)
}

/// Turns the messages of the popup's input windows into [`Raw`] and queues them; nothing is handled here.
unsafe extern "system" fn input_proc(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // Every message is tagged with its window: a pinned popup's messages go to that popup only.
    let from = window.0 as isize;
    let button = |down: bool, primary: bool| {
        let (x, y) = point(window, lp);
        dispatch_from(
            from,
            Raw::Event(if down {
                Event::MouseDown { x, y, primary }
            } else {
                Event::MouseUp { x, y, primary }
            }),
        );
        LRESULT(0)
    };
    match msg {
        WM_MOUSEMOVE => {
            let (x, y) = point(window, lp);
            dispatch_from(from, Raw::Event(Event::MouseMove { x, y }));
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            dispatch_from(from, Raw::Leave);
            LRESULT(0)
        }
        // The wheel message carries the pointer in screen coordinates and the delta in the high word of `wParam`.
        WM_MOUSEWHEEL => {
            let x = (lp.0 & 0xFFFF) as u16 as i16 as i32;
            let y = ((lp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            let delta = i32::from((wp.0 >> 16) as u16 as i16);
            dispatch_from(from, Raw::Event(Event::Wheel { x, y, delta }));
            LRESULT(0)
        }
        WM_LBUTTONDOWN => button(true, true),
        WM_LBUTTONUP => button(false, true),
        WM_RBUTTONDOWN | WM_MBUTTONDOWN => button(true, false),
        WM_RBUTTONUP | WM_MBUTTONUP => button(false, false),
        WM_KEYDOWN => {
            dispatch_from(from, Raw::Event(Event::Key(wp.0 as u32)));
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(c) = char::from_u32(wp.0 as u32).filter(|c| !c.is_control()) {
                dispatch_from(from, Raw::Event(Event::Char(c)));
            }
            LRESULT(0)
        }
        WM_TIMER if wp.0 == TIMER_ID => {
            dispatch_from(from, Raw::Event(Event::Timer));
            LRESULT(0)
        }
        // WA_INACTIVE is 0 in the low word.
        WM_ACTIVATE if wp.0 & 0xFFFF == 0 => {
            dispatch_from(from, Raw::Lost);
            LRESULT(0)
        }
        WM_KILLFOCUS | WM_CAPTURECHANGED => {
            dispatch_from(from, Raw::Lost);
            LRESULT(0)
        }
        WM_CLOSE => {
            dispatch_from(from, Raw::Dismiss);
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            dispatch_from(from, Raw::System);
            LRESULT(0)
        }
        WM_DPICHANGED => {
            dispatch_from(from, Raw::System);
            // A pinned popup stays: the app reads the monitors again (a scale change is one) and lays it out again.
            crate::msgs::post_monitors();
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            if wp.0 == SPI_SETWORKAREA || wp.0 == SPI_SETHIGHCONTRAST {
                dispatch_from(from, Raw::System);
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => {
            // SAFETY: a plain call on this window.
            let ex = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32;
            // MA_NOACTIVATE / MA_ACTIVATE
            LRESULT(if ex & WS_EX_NOACTIVATE.0 != 0 { 3 } else { 1 })
        }
        WM_ERASEBKGND => LRESULT(1),
        // SAFETY: forwarding the message this procedure was called with.
        _ => unsafe { DefWindowProcW(window, msg, wp, lp) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_is_the_glass_and_its_film() {
        let p = Plan {
            glass: Rect {
                left: 100,
                top: 200,
                right: 300,
                bottom: 450,
            },
            radius: 14,
            margin: 12,
        };
        assert_eq!(
            p.outer(),
            Rect {
                left: 88,
                top: 188,
                right: 312,
                bottom: 462
            }
        );
        let g = p.glass_in_window();
        assert_eq!((g.x, g.y, g.w, g.h), (12.0, 12.0, 200.0, 250.0));
    }

    /// A message-only window of a system class: it can own a timer and be asked for its `WM_TIMER`s.
    fn timer_window() -> HWND {
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, HWND_MESSAGE, WINDOW_EX_STYLE, WS_OVERLAPPED,
        };
        // SAFETY: plain calls with static strings; a message-only window needs no parent procedure of ours.
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("dbb-timer-test"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        }
        .expect("a message-only window")
    }

    /// `WM_TIMER` for `TIMER_ID` is due on `window` (taken off its queue).
    fn timer_due(window: HWND) -> bool {
        use windows::Win32::UI::WindowsAndMessaging::{PeekMessageW, MSG, PM_REMOVE};
        let mut msg = MSG::default();
        // SAFETY: `msg` is a live local; the window belongs to this thread.
        unsafe { PeekMessageW(&mut msg, Some(window), WM_TIMER, WM_TIMER, PM_REMOVE) }.as_bool()
            && msg.wParam.0 == TIMER_ID
    }

    #[test]
    fn a_timer_that_fired_is_killed_and_does_not_tick_again() {
        let window = timer_window();
        let mut timer = Timer::default();
        timer.arm(window, 1);
        assert!(timer.armed);
        let start = Instant::now();
        while !timer_due(window) {
            assert!(start.elapsed().as_secs() < 5, "the timer never fired");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        // What the host does when the tick reaches it: the content has not armed it again.
        timer.fired(window);
        assert!(!timer.armed);
        std::thread::sleep(std::time::Duration::from_millis(40));
        assert!(
            !timer_due(window),
            "a repeating timer was left running: KillTimer never ran"
        );
        // Armed again by the content: it ticks again.
        timer.arm(window, 1);
        let start = Instant::now();
        while !timer_due(window) {
            assert!(start.elapsed().as_secs() < 5, "the timer did not restart");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        timer.kill(window);
        std::thread::sleep(std::time::Duration::from_millis(40));
        assert!(!timer_due(window));
        // SAFETY: our window.
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::DestroyWindow(window) };
    }

    #[test]
    fn a_handed_over_foreground_is_used_once_and_only_while_it_is_fresh() {
        // No window of that handle exists: nothing to give back.
        HANDOVER.with(|h| h.set(Some((0x7fff_fff0, Instant::now()))));
        assert_eq!(take_handover(), None);
        assert_eq!(take_handover(), None, "taken either way");
        // A real window, but too old.
        let window = timer_window();
        HANDOVER.with(|h| h.set(Some((window.0 as isize, Instant::now()))));
        assert_eq!(take_handover(), Some(window.0 as isize));
        assert_eq!(take_handover(), None, "once");
        let stale =
            Instant::now().checked_sub(std::time::Duration::from_millis(HANDOVER_MS as u64 + 50));
        if let Some(stale) = stale {
            HANDOVER.with(|h| h.set(Some((window.0 as isize, stale))));
            assert_eq!(take_handover(), None);
        }
        // SAFETY: our window.
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::DestroyWindow(window) };
    }

    #[test]
    fn returning_the_handover_consumes_it_so_a_later_open_does_not_reuse_a_stale_one() {
        let window = timer_window();
        // A failed open (About could not open) returns it; the next popup then finds nothing to take over.
        HANDOVER.with(|h| h.set(Some((window.0 as isize, Instant::now()))));
        return_handover();
        assert_eq!(take_handover(), None);
        // Nothing owed: nothing happens (and nothing panics).
        return_handover();
        // A handover of a gone window is dropped without a foreground call.
        HANDOVER.with(|h| h.set(Some((0x7fff_fff0, Instant::now()))));
        return_handover();
        assert_eq!(take_handover(), None);
        restore_foreground(0);
        // SAFETY: our window.
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::DestroyWindow(window) };
    }

    #[test]
    fn a_message_that_arrives_while_the_host_list_is_borrowed_waits_and_is_not_dropped() {
        assert!(QUEUE.with(|q| q.borrow().is_empty()));
        HOSTS.with(|h| {
            let _borrowed = h.borrow_mut();
            dispatch(Raw::Redraw);
            assert_eq!(
                QUEUE.with(|q| q.borrow().len()),
                1,
                "dropped instead of kept for the next pump"
            );
        });
        assert!(
            !PUMPING.get(),
            "a stopped pump must not stay marked as running"
        );
        // The borrow is over: the next pump takes it.
        pump();
        assert!(QUEUE.with(|q| q.borrow().is_empty()));
    }

    #[test]
    fn a_capture_another_window_took_is_not_released_by_a_popup_that_lost_it() {
        use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;
        let (a, b) = (timer_window(), timer_window());
        let (ha, hb) = (a.0 as isize, b.0 as isize);
        // SAFETY: our windows, on this thread.
        unsafe { SetCapture(a) };
        assert!(holds_capture(ha) && !holds_capture(hb));
        // `b` never had it (or lost it): releasing for `b` leaves `a`'s capture.
        release_capture_of(hb);
        assert!(holds_capture(ha), "released a capture that was not its own");
        release_capture_of(ha);
        assert!(!holds_capture(ha));
        assert!(!holds_capture(0));
        // SAFETY: our windows.
        unsafe {
            let _ = DestroyWindow(a);
            let _ = DestroyWindow(b);
        }
    }

    #[test]
    fn a_new_look_without_an_open_popup_is_dropped_and_not_queued() {
        assert!(!is_open());
        set_look(Look {
            scheme: 0.0,
            ..Look::default()
        });
        assert!(
            QUEUE.with(|q| q.borrow().is_empty()),
            "nobody would ever take it off the queue"
        );
    }

    #[test]
    fn the_input_region_is_the_rounded_glass_inside_the_film() {
        let spans = rounded_spans(200, 100, 14, 12);
        let hit = |x: i32, y: i32| {
            spans
                .iter()
                .any(|s| x >= s.0 && x < s.2 && y >= s.1 && y < s.3)
        };
        assert!(hit(12 + 100, 12 + 50), "the middle of the glass");
        assert!(!hit(5, 50), "the film on the left takes no input");
        assert!(!hit(100, 3), "the film above takes no input");
        assert!(!hit(12, 12), "the rounded corner is cut away");
        assert!(hit(12 + 14, 12), "the top edge past the corner");
        for s in &spans {
            assert!(s.0 >= 12 && s.1 >= 12 && s.2 <= 212 && s.3 <= 112, "{s:?}");
        }
        assert!(rounded_spans(0, 10, 4, 12).is_empty());
    }
}
