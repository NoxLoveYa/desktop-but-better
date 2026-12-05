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

#![allow(dead_code)] // first callers: the menu wiring (W14) and the popovers (M3)

pub mod place;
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
            Input::KeyboardAndMouse::{ReleaseCapture, SetCapture},
            WindowsAndMessaging::{
                DefWindowProcW, GetForegroundWindow, GetWindowLongPtrW, IsIconic, IsWindow, IsWindowVisible, KillTimer,
                SetForegroundWindow, SetTimer, GWL_EXSTYLE, WM_ACTIVATE, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_DISPLAYCHANGE,
                WM_DPICHANGED, WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
                WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER,
                WS_EX_NOACTIVATE,
            },
        },
    },
};

pub use place::Anchor;

use crate::glass_window::{GlassWindow, Look, PopupSpec};

const CLASS_INPUT: PCWSTR = w!("DesktopButBetter.PopupInput");
/// The id of the one timer a popup has (on the first window).
const TIMER_ID: usize = 0x5050;
/// `SPI_SETWORKAREA` and `SPI_SETHIGHCONTRAST`: the `WM_SETTINGCHANGE` values that move or repaint the world under us.
const SPI_SETWORKAREA: usize = 0x2F;
const SPI_SETHIGHCONTRAST: usize = 0x43;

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
    MouseMove { x: i32, y: i32 },
    /// A button went down on the glass (a press outside the glass dismisses the popup before the content sees it).
    /// `primary`: the left button.
    MouseDown { x: i32, y: i32, primary: bool },
    MouseUp { x: i32, y: i32, primary: bool },
    /// The wheel turned with the pointer at (`x`, `y`): `delta` in wheel units (120 per notch, positive away from the
    /// user).
    Wheel { x: i32, y: i32, delta: i32 },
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
    pub const IDLE: Reply = Reply { redraw: false, close: false, timer: TimerRequest::Keep };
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
        RectF { x: self.margin as f32, y: self.margin as f32, w: self.glass.width() as f32, h: self.glass.height() as f32 }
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
    /// Called after every `redraw`; setters only mark what changed, so repeating is free.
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
    /// The popup is on screen: the timer it wants from the start (the calendar's midnight). No timer by default.
    fn opened(&mut self) -> TimerRequest {
        TimerRequest::Keep
    }
    /// The popup is gone (windows destroyed, foreground returned). A pick is posted to the app from here.
    fn closed(&mut self, reason: CloseReason);
}

// --- the host ---------------------------------------------------------------------------------------------------

/// A message of an input window, reduced to what the host cares about. Screen positions already.
#[derive(Clone, Copy, Debug)]
enum Raw {
    Event(Event),
    /// Activation, focus or capture was lost.
    Lost,
    /// Something that makes an open popup wrong: a display change, a close request, a bar clicked.
    Dismiss,
    /// The system time or time zone changed.
    TimeChanged,
    /// The GPU warm-up ended: windows that opened while it ran draw their overlay now.
    Redraw,
    /// What the content shows changed outside (`Content::external_changed`).
    External,
    /// The look the bars have changed (`set_look`).
    Look(Look),
}

struct Host {
    content: Box<dyn Content>,
    windows: Vec<GlassWindow>,
    visible: Vec<bool>,
    plans: Vec<Plan>,
    look: Look,
    /// The foreground window when the popup opened (0: none).
    previous: isize,
    timer: Timer,
    captured: bool,
}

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
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
    static QUEUE: RefCell<VecDeque<Raw>> = const { RefCell::new(VecDeque::new()) };
    static PUMPING: Cell<bool> = const { Cell::new(false) };
}

fn hwnd(h: isize) -> HWND {
    HWND(h as *mut _)
}

/// Opens `content` as a popup: windows made, shown, the foreground and the mouse taken. Closes a popup that is open.
pub fn open(ctx: &Context<'_>, content: Box<dyn Content>) -> Result<(), String> {
    // First, before anything can fail: the handover is used once, by this open, whatever comes of it.
    let handover = take_handover();
    dismiss();
    // Messages the windows get while they are built wait until the host is in place.
    let outer = PUMPING.replace(true);
    let result = Host::build(ctx, content, handover).map(|host| HOST.with(|h| *h.borrow_mut() = Some(host)));
    if result.is_err() {
        // No popup will give the foreground back: do it here.
        if let Some(window) = handover {
            restore_foreground(window);
        }
    }
    if !outer {
        PUMPING.set(false);
        pump();
    }
    result
}

/// Closes the open popup, if any, without a pick (a bar was clicked, the system changed).
pub fn dismiss() {
    if is_open() {
        dispatch(Raw::Dismiss);
    }
}

/// Tells the open popup, if any, that the system time or time zone changed. Not from inside the message that reports it
/// (the sender may be waiting): post it to the app and call this from there.
pub fn time_changed() {
    if is_open() {
        dispatch(Raw::TimeChanged);
    }
}

/// Tells the open popup, if any, that what it shows changed outside it (the volume, from the audio worker's message).
pub fn content_changed() {
    if is_open() {
        dispatch(Raw::External);
    }
}

/// The look the open popup, if any, is drawn with changed (a system setting, the scheme its dock follows from the
/// backdrop). Drawn again only when it differs from the one in use.
pub fn set_look(look: Look) {
    if is_open() {
        dispatch(Raw::Look(look));
    }
}

/// The GPU became ready (or the wait for it was given up): an open popup that was drawn without its overlay draws it
/// now. Called from the app's `WM_APP_SYSTEM` handler, not from a window procedure.
pub fn redraw() {
    if is_open() {
        dispatch(Raw::Redraw);
    }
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
        if IsWindow(Some(prev)).as_bool() && IsWindowVisible(prev).as_bool() && !IsIconic(prev).as_bool() {
            let _ = SetForegroundWindow(prev);
        }
    }
}

/// A popup is open (or being handled right now).
pub fn is_open() -> bool {
    // An error means the thread-local is being destroyed (the host's windows send messages while it drops): no popup.
    HOST.try_with(|h| h.try_borrow().map_or(true, |slot| slot.is_some())).unwrap_or(false)
}

fn dispatch(raw: Raw) {
    // The queue is gone during thread-local destruction: the message has nobody to handle it.
    if QUEUE.try_with(|q| q.borrow_mut().push_back(raw)).is_err() {
        return;
    }
    pump();
}

/// Handles the queued messages one at a time, outside any borrow of the host. Not re-entered: a message that arrives
/// while a handler runs (sent by `SetWindowPos`, `ShowWindow`...) is picked up by the loop already running.
fn pump() {
    if PUMPING.replace(true) {
        return;
    }
    while let Some(raw) = QUEUE.try_with(|q| q.borrow_mut().pop_front()).ok().flatten() {
        let reason = HOST
            .try_with(|h| {
                let mut slot = h.try_borrow_mut().ok()?;
                slot.as_mut()?.handle(raw)
            })
            .ok()
            .flatten();
        if let Some(reason) = reason {
            let host = HOST.try_with(|h| h.borrow_mut().take()).ok().flatten();
            if let Some(host) = host {
                host.close(reason);
            }
        }
    }
    PUMPING.set(false);
}

impl Host {
    /// `handover`: the window the previous popup left to return to (its pick opened this one), taken by `open`.
    fn build(ctx: &Context<'_>, mut content: Box<dyn Content>, handover: Option<isize>) -> Result<Self, String> {
        let plans = content.plan();
        let first = plans.first().ok_or("popup: the content has no window")?.outer();
        let n = content.max_levels().max(plans.len()).max(1);
        let mut windows = Vec::with_capacity(n);
        for i in 0..n {
            let spec = PopupSpec { input_class: CLASS_INPUT, input_proc, activatable: i == 0 };
            windows.push(GlassWindow::new_popup(ctx.host, &spec, first)?);
        }
        // The window the previous popup left to return to (its pick opened this one), else the foreground now.
        // SAFETY: a plain call.
        let previous = handover.unwrap_or_else(|| unsafe { GetForegroundWindow() }.0 as isize);
        let mut host = Host {
            content,
            visible: vec![false; n],
            windows,
            plans: Vec::new(),
            look: ctx.look,
            previous,
            timer: Timer::default(),
            captured: false,
        };
        host.sync(plans);
        let timer = host.content.opened();
        host.apply_timer(timer);
        // SAFETY: our window; the capture is released by `close`.
        unsafe { SetCapture(hwnd(host.windows[0].input_hwnd())) };
        host.captured = true;
        Ok(host)
    }

    /// Puts the windows where `plans` says, paints them and shows the ones that are new. Hides the ones past the end.
    fn sync(&mut self, plans: Vec<Plan>) {
        let n = plans.len().min(self.windows.len());
        for (i, plan) in plans.iter().take(n).enumerate() {
            let outer = plan.outer();
            let window = &mut self.windows[i];
            window.set_look(self.look);
            if let Err(e) = window.move_to(outer) {
                log::warn!("popup: move_to: {e}");
            }
            let spans = rounded_spans(plan.glass.width(), plan.glass.height(), plan.radius, plan.margin);
            if let Err(e) = window.set_input(&spans) {
                log::warn!("popup: set_input: {e}");
            }
            self.content.paint(i, window, plan.glass_in_window(), &self.look);
            window.draw();
            if !self.visible[i] {
                if !window.show_popup(i == 0) {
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

    fn over_glass(&self, x: i32, y: i32) -> bool {
        self.plans.iter().any(|p| x >= p.glass.left && x < p.glass.right && y >= p.glass.top && y < p.glass.bottom)
    }

    /// One of the popup's own windows is the foreground window.
    fn foreground_is_ours(&self) -> bool {
        // SAFETY: a plain call.
        let fg = unsafe { GetForegroundWindow() }.0 as isize;
        fg != 0 && self.windows.iter().any(|w| w.hwnd() == fg || w.input_hwnd() == fg)
    }

    /// `Some` when the popup is over.
    fn handle(&mut self, raw: Raw) -> Option<CloseReason> {
        let reply = match raw {
            Raw::Dismiss => return Some(CloseReason::Dismissed),
            Raw::Lost => {
                if !self.foreground_is_ours() {
                    return Some(CloseReason::Dismissed);
                }
                // The popup keeps the foreground but lost the mouse capture (or focus): the button-up that would end a
                // press or a drag may never arrive.
                self.content.event(Event::CaptureLost)
            }
            Raw::Event(Event::MouseDown { x, y, .. }) if !self.over_glass(x, y) => return Some(CloseReason::Dismissed),
            Raw::Event(event) => {
                if event == Event::Timer {
                    let window = self.timer_window();
                    self.timer.fired(window);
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
                return None;
            }
            Raw::Look(look) => {
                if look != self.look {
                    self.look = look;
                    Reply { redraw: true, ..Reply::IDLE }
                } else {
                    return None;
                }
            }
        };
        if reply.close {
            return Some(CloseReason::Content);
        }
        if reply.redraw {
            let plans = self.content.plan();
            if plans.is_empty() {
                return Some(CloseReason::Content);
            }
            self.sync(plans);
        }
        self.apply_timer(reply.timer);
        None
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
        if self.captured {
            // SAFETY: a plain call; also fine when the capture is gone already.
            let _ = unsafe { ReleaseCapture() };
        }
        // A pick that opens another popup at once keeps the foreground away from the user's window (it would flip
        // there and straight back): the next popup takes over the window to return to.
        let handed_over = reason == CloseReason::Content && self.content.hands_over();
        if handed_over {
            HANDOVER.with(|h| h.set(Some((self.previous, Instant::now()))));
        }
        // Back to the window the user had, but only if nobody else took the foreground since (a click on another
        // program is the user's choice and stays).
        // SAFETY: a plain call.
        let nobody_in_front = unsafe { GetForegroundWindow() }.0.is_null();
        if self.previous != 0 && !handed_over && (self.foreground_is_ours() || nobody_in_front) {
            restore_foreground(self.previous);
        }
        let mut content = std::mem::replace(&mut self.content, Box::new(Gone));
        drop(self); // the windows go before the pick is reported
        content.closed(reason);
        crate::msgs::post_popup_closed();
    }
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

// --- shape of the input region ----------------------------------------------------------------------------------

/// The input window's region for glass of `w` x `h` with corner `radius`, in a window that has `margin` of film on
/// every side: the pixels of the rounded rectangle and nothing else (the film takes no input).
pub fn rounded_spans(w: i32, h: i32, radius: i32, margin: i32) -> Vec<Span> {
    if w <= 0 || h <= 0 {
        return Vec::new();
    }
    let shape = Shape { half_w: w as f32 / 2.0, half_h: h as f32 / 2.0, radius: radius as f32 };
    glass_spans(&shape, w as u32, h as u32)
        .into_iter()
        .map(|s| (s.0 + margin, s.1 + margin, s.2 + margin, s.3 + margin))
        .collect()
}

// --- the window procedure of the input windows -------------------------------------------------------------------

fn point(hwnd: HWND, lp: LPARAM) -> (i32, i32) {
    let mut p = POINT { x: (lp.0 & 0xFFFF) as u16 as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as u16 as i16 as i32 };
    // SAFETY: `p` is a live local; on failure the client position stays (it is wrong only for a dying window).
    let _ = unsafe { ClientToScreen(hwnd, &mut p) };
    (p.x, p.y)
}

/// Turns the messages of the popup's input windows into [`Raw`] and queues them; nothing is handled here.
unsafe extern "system" fn input_proc(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let button = |down: bool, primary: bool| {
        let (x, y) = point(window, lp);
        dispatch(Raw::Event(if down { Event::MouseDown { x, y, primary } } else { Event::MouseUp { x, y, primary } }));
        LRESULT(0)
    };
    match msg {
        WM_MOUSEMOVE => {
            let (x, y) = point(window, lp);
            dispatch(Raw::Event(Event::MouseMove { x, y }));
            LRESULT(0)
        }
        // The wheel message carries the pointer in screen coordinates and the delta in the high word of `wParam`.
        WM_MOUSEWHEEL => {
            let x = (lp.0 & 0xFFFF) as u16 as i16 as i32;
            let y = ((lp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            let delta = i32::from((wp.0 >> 16) as u16 as i16);
            dispatch(Raw::Event(Event::Wheel { x, y, delta }));
            LRESULT(0)
        }
        WM_LBUTTONDOWN => button(true, true),
        WM_LBUTTONUP => button(false, true),
        WM_RBUTTONDOWN | WM_MBUTTONDOWN => button(true, false),
        WM_RBUTTONUP | WM_MBUTTONUP => button(false, false),
        WM_KEYDOWN => {
            dispatch(Raw::Event(Event::Key(wp.0 as u32)));
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(c) = char::from_u32(wp.0 as u32).filter(|c| !c.is_control()) {
                dispatch(Raw::Event(Event::Char(c)));
            }
            LRESULT(0)
        }
        WM_TIMER if wp.0 == TIMER_ID => {
            dispatch(Raw::Event(Event::Timer));
            LRESULT(0)
        }
        // WA_INACTIVE is 0 in the low word.
        WM_ACTIVATE if wp.0 & 0xFFFF == 0 => {
            dispatch(Raw::Lost);
            LRESULT(0)
        }
        WM_KILLFOCUS | WM_CAPTURECHANGED => {
            dispatch(Raw::Lost);
            LRESULT(0)
        }
        WM_CLOSE | WM_DISPLAYCHANGE | WM_DPICHANGED => {
            dispatch(Raw::Dismiss);
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            if wp.0 == SPI_SETWORKAREA || wp.0 == SPI_SETHIGHCONTRAST {
                dispatch(Raw::Dismiss);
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
        let p = Plan { glass: Rect { left: 100, top: 200, right: 300, bottom: 450 }, radius: 14, margin: 12 };
        assert_eq!(p.outer(), Rect { left: 88, top: 188, right: 312, bottom: 462 });
        let g = p.glass_in_window();
        assert_eq!((g.x, g.y, g.w, g.h), (12.0, 12.0, 200.0, 250.0));
    }

    /// A message-only window of a system class: it can own a timer and be asked for its `WM_TIMER`s.
    fn timer_window() -> HWND {
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, HWND_MESSAGE, WINDOW_EX_STYLE, WS_OVERLAPPED};
        // SAFETY: plain calls with static strings; a message-only window needs no parent procedure of ours.
        unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("dbb-timer-test"), WS_OVERLAPPED, 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None) }
            .expect("a message-only window")
    }

    /// `WM_TIMER` for `TIMER_ID` is due on `window` (taken off its queue).
    fn timer_due(window: HWND) -> bool {
        use windows::Win32::UI::WindowsAndMessaging::{PeekMessageW, MSG, PM_REMOVE};
        let mut msg = MSG::default();
        // SAFETY: `msg` is a live local; the window belongs to this thread.
        unsafe { PeekMessageW(&mut msg, Some(window), WM_TIMER, WM_TIMER, PM_REMOVE) }.as_bool() && msg.wParam.0 == TIMER_ID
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
        assert!(!timer_due(window), "a repeating timer was left running: KillTimer never ran");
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
        let stale = Instant::now().checked_sub(std::time::Duration::from_millis(HANDOVER_MS as u64 + 50));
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
    fn a_new_look_without_an_open_popup_is_dropped_and_not_queued() {
        assert!(!is_open());
        set_look(Look { scheme: 0.0, ..Look::default() });
        assert!(QUEUE.with(|q| q.borrow().is_empty()), "nobody would ever take it off the queue");
    }

    #[test]
    fn the_input_region_is_the_rounded_glass_inside_the_film() {
        let spans = rounded_spans(200, 100, 14, 12);
        let hit = |x: i32, y: i32| spans.iter().any(|s| x >= s.0 && x < s.2 && y >= s.1 && y < s.3);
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
