//! LB2: which windows are behind the glass, and when that changes.
//!
//! * [`behind`]: `EnumWindows` (the system's z-order, top to bottom), cut to the windows
//!   *below* the mirror that matter: visible, not cloaked, not minimised, not ours, a size,
//!   and a rectangle that intersects the region. Bottom to top, the order a compositor draws
//!   them in. Windows above the mirror (so above the glass) are not behind it and are never
//!   in the list: that is what keeps the glass out of the backdrop and a popup that is
//!   *above* the glass out of it too.
//! * [`WinEventWatcher`]: `SetWinEventHook` out of context (events arrive as messages on the
//!   hook's own thread, no timer, no polling) for the events that can change that list: show,
//!   hide, reorder, destroy, cloak, uncloak, minimise, foreground, move/size start and end and
//!   location change. The thread sleeps in `GetMessageW`; commands from other threads arrive
//!   as thread messages.
//!
//! The hook functions are declared here (`user32`) instead of through the `windows` crate's
//! `Win32_UI_Accessibility` feature, which the workspace root does not enable (the root
//! manifest is not this spike's to edit; the product enables the feature there).

use std::{
    cell::RefCell,
    ffi::c_void,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc,
    },
    thread::{self, JoinHandle},
};

use windows::{
    core::BOOL,
    Win32::{
        Foundation::{HWND, LPARAM, RECT, WPARAM},
        Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
        UI::WindowsAndMessaging::{
            EnumWindows, GetAncestor, GetClassNameW, GetMessageW, GetWindowRect, GetWindowTextW,
            IsIconic, IsWindowVisible, PostThreadMessageW, DispatchMessageW, TranslateMessage,
            GA_PARENT, MSG, WM_APP, WM_QUIT,
        },
    },
};

use crate::{layout::Region, shadow_margin::reach};

// ---------------------------------------------------------------------------------------
// The window list
// ---------------------------------------------------------------------------------------

/// A window rectangle in virtual-desktop pixels, `right` and `bottom` exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub fn of_region(r: Region) -> Rect {
        Rect {
            left: r.x,
            top: r.y,
            right: r.x + r.w as i32,
            bottom: r.bottom(),
        }
    }

    /// The smallest rectangle that holds both.
    pub fn union(&self, other: &Rect) -> Rect {
        Rect {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    /// The part of `self` that lies inside `clip`, if any.
    pub fn intersect(&self, clip: &Rect) -> Option<Rect> {
        let r = Rect {
            left: self.left.max(clip.left),
            top: self.top.max(clip.top),
            right: self.right.min(clip.right),
            bottom: self.bottom.min(clip.bottom),
        };
        (r.right > r.left && r.bottom > r.top).then_some(r)
    }
}

/// A window behind the glass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WinEntry {
    pub hwnd: isize,
    pub rect: Rect,
}

pub fn hwnd(value: isize) -> HWND {
    HWND(value as *mut c_void)
}

pub fn window_rect(hwnd_value: isize) -> Option<Rect> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd(hwnd_value), &mut r) }.ok()?;
    Some(Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    })
}

unsafe extern "system" fn collect(h: HWND, lparam: LPARAM) -> BOOL {
    // Safety: `lparam` is the `&mut Vec<isize>` passed by `top_level_windows`.
    let list = unsafe { &mut *(lparam.0 as *mut Vec<isize>) };
    list.push(h.0 as isize);
    BOOL(1)
}

/// Every top-level window, topmost first (the z-order).
pub fn top_level_windows() -> Vec<isize> {
    let mut list: Vec<isize> = Vec::with_capacity(128);
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut list as *mut Vec<isize> as isize)) };
    list
}

pub fn is_cloaked(h: isize) -> bool {
    let mut cloaked = 0u32;
    unsafe {
        DwmGetWindowAttribute(
            hwnd(h),
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
        )
    }
    .is_ok()
        && cloaked != 0
}

pub fn class_name(h: isize) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd(h), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn title(h: isize) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetWindowTextW(hwnd(h), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Why a window is left out of the backdrop although it is in the z-order, `None` when the
/// mirror must thumbnail it. The rule: the mirror holds exactly the windows DWM composes on
/// the monitor, and a thumbnail draws what the window's DWM surface holds, which is not always
/// what the monitor shows. So a window is left out when it is
///
/// * not visible, minimised, or cloaked: DWM does not compose it;
/// * layered with `LWA_ALPHA` and alpha 0: DWM composes nothing of it on the monitor, but its
///   thumbnail draws the surface at full opacity, opaque black when the program never painted
///   it (the NVIDIA overlay, `CEF-OSC-WIDGET`, sits like this over the whole monitor).
///
/// A layered window with a partial alpha is thumbnailed at that opacity (`ThumbSet::lay_out`).
/// A window with no content of its own is found when its thumbnail is registered, not here
/// (`mirror_thumbs::is_placeholder`).
pub fn skip_reason(h: isize) -> Option<&'static str> {
    if !unsafe { IsWindowVisible(hwnd(h)) }.as_bool() {
        return Some("not visible");
    }
    if unsafe { IsIconic(hwnd(h)) }.as_bool() {
        return Some("minimised");
    }
    if is_cloaked(h) {
        return Some("cloaked");
    }
    if crate::window_detail::layered_opacity(h) == 0 {
        return Some("layered, alpha 0 (DWM composes nothing, its thumbnail would be opaque)");
    }
    None
}

/// The window list of a rebuild.
pub struct Behind {
    /// The windows below the mirror that matter for the region, bottom to top.
    pub entries: Vec<WinEntry>,
    /// Every window below the mirror (ours excluded), bottom to top, the region not looked at: what
    /// is under a window that leaves, whether or not it reaches the region (LB2b-3: an exiting
    /// window keeps its place above the first of them that is in the list).
    pub order: Vec<isize>,
}

/// The windows below `mirror` that intersect `region`, bottom to top, and the whole order under the
/// mirror. `own` are windows of ours that are never part of the backdrop (the glass, its input
/// window, the mirror). `animating(h)` windows count as translucent for the occlusion cull: a window
/// that is fading in (LB2b-3) hides nothing yet, so what is under it stays in the list until its
/// animation is over.
pub fn behind(
    mirror: isize,
    region: Region,
    own: &[isize],
    animating: &dyn Fn(isize) -> bool,
) -> Behind {
    let clip = Rect::of_region(region);
    let all = top_level_windows();
    let below = match all.iter().position(|&h| h == mirror) {
        Some(i) => &all[i + 1..],
        // The mirror is not enumerated (being created or destroyed): nothing is known.
        None => {
            return Behind {
                entries: Vec::new(),
                order: Vec::new(),
            }
        }
    };
    let order: Vec<isize> = below
        .iter()
        .rev()
        .copied()
        .filter(|h| !own.contains(h))
        .collect();
    let diag = diagnostics();
    let mut out: Vec<WinEntry> = below
        .iter()
        .filter(|h| !own.contains(h) && **h != mirror)
        .filter(|&&h| {
            diag.only.as_ref().is_none_or(|list| {
                (list.iter().any(|c| c == "ours") && is_ours(h)) || list.contains(&class_name(h))
            })
        })
        .filter(|&&h| diag.skip.is_empty() || !diag.skip.contains(&class_name(h)))
        .filter_map(|&h| {
            if skip_reason(h).is_some() {
                return None;
            }
            let rect = window_rect(h)?;
            // The shadow counts: a window whose shadow alone reaches the region is behind it.
            reach(h, rect).intersect(&clip)?;
            Some(WinEntry { hwnd: h, rect })
        })
        .collect();
    out.reverse();
    if diag.occlude {
        out = cull_occluded(out, &visible_region(region), |h| is_opaque(h) && !animating(h));
    }
    Behind {
        entries: out,
        order,
    }
}

/// The part of `region` that is on a monitor: what an opaque window has to cover to hide what is below it.
pub fn visible_region(region: Region) -> Rect {
    let clip = Rect::of_region(region);
    let (cx, cy) = (region.x + (region.w / 2) as i32, region.y + (region.h / 2) as i32);
    crate::sys::win::monitor_at(cx, cy)
        .and_then(|m| {
            clip.intersect(&Rect {
                left: m.x,
                top: m.y,
                right: m.x + m.w as i32,
                bottom: m.y + m.h as i32,
            })
        })
        .unwrap_or(clip)
}

/// Drops every window below the highest one that covers `visible` and is opaque: what is
/// under an opaque window cannot show in the region, and its updates (a live wallpaper, a
/// game) would keep the mirror busy for nothing. `entries` are bottom to top.
pub fn cull_occluded(
    entries: Vec<WinEntry>,
    visible: &Rect,
    opaque: impl Fn(isize) -> bool,
) -> Vec<WinEntry> {
    let covers = |r: &Rect| {
        r.left <= visible.left
            && r.top <= visible.top
            && r.right >= visible.right
            && r.bottom >= visible.bottom
    };
    match entries.iter().rposition(|e| covers(&e.rect) && opaque(e.hwnd)) {
        Some(i) => entries.into_iter().skip(i).collect(),
        None => entries,
    }
}

/// A window that draws every pixel of its rectangle opaquely, judged from its styles: not
/// layered, not click-through, with a redirection bitmap. A conservative guess: a window with a
/// transparent part but none of these styles (a DWM backdrop material) counts as opaque.
fn is_opaque(h: isize) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, GWL_EXSTYLE, WS_EX_LAYERED, WS_EX_NOREDIRECTIONBITMAP,
        WS_EX_TRANSPARENT,
    };
    let ex = unsafe { GetWindowLongPtrW(hwnd(h), GWL_EXSTYLE) } as u32;
    ex & (WS_EX_LAYERED.0 | WS_EX_NOREDIRECTIONBITMAP.0 | WS_EX_TRANSPARENT.0) == 0
}

/// Environment switches for measurements (never needed in a normal run), read once.
struct Diagnostics {
    /// `LB_THUMB_ONLY=ours,Progman`: only windows of this process (`ours`) and of the listed
    /// classes (idle measurements on a desktop where another program renders continuously).
    only: Option<Vec<String>>,
    /// `LB_THUMB_SKIP=Progman,UnrealWindow`: classes left out of the backdrop.
    skip: Vec<String>,
    /// Occlusion culling (default on; `LB_OCCLUDE=0` turns it off).
    occlude: bool,
}

fn diagnostics() -> &'static Diagnostics {
    static DIAG: std::sync::OnceLock<Diagnostics> = std::sync::OnceLock::new();
    DIAG.get_or_init(|| {
        let list = |name: &str| std::env::var(name).ok().map(|v| v.split(',').map(str::to_string).collect::<Vec<_>>());
        Diagnostics {
            only: list("LB_THUMB_ONLY"),
            skip: list("LB_THUMB_SKIP").unwrap_or_default(),
            occlude: std::env::var("LB_OCCLUDE").map_or(true, |v| v != "0"),
        }
    })
}

/// True when the window belongs to this process (`LB_THUMB_ONLY=ours`: idle measurements
/// on a desktop where another program, a game, renders continuously under the region).
fn is_ours(h: isize) -> bool {
    let mut pid = 0u32;
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd(h), Some(&mut pid))
    };
    pid == unsafe { windows::Win32::System::Threading::GetCurrentProcessId() }
}

/// One line per window behind the region, for the log (class, title, rect).
pub fn describe(entries: &[WinEntry]) -> Vec<String> {
    entries
        .iter()
        .map(|e| {
            format!(
                "0x{:X} {:<28} {:?} ({},{})-({},{})",
                e.hwnd,
                class_name(e.hwnd),
                title(e.hwnd).chars().take(32).collect::<String>(),
                e.rect.left,
                e.rect.top,
                e.rect.right,
                e.rect.bottom
            )
        })
        .collect()
}

/// True when `h` is a top-level window (its parent is the desktop).
fn is_top_level(h: isize) -> bool {
    let parent = unsafe { GetAncestor(hwnd(h), GA_PARENT) };
    // The desktop window is the parent of every top-level window; a child's parent is a
    // window of some program. `GetAncestor` returns the desktop for both a top-level window
    // and the desktop itself.
    let desktop = unsafe { windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow() };
    parent == desktop
}

// ---------------------------------------------------------------------------------------
// WinEvents
// ---------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Foreground,
    MoveSizeStart,
    MoveSizeEnd,
    MinimizeStart,
    MinimizeEnd,
    Destroy,
    Show,
    Hide,
    Reorder,
    Location,
    Cloaked,
    Uncloaked,
}

impl Kind {
    fn from_event(event: u32) -> Option<Self> {
        Some(match event {
            EVENT_SYSTEM_FOREGROUND => Kind::Foreground,
            EVENT_SYSTEM_MOVESIZESTART => Kind::MoveSizeStart,
            EVENT_SYSTEM_MOVESIZEEND => Kind::MoveSizeEnd,
            EVENT_SYSTEM_MINIMIZESTART => Kind::MinimizeStart,
            EVENT_SYSTEM_MINIMIZEEND => Kind::MinimizeEnd,
            EVENT_OBJECT_DESTROY => Kind::Destroy,
            EVENT_OBJECT_SHOW => Kind::Show,
            EVENT_OBJECT_HIDE => Kind::Hide,
            EVENT_OBJECT_REORDER => Kind::Reorder,
            EVENT_OBJECT_LOCATIONCHANGE => Kind::Location,
            EVENT_OBJECT_CLOAKED => Kind::Cloaked,
            EVENT_OBJECT_UNCLOAKED => Kind::Uncloaked,
            _ => return None,
        })
    }

    /// True for events that can change which windows are behind the region, or their order.
    pub fn is_structural(self) -> bool {
        !matches!(self, Kind::Location | Kind::MoveSizeStart | Kind::MoveSizeEnd)
    }
}

const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const EVENT_SYSTEM_MOVESIZESTART: u32 = 0x000A;
const EVENT_SYSTEM_MOVESIZEEND: u32 = 0x000B;
const EVENT_SYSTEM_MINIMIZESTART: u32 = 0x0016;
const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x0017;
const EVENT_OBJECT_DESTROY: u32 = 0x8001;
const EVENT_OBJECT_SHOW: u32 = 0x8002;
const EVENT_OBJECT_HIDE: u32 = 0x8003;
const EVENT_OBJECT_REORDER: u32 = 0x8004;
const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800B;
const EVENT_OBJECT_CLOAKED: u32 = 0x8017;
const EVENT_OBJECT_UNCLOAKED: u32 = 0x8018;
const OBJID_WINDOW: i32 = 0;
const WINEVENT_OUTOFCONTEXT: u32 = 0;

type WinEventProc = unsafe extern "system" fn(
    hook: isize,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    thread: u32,
    time: u32,
);

#[link(name = "user32")]
unsafe extern "system" {
    fn SetWinEventHook(
        event_min: u32,
        event_max: u32,
        module: isize,
        proc: Option<WinEventProc>,
        process: u32,
        thread: u32,
        flags: u32,
    ) -> isize;
    fn UnhookWinEvent(hook: isize) -> BOOL;
}

/// What the hook thread hands to the handler.
#[derive(Clone, Copy, Debug)]
pub enum Event {
    /// A window event (already filtered to top-level windows). `at` is when the hook callback was
    /// entered (`win::qpc_100ns`), before the handler's own work.
    Window { kind: Kind, hwnd: isize, at: i64 },
    /// A command posted with [`WinEventWatcher::post`].
    Command(usize),
}

/// How many callbacks the system made and how many reached the handler.
#[derive(Debug, Default)]
pub struct EventStats {
    /// Every callback (any object: caret, cursor, child windows).
    pub callbacks: AtomicU64,
    /// Callbacks for a top-level window that the handler saw.
    pub delivered: AtomicU64,
}

type Handler = Box<dyn FnMut(Event)>;

/// `LB_LOG_EVENTS=1`: print every structural WinEvent (diagnostics).
static LOG_EVENTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

thread_local! {
    /// The hook callback runs on the hook thread, so its state lives here.
    static STATE: RefCell<Option<(Handler, Arc<EventStats>)>> = const { RefCell::new(None) };
}

unsafe extern "system" fn on_win_event(
    _hook: isize,
    event: u32,
    h: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    // Before anything else (`EnumWindows`, `GetAncestor` and the handler come later): the time the callback
    // was entered is what the animations count from.
    let at = crate::sys::win::qpc_100ns();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some((handler, stats)) = s.as_mut() else {
            return;
        };
        stats.callbacks.fetch_add(1, Ordering::Relaxed);
        if LOG_EVENTS.load(Ordering::Relaxed) && Kind::from_event(event).is_some_and(|k| k != Kind::Location) {
            println!(
                "winevent 0x{event:X} hwnd 0x{:X} class {} object {id_object} child {id_child} at {:.2} ms",
                h.0 as isize,
                class_name(h.0 as isize),
                crate::sys::win::qpc_100ns() as f64 / 10_000.0
            );
        }
        // A change of the z-order of top-level windows is announced as a REORDER of the
        // desktop window's client object (`OBJID_CLIENT`), not as an event of the window that
        // moved (LB2 measured it: a `SetWindowPos(insertAfter)` swap gives one such event).
        let desktop_reorder = event == EVENT_OBJECT_REORDER
            && h == unsafe { windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow() };
        if !desktop_reorder && (id_object != OBJID_WINDOW || id_child != 0 || h.0.is_null()) {
            return;
        }
        let Some(kind) = Kind::from_event(event) else {
            return;
        };
        let value = h.0 as isize;
        // `GetAncestor` fails for a window that is gone, and an out-of-context callback runs after
        // the window was destroyed: the `Destroy` of a top-level window would never get through the
        // test (LB2b-2 found it, `anim_hook.rs`). It is delivered without it; a child window's
        // `Destroy` comes too, so the handler must ignore windows it does not know.
        if !desktop_reorder && kind != Kind::Destroy && !is_top_level(value) {
            return;
        }
        stats.delivered.fetch_add(1, Ordering::Relaxed);
        handler(Event::Window { kind, hwnd: value, at });
    });
}

/// Message that carries a command to the hook thread (`wparam` is the command).
const WM_COMMAND_FOR_HOOK: u32 = WM_APP + 7;

/// Posts `command` to the hook thread `thread_id` (what [`WinEventWatcher::post`] does, for a thread
/// that only has the id: the animation clock). False when the thread has no message queue.
pub fn post_command(thread_id: u32, command: usize) -> bool {
    unsafe { PostThreadMessageW(thread_id, WM_COMMAND_FOR_HOOK, WPARAM(command), LPARAM(0)) }.is_ok()
}

/// Owns the hook thread. Dropping it unhooks and joins.
pub struct WinEventWatcher {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
    pub stats: Arc<EventStats>,
}

impl WinEventWatcher {
    /// Starts the thread, installs the hooks and calls `make_handler` on the new thread to
    /// build the handler (so it may own thread-bound state). Returns when the hooks are in.
    pub fn start<H, F>(make_handler: F) -> Result<Self, String>
    where
        H: FnMut(Event) + 'static,
        F: FnOnce() -> Result<H, String> + Send + 'static,
    {
        let stats = Arc::new(EventStats::default());
        LOG_EVENTS.store(std::env::var_os("LB_LOG_EVENTS").is_some(), Ordering::Relaxed);
        let thread_stats = stats.clone();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
        let thread = thread::Builder::new()
            .name("win-events".into())
            .spawn(move || {
                let handler = match make_handler() {
                    Ok(h) => h,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                STATE.with(|s| *s.borrow_mut() = Some((Box::new(handler), thread_stats)));
                let ranges = [
                    (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
                    (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
                    (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
                    (EVENT_OBJECT_DESTROY, EVENT_OBJECT_REORDER),
                    (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
                    (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
                ];
                let hooks: Vec<isize> = ranges
                    .iter()
                    .map(|&(lo, hi)| unsafe {
                        SetWinEventHook(lo, hi, 0, Some(on_win_event), 0, 0, WINEVENT_OUTOFCONTEXT)
                    })
                    .collect();
                if hooks.contains(&0) {
                    let _ = ready_tx.send(Err("SetWinEventHook failed".into()));
                    return;
                }
                let tid = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
                let _ = ready_tx.send(Ok(tid));
                let mut msg = MSG::default();
                while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
                    if msg.hwnd.0.is_null() && msg.message == WM_COMMAND_FOR_HOOK {
                        STATE.with(|s| {
                            if let Some((handler, _)) = s.borrow_mut().as_mut() {
                                handler(Event::Command(msg.wParam.0));
                            }
                        });
                        continue;
                    }
                    unsafe {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                for hook in hooks {
                    let _ = unsafe { UnhookWinEvent(hook) };
                }
                // Dropping the handler on this thread (it may own DWM thumbnails).
                STATE.with(|s| *s.borrow_mut() = None);
            })
            .map_err(|e| format!("spawn hook thread: {e}"))?;
        let thread_id = ready_rx
            .recv()
            .map_err(|e| format!("hook thread ended early: {e}"))??;
        Ok(Self {
            thread_id,
            thread: Some(thread),
            stats,
        })
    }

    /// Sends a command to the handler, on the hook thread.
    pub fn post(&self, command: usize) {
        post_command(self.thread_id, command);
    }

    /// Unhooks and joins the thread. Safe to call twice.
    pub fn stop(&mut self) {
        if let Some(t) = self.thread.take() {
            let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
            let _ = t.join();
        }
    }
}

impl Drop for WinEventWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
        Rect {
            left: l,
            top: t,
            right: rr,
            bottom: b,
        }
    }

    #[test]
    fn intersection_clips_and_rejects() {
        let clip = r(0, 0, 100, 50);
        assert_eq!(r(-10, -10, 20, 20).intersect(&clip), Some(r(0, 0, 20, 20)));
        assert_eq!(r(90, 40, 200, 200).intersect(&clip), Some(r(90, 40, 100, 50)));
        assert_eq!(r(100, 0, 200, 50).intersect(&clip), None);
        assert_eq!(r(0, 50, 10, 60).intersect(&clip), None);
        assert_eq!(r(10, 10, 10, 20).intersect(&clip), None);
    }

    #[test]
    fn an_opaque_window_that_covers_the_region_culls_what_is_below() {
        let e = |h, l, t, rr, b| WinEntry {
            hwnd: h,
            rect: r(l, t, rr, b),
        };
        let visible = r(0, 0, 100, 40);
        // Bottom to top: a full-size window, a bigger one, a partial one, an exact cover.
        let list = vec![e(1, 0, 0, 500, 500), e(2, -5, -5, 300, 300), e(3, 10, 0, 60, 40), e(4, 0, 0, 100, 40)];
        let hwnds = |v: Vec<WinEntry>| v.into_iter().map(|e| e.hwnd).collect::<Vec<_>>();
        // Everything opaque: the topmost cover (4) hides all below it.
        assert_eq!(hwnds(cull_occluded(list.clone(), &visible, |_| true)), vec![4]);
        // 4 is translucent: the next cover down (2) is the cut.
        assert_eq!(hwnds(cull_occluded(list.clone(), &visible, |h| h != 4)), vec![2, 3, 4]);
        // Nothing both covers and is opaque: nothing is culled.
        assert_eq!(hwnds(cull_occluded(list.clone(), &visible, |_| false)), vec![1, 2, 3, 4]);
        // A window that stops one pixel short does not cover.
        let short = vec![e(1, 0, 0, 99, 40), e(2, 5, 5, 20, 20)];
        assert_eq!(hwnds(cull_occluded(short, &visible, |_| true)), vec![1, 2]);
    }

    #[test]
    fn region_rect_matches_region() {
        let region = Region {
            x: -10,
            y: -10,
            w: 2580,
            h: 57,
        };
        let rect = Rect::of_region(region);
        assert_eq!((rect.width(), rect.height()), (2580, 57));
    }

    #[test]
    fn events_map_to_kinds() {
        assert_eq!(Kind::from_event(EVENT_OBJECT_SHOW), Some(Kind::Show));
        assert_eq!(Kind::from_event(EVENT_OBJECT_LOCATIONCHANGE), Some(Kind::Location));
        assert_eq!(Kind::from_event(0x8005), None);
        assert!(Kind::Reorder.is_structural());
        assert!(!Kind::Location.is_structural());
    }

    #[test]
    fn the_desktop_has_windows_and_the_hook_starts_and_stops() {
        assert!(!top_level_windows().is_empty());
        let mut watcher = WinEventWatcher::start(|| Ok(|_event: Event| {})).expect("hook thread");
        watcher.post(1);
        watcher.stop();
        watcher.stop();
    }
}
