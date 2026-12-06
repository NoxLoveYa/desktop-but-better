//! The dock's window list (docs/window-switching.md 2.4): a click on the icon of an app with several windows opens the
//! cards of its windows above the icon, each with a live thumbnail (`window_cards`), on the same glass as the other
//! popovers.
//!
//! ```text
//! model.rs      List, Card, Pick      the cards, the selection, what a pick does, the follow of the app's windows (pure)
//! snapshot.rs   Snapshot, submit      what the dock hands over, and the updates while the list is open
//! events.rs     impl WindowList       mouse, keys, picks and closing a window
//! preview.rs    Signal, ID            the hover mode: what the content tells the dock (docs/window-switching.md 2.4b)
//! ```
//!
//! **Pick**: the card of the window that was in front and is not minimised minimises it; any other card brings its window
//! to the front (`apps::focus`, `Entitlement::Foreground`: our popup holds the foreground). It runs inside the event
//! handler, before the popup closes, and an activation tells the host not to give the foreground back
//! ([`Content::gives_foreground`]). **Close**: the middle button, the close glyph or Delete post `WM_CLOSE` to the window;
//! the card goes when the tracker reports the window gone (`window_list::update`) and the list stays. Hover selects.
//!
//! The thumbnails are DWM's, in a layer window of `window_cards::Thumbs` that is raised again when the popup is opened
//! and activated and released when it closes. Nothing runs while the list is closed.

mod events;
mod model;
pub mod preview;
mod snapshot;

use std::sync::Arc;

use dbb_glass::RectF;
use dbb_win::backdrop::Rect;

pub use model::{List, Pick};
pub use snapshot::{submit, submit_preview, update, Snapshot};

use super::{plan as plan_of, Anchor};
use crate::apps::{
    focus::{self, Entitlement},
    icons::{self, IconImage},
    identity,
    launch::Target,
    Hwnd,
};
use crate::glass_window::{GlassWindow, Look};
use crate::menu::style::{self, px, Hc};
use crate::popup::{self, place, CloseReason, Content, Event, Plan, Reply, TimerRequest};
use crate::window_cards::{
    layout, CardPainter, CardView, CardsLayout, Limits, Marks, Mode, Pointer, Slots, ThumbSource,
    Thumbs, View,
};

/// What the list does to the windows and reads from the system (injected in the tests).
#[derive(Clone, Copy)]
pub(super) struct Hooks {
    /// Brings a window to the front, restoring it when minimised.
    pub activate: fn(Hwnd),
    pub minimize: fn(Hwnd),
    /// Posts `WM_CLOSE` to the window.
    pub close: fn(Hwnd),
    /// The window is minimised now.
    pub minimized: fn(Hwnd) -> bool,
    /// The title of a window that came while the list is open.
    pub title: fn(Hwnd) -> String,
    /// Shift is down (Shift+Tab walks back).
    pub shift: fn() -> bool,
}

impl Hooks {
    fn system() -> Self {
        Self {
            activate: |h| {
                // One mask key pair over a fullscreen game when `switcher.in_fullscreen` is on.
                let key = focus::dock_key(crate::switcher::keys_in_fullscreen());
                focus::bring_to_front_keyed(h, Entitlement::Foreground, false, key);
            },
            minimize: focus::minimize,
            close: focus::close,
            minimized: |h| focus::probe(h).minimized,
            title: identity::title,
            shift: popup::shift_down,
        }
    }

    /// The hover preview's: our process got the user's click on a window that never took the foreground, so a pick
    /// activates with the click's entitlement (`Entitlement::Click`) instead of a held foreground.
    fn preview() -> Self {
        Self {
            activate: |h| {
                let key = focus::dock_key(crate::switcher::keys_in_fullscreen());
                focus::bring_to_front_keyed(h, Entitlement::click_now(), false, key);
            },
            ..Self::system()
        }
    }
}

pub struct WindowList {
    target: Option<Target>,
    list: List,
    layout: CardsLayout,
    anchor: Anchor,
    work: Rect,
    dpi: u32,
    /// The panel on the screen.
    glass: Rect,
    hc: Hc,
    hover: Option<usize>,
    hover_close: bool,
    /// The last pointer position (screen pixels), to find the hover again when the cards move.
    pointer: Option<(i32, i32)>,
    /// The press that may become a click, and the wheel units not yet worth a row.
    mouse: Pointer,
    /// What the pick that closes the popup did.
    picked: Option<Pick>,
    painter: CardPainter,
    thumbs: Thumbs,
    hooks: Hooks,
    /// The number `snapshot::set_open` gave this list (0: none).
    open: u64,
    /// The hover preview (docs/window-switching.md 2.4b): pinned, never activating; a pick only activates.
    preview: bool,
    /// Whether the pointer is on the glass (the preview tells the dock when that changes).
    inside: preview::Inside,
}

impl WindowList {
    /// The list asked for by `window_list::submit`, under `anchor` on the monitor with work area `work`.
    pub fn new(anchor: Anchor, work: Rect, dpi: u32) -> Self {
        let snapshot = snapshot::current();
        let open = snapshot::set_open(snapshot.app.clone());
        let mut this = Self::with(anchor, work, dpi, snapshot, Hooks::system());
        this.open = open;
        this
    }

    /// The hover preview asked for by `window_list::submit_preview`: the same cards, as a pinned popup that never takes
    /// the foreground.
    pub fn new_preview(anchor: Anchor, work: Rect, dpi: u32) -> Self {
        let snapshot = snapshot::current();
        let open = snapshot::set_open(snapshot.app.clone());
        preview::set_current(open);
        let mut this = Self::with(anchor, work, dpi, snapshot, Hooks::preview());
        this.open = open;
        this.preview = true;
        this
    }

    fn with(anchor: Anchor, work: Rect, dpi: u32, snapshot: Snapshot, hooks: Hooks) -> Self {
        let list = List::new(snapshot.windows, snapshot.front);
        let layout = layout_of(list.len(), work, dpi);
        let glass = glass_of(anchor, &layout, work, dpi);
        let mut this = Self {
            target: snapshot.target,
            list,
            layout,
            anchor,
            work,
            dpi,
            glass,
            hc: style::system_hc(),
            hover: None,
            hover_close: false,
            pointer: None,
            mouse: Pointer::default(),
            picked: None,
            painter: CardPainter::new(Slots {
                quad: 0,
                image: 0,
                text: 0,
            }),
            thumbs: Thumbs::new(),
            hooks,
            open: 0,
            preview: false,
            inside: preview::Inside::default(),
        };
        this.layout.show(this.list.selected());
        this
    }

    /// Lays the cards out again after the list changed: same scroll, the selection in view, the panel placed again.
    fn relayout(&mut self) {
        let first = self.layout.first_row;
        self.layout = layout_of(self.list.len(), self.work, self.dpi);
        self.layout.set_first_row(first);
        self.layout.show(self.list.selected());
        self.glass = glass_of(self.anchor, &self.layout, self.work, self.dpi);
    }

    /// The marks of the plates and close glyphs.
    fn marks(&self) -> Marks {
        Marks {
            selected: (!self.list.is_empty()).then(|| self.list.selected()),
            hover: self.hover,
            hover_close: self.hover_close,
        }
    }

    /// The windows of the cards, for the thumbnails.
    fn sources(&self) -> Vec<ThumbSource> {
        self.list
            .cards()
            .iter()
            .map(|c| ThumbSource {
                hwnd: c.hwnd,
                minimized: c.minimized,
            })
            .collect()
    }
}

/// The cards of `count` windows in a row (or a list when the row does not fit), within the work area.
fn layout_of(count: usize, work: Rect, dpi: u32) -> CardsLayout {
    layout(count, Mode::Row, Limits::row(work, dpi), dpi)
}

/// The panel on the screen: above the anchor, inside the work area.
fn glass_of(anchor: Anchor, layout: &CardsLayout, work: Rect, dpi: u32) -> Rect {
    place::place(
        anchor,
        (layout.panel.w, layout.panel.h),
        work,
        px(style::ANCHOR_GAP, dpi),
    )
}

impl Content for WindowList {
    fn max_levels(&self) -> usize {
        1
    }

    fn plan(&mut self) -> Vec<Plan> {
        vec![plan_of(self.glass, self.dpi)]
    }

    fn paint(&mut self, level: usize, win: &mut GlassWindow, glass: RectF, look: &Look) {
        if level != 0 {
            return;
        }
        win.set_glass(0, glass, px(style::RADIUS, self.dpi) as f32);
        // The thumbnails first: a card whose window has none (minimised, no preview) shows its icon big.
        let sources = self.sources();
        self.thumbs
            .sync(&self.layout, &sources, (self.glass.left, self.glass.top));
        let views: Vec<CardView<'_>> = self
            .list
            .cards()
            .iter()
            .enumerate()
            .map(|(i, c)| CardView {
                title: &c.title,
                placeholder: self.thumbs.placeholder(i),
            })
            .collect();
        let pal = style::palette(look, &self.hc);
        let view = View {
            origin: [glass.x, glass.y],
            cards: &views,
            marks: self.marks(),
            pal: &pal,
        };
        let cache = icons::shared();
        let target = &self.target;
        let mut icon_of = |_: usize, side: u32| -> Option<Arc<IconImage>> {
            cache.borrow_mut().get(target.as_ref()?, side)
        };
        self.painter.paint(win, &self.layout, &view, &mut icon_of);
    }

    fn event(&mut self, event: Event) -> Reply {
        self.on_event(event)
    }

    /// The app's windows changed (`window_list::update`): cards of closed windows go, new windows come, none left closes.
    fn external_changed(&mut self) -> Reply {
        match snapshot::take_update() {
            Some(app) => self.follow(app),
            None => Reply::IDLE,
        }
    }

    /// The app pumped the shared icon cache (`App::on_icons`; a real time change comes the same way): the icons that
    /// arrived are drawn.
    fn time_changed(&mut self) -> Reply {
        Reply {
            redraw: true,
            ..Reply::IDLE
        }
    }

    fn wants_middle(&self) -> bool {
        true
    }

    /// The pick that activates a window leaves the foreground to it; a pick that minimises one, or no pick, lets the
    /// host give it back to the window the user had.
    fn gives_foreground(&self) -> bool {
        matches!(self.picked, Some(Pick::Activate(_)))
    }

    fn opened(&mut self) -> TimerRequest {
        // The layer window was made by the first paint; the popup's windows are over it now.
        self.thumbs.raise();
        TimerRequest::Keep
    }

    fn raised(&mut self) {
        self.thumbs.raise();
    }

    fn closed(&mut self, _: CloseReason) {
        self.thumbs.release();
        snapshot::set_closed(self.open);
        // The dock hears of every close but a replacement (the preview that took its place is the current one).
        if self.preview && preview::take_current(self.open) {
            preview::post(preview::Signal::Closed, self.open);
        }
    }

    fn pin_id(&self) -> Option<&'static str> {
        self.preview.then_some(preview::ID)
    }

    /// The hover preview holds the dock through its own state (`preview_hash`), not as a menu: its close must not tell the
    /// dock that a menu closed (a right click closes it first, then opens the menu that holds the dock).
    fn announces_close(&self) -> bool {
        !self.preview
    }

    /// A fullscreen app hides the dock too: the hover preview closes (the dock lets go of it) rather than hides.
    fn closes_when_hidden(&self) -> bool {
        self.preview
    }

    /// A press on the preview never makes it take the foreground: the user's window keeps it.
    fn engages(&self) -> bool {
        !self.preview
    }
}

#[cfg(test)]
mod tests;
