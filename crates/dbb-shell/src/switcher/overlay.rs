//! The Alt+Tab overlay (`docs/window-switching.md` 3.4, 3.7): a `popup::Content` on the popup host, opened by the app on
//! the hook's `Open` post. It holds the session ([`super::session`]), the card layout and the thumbnails
//! (`window_cards`), and carries out what the session decides.
//!
//! * **Foreground at once, glass later.** The popup takes the foreground when it opens ([`Content::glass_hidden`] is true
//!   for the first [`SHOW_DELAY_MS`]), so Alt's release and every key reach us, not the app behind. The timer shows the
//!   glass. A quick tap commits before that: the switch is made and nothing was ever drawn.
//! * **Plain glass always** ([`Content::refracts`] false): a refraction source takes longer to start than most sessions.
//! * **Keys.** The hook's posts reach the app, which hands them to the popup as `Event::Key` with the codes of
//!   [`key_of`]; the window's own keys (the hook is gone) arrive as plain virtual keys and Alt's release as `AltUp`.
//! * **Switching** is `focus::bring_to_front` inside the event handler, then the popup closes and keeps the foreground
//!   it was given away ([`Content::gives_foreground`]). Cancelling is the host's normal close.
//! * **The list.** The app pushes a new list ([`push_list`]) when the windows change and calls `popup::content_changed`;
//!   the overlay takes it in `external_changed`.

mod input;
mod paint;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use dbb_glass::RectF;
use dbb_win::backdrop::Rect;

use super::fgkey;
use super::keys::Cmd;
use super::session::{Input, Outcome, Session};
use super::trace::{End, Trace};
use crate::apps::{
    focus::{Activated, Entitlement},
    icons::IconCache,
    launch::Target,
    Hwnd, SwitchEntry,
};
use crate::glass_window::{GlassWindow, Look};
use crate::menu::style::{self, px, Hc};
use crate::popup::{self, CloseReason, Content, Event, Plan, Reply, TimerRequest};
use crate::window_cards::{layout, CardPainter, CardsLayout, Limits, Mode, Pointer, Slots, Thumbs};

/// How long the glass stays hidden after the first Tab [U: tune against Windows' feel].
pub const SHOW_DELAY_MS: u32 = 120;

/// The keys the app hands the popup for the hook's `Next`, `Prev` and `Commit`: past the 8 bits of a virtual-key code, so
/// no key of the window can be mistaken for them.
pub const KEY_NEXT: u32 = 0x1_0009;
pub const KEY_PREV: u32 = 0x1_0109;
pub const KEY_COMMIT: u32 = 0x1_0012;

/// The key the app sends the popup for a command of the hook; `None` for `Open` (the app opens the overlay for it).
pub fn key_of(cmd: Cmd) -> Option<u32> {
    match cmd {
        Cmd::Open { .. } => None,
        Cmd::Next => Some(KEY_NEXT),
        Cmd::Prev => Some(KEY_PREV),
        Cmd::Commit => Some(KEY_COMMIT),
        Cmd::Key(vk) => Some(vk),
    }
}

thread_local! {
    /// The session of the overlay that is open (UI thread).
    static ACTIVE: Cell<Option<u32>> = const { Cell::new(None) };
    /// The list the app pushed and the overlay has not taken yet.
    static LIST: RefCell<Option<Vec<SwitchEntry>>> = const { RefCell::new(None) };
    /// The tick of the hook's `Commit` the app is handing to the open overlay (for the session's log line).
    static COMMIT_TICK: Cell<Option<u32>> = const { Cell::new(None) };
}

/// The app is about to hand the open overlay the hook's `Commit` made at `tick`.
pub fn note_commit(tick: u32) {
    COMMIT_TICK.with(|c| c.set(Some(tick)));
}

/// How many times the popup could not take the foreground (spec risk 1), since the process started.
static REFUSED: AtomicU32 = AtomicU32::new(0);

/// The session of the open overlay, `None` when there is none.
pub fn active_session() -> Option<u32> {
    ACTIVE.with(Cell::get)
}

/// Hands the overlay a new list of windows (most recent first); the app then calls `popup::content_changed`.
pub fn push_list(list: Vec<SwitchEntry>) {
    LIST.with(|l| *l.borrow_mut() = Some(list));
}

fn take_list() -> Option<Vec<SwitchEntry>> {
    LIST.with(|l| l.borrow_mut().take())
}

/// What the overlay does outside itself; the tests put their own.
#[derive(Clone, Copy)]
pub struct Hooks {
    /// Brings a window to the front; how it went, step by step. The last argument: the mask key pairs the raise may send
    /// over a fullscreen app (`fgkey`).
    pub activate: fn(Hwnd, Entitlement, u8) -> Activated,
    /// `switcher.in_fullscreen` is on: keys may go over a fullscreen app.
    pub keys_allowed: fn() -> bool,
    /// At open, the foreground was refused: sends one mask key over a fullscreen app of another process when `left`
    /// allows it. `true`: sent.
    pub open_key: fn(u8) -> bool,
    /// Asks a window to close.
    pub close: fn(Hwnd),
    /// The session is over (the hook's `ended`).
    pub end: fn(u32),
    /// Shift is down (a Tab from the window, not from the hook).
    pub shift_down: fn() -> bool,
    /// The list the app pushed.
    pub take_list: fn() -> Option<Vec<SwitchEntry>>,
}

impl Hooks {
    pub fn real() -> Self {
        Self {
            activate: bring_to_front,
            keys_allowed: fgkey::allowed,
            open_key: fgkey::send_at_open,
            close: crate::apps::focus::close,
            end: super::end,
            shift_down: popup::shift_down,
            take_list,
        }
    }
}

/// The switch itself: a refused raise is tried once more from a one-shot timer, after the overlay is gone. Over a fullscreen
/// app it may send the mask key first (`left` pairs, `fgkey`).
fn bring_to_front(hwnd: Hwnd, how: Entitlement, left: u8) -> Activated {
    crate::apps::focus::bring_to_front_keyed(hwnd, how, true, fgkey::mask_key(left))
}

/// How a switch to a window is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activation {
    /// The window is in front already and on screen: nothing to do, the popup closes and the foreground goes back to it.
    Nothing,
    /// The popup holds the foreground: Windows lets it hand it on.
    Held,
    /// The popup could not take the foreground: as a click, with the attach fallback.
    Click,
}

pub fn activation(target: Hwnd, front: Hwnd, minimized: bool, foreground_held: bool) -> Activation {
    if target == front && !minimized {
        Activation::Nothing
    } else if foreground_held {
        Activation::Held
    } else {
        Activation::Click
    }
}

/// What opens an overlay.
pub struct Params {
    /// The windows, most recent first.
    pub entries: Vec<SwitchEntry>,
    /// The root owner of the foreground window when the session opened, `0` for none.
    pub front: Hwnd,
    /// The first press was Shift+Tab.
    pub reverse: bool,
    /// The hook's session number.
    pub id: u32,
    /// The work area of the monitor, and its scale.
    pub work: Rect,
    pub dpi: u32,
    /// Where the cursor was at open (screen pixels). Windows sends a `WM_MOUSEMOVE` when a window appears under a still
    /// cursor: moves are ignored until the cursor leaves this point.
    pub cursor: (i32, i32),
    /// The tick of the first Tab and how old it was when the app took it (the session's log line).
    pub open_tick: u32,
    pub age_ms: u32,
}

pub struct Overlay {
    id: u32,
    trace: Trace,
    entries: Vec<SwitchEntry>,
    session: Session,
    layout: CardsLayout,
    /// The glass on the screen.
    glass: Rect,
    work: Rect,
    dpi: u32,
    hc: Hc,
    hover: Option<usize>,
    hover_close: bool,
    /// The cursor point at open, until a move away from it (see [`Params::cursor`]).
    rest: Option<(i32, i32)>,
    /// The press that may become a click, and the wheel units not yet worth a row.
    mouse: Pointer,
    /// The popup got the foreground.
    fg_taken: bool,
    /// Mask key pairs the UI sent over a fullscreen app in this session (open and commit), and whether the foreground
    /// came after the last one.
    ui_keys: u8,
    after_mask: Option<bool>,
    /// The switch was made: the host must not give the foreground back.
    gives_foreground: bool,
    thumbs: Thumbs,
    /// Thumbnails registered at the last sync (the layer is raised when it changes).
    live: usize,
    painter: CardPainter,
    icons: Rc<RefCell<IconCache>>,
    /// The icon target of each window, made when first asked for.
    targets: HashMap<Hwnd, Option<Target>>,
    hooks: Hooks,
}

impl Overlay {
    /// The overlay for `params`; `None` for an empty list. `icons` is the app's shared cache.
    pub fn new(params: Params, icons: Rc<RefCell<IconCache>>, hooks: Hooks) -> Option<Self> {
        let hwnds: Vec<Hwnd> = params.entries.iter().map(|e| e.hwnd).collect();
        let mut session = Session::open(hwnds, params.front, params.reverse)?;
        let layout = layout(
            params.entries.len(),
            Mode::Grid,
            Limits::grid(params.work),
            params.dpi,
        );
        session.set_cols(layout.cols);
        let trace = Trace {
            id: params.id,
            open_tick: params.open_tick,
            age_ms: params.age_ms,
            windows: params.entries.len(),
            front: params.front,
            ..Trace::default()
        };
        let mut overlay = Self {
            id: params.id,
            trace,
            entries: params.entries,
            session,
            glass: centred(layout.panel.w, layout.panel.h, params.work),
            layout,
            work: params.work,
            dpi: params.dpi,
            hc: style::system_hc(),
            hover: None,
            hover_close: false,
            rest: Some(params.cursor),
            mouse: Pointer::default(),
            fg_taken: true,
            ui_keys: 0,
            after_mask: None,
            gives_foreground: false,
            thumbs: Thumbs::new(),
            live: 0,
            painter: CardPainter::new(Slots {
                quad: 0,
                image: 0,
                text: 0,
            }),
            icons,
            targets: HashMap::new(),
            hooks,
        };
        overlay.layout.show(overlay.session.selected());
        Some(overlay)
    }

    /// Carries out what the session decided.
    fn reply(&mut self, outcome: Outcome) -> Reply {
        match outcome {
            Outcome::Nothing => Reply::IDLE,
            Outcome::Redraw => {
                self.layout.show(self.session.selected());
                redraw()
            }
            Outcome::Show => redraw(),
            Outcome::Activate(hwnd) => {
                self.switch_to(hwnd);
                done()
            }
            Outcome::Close(hwnd) => {
                (self.hooks.close)(hwnd);
                Reply::IDLE
            }
            Outcome::Cancel => {
                self.trace.end = Some(End::Cancelled);
                done()
            }
        }
    }

    fn switch_to(&mut self, hwnd: Hwnd) {
        let found = self.entries.iter().position(|e| e.hwnd == hwnd);
        let minimized = found.is_some_and(|i| self.entries[i].minimized);
        let how = activation(hwnd, self.session.origin_front(), minimized, self.fg_taken);
        let left = fgkey::keys_left((self.hooks.keys_allowed)(), self.ui_keys);
        let activated = match how {
            Activation::Nothing => None,
            Activation::Held => {
                // Still set: `closed` takes it, after this switch. The retry measures the user's other input from it.
                let commit = COMMIT_TICK.with(Cell::get);
                Some((self.hooks.activate)(
                    hwnd,
                    Entitlement::Switch { commit },
                    left,
                ))
            }
            Activation::Click => Some((self.hooks.activate)(hwnd, Entitlement::click_now(), left)),
        };
        if let Some(a) = &activated {
            self.ui_keys += a.mask_keys;
            self.after_mask = a.after_mask.or(self.after_mask);
        }
        self.gives_foreground = activated.is_some();
        let way = activated.as_ref().map(|a| a.way);
        self.trace.raise = activated.map(|a| a.detail).unwrap_or_default();
        self.trace.end = Some(End::Switched {
            hwnd,
            index: found.unwrap_or(0),
            how,
            way,
        });
    }

    /// The app pushed a new list: the cards, the layout and the selection follow it.
    fn relist(&mut self, list: Vec<SwitchEntry>) -> Reply {
        let hwnds: Vec<Hwnd> = list.iter().map(|e| e.hwnd).collect();
        let outcome = self.session.apply(Input::ListChanged(hwnds));
        if outcome == Outcome::Cancel {
            return done();
        }
        if list == self.entries {
            return Reply::IDLE;
        }
        let first_row = self.layout.first_row;
        self.targets
            .retain(|h, _| list.iter().any(|e| e.hwnd == *h));
        self.entries = list;
        self.layout = layout(
            self.entries.len(),
            Mode::Grid,
            Limits::grid(self.work),
            self.dpi,
        );
        self.layout.set_first_row(first_row);
        self.layout.show(self.session.selected());
        self.session.set_cols(self.layout.cols);
        self.glass = centred(self.layout.panel.w, self.layout.panel.h, self.work);
        self.hover = self.hover.filter(|i| *i < self.entries.len());
        redraw()
    }
}

/// A `w` x `h` rectangle in the middle of `work`.
fn centred(w: i32, h: i32, work: Rect) -> Rect {
    let left = work.left + (work.width() - w) / 2;
    let top = work.top + (work.height() - h) / 2;
    Rect {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

fn redraw() -> Reply {
    Reply {
        redraw: true,
        close: false,
        timer: TimerRequest::Keep,
    }
}

fn done() -> Reply {
    Reply {
        redraw: false,
        close: true,
        timer: TimerRequest::Cancel,
    }
}

impl Content for Overlay {
    fn max_levels(&self) -> usize {
        1
    }

    fn plan(&mut self) -> Vec<Plan> {
        vec![Plan {
            glass: self.glass,
            radius: self.layout.sizes.panel_radius,
            margin: px(style::MARGIN, self.dpi),
        }]
    }

    fn paint(&mut self, level: usize, win: &mut GlassWindow, glass: RectF, look: &Look) {
        if level == 0 {
            self.paint_cards(win, glass, look);
        }
    }

    fn event(&mut self, event: Event) -> Reply {
        self.on_event(event)
    }

    fn time_changed(&mut self) -> Reply {
        // The app pumped the shared icon cache (it reuses this message): the icons that arrived are drawn.
        Reply {
            redraw: self.session.shown(),
            ..Reply::IDLE
        }
    }

    fn external_changed(&mut self) -> Reply {
        match (self.hooks.take_list)() {
            Some(list) => self.relist(list),
            None => Reply::IDLE,
        }
    }

    fn gives_foreground(&self) -> bool {
        self.gives_foreground
    }

    fn opened(&mut self) -> TimerRequest {
        ACTIVE.with(|a| a.set(Some(self.id)));
        self.thumbs.raise();
        TimerRequest::Arm(SHOW_DELAY_MS)
    }

    fn closed(&mut self, reason: CloseReason) {
        ACTIVE.with(|a| a.set(None));
        self.thumbs.release();
        // Whatever ended it (a switch, Esc, a click outside, focus lost): the hook's machine goes back to idle.
        (self.hooks.end)(self.id);
        self.trace.shown = self.session.shown();
        self.trace.masks = fgkey::Report {
            hook: u8::from(super::fullscreen_mask_in(self.id)),
            ui: self.ui_keys,
            after: self.after_mask,
        };
        self.trace.commit_tick = COMMIT_TICK.with(Cell::take);
        log::info!("{}", self.trace.line(reason));
    }

    fn refracts(&self) -> bool {
        false
    }

    fn glass_hidden(&self) -> bool {
        !self.session.shown()
    }

    fn wants_alt_keys(&self) -> bool {
        true
    }

    fn wants_middle(&self) -> bool {
        true
    }

    fn retry_foreground(&mut self) -> bool {
        let left = fgkey::keys_left((self.hooks.keys_allowed)(), self.ui_keys);
        let sent = (self.hooks.open_key)(left);
        self.ui_keys += u8::from(sent);
        sent
    }

    fn foreground_result(&mut self, taken: bool) {
        self.fg_taken = taken;
        if self.ui_keys > 0 {
            self.after_mask = Some(taken);
        }
        if !taken {
            let n = REFUSED.fetch_add(1, Ordering::Relaxed) + 1;
            crate::trace::count("switch-fg-refused", n);
            log::warn!(
                "switcher: the foreground was refused ({n} so far); the switch goes on without it"
            );
        }
    }

    fn raised(&mut self) {
        self.thumbs.raise();
    }
}

#[cfg(test)]
mod tests;
