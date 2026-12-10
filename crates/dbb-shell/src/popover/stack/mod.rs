//! The folder stack's popover (`docs/dock-extras.md` 4.3): the newest items of a folder as a grid of thumbnails above the
//! stack's dock icon, a header with the folder's name and a footer with "Open in Explorer" and "N more". Glass and
//! look as the other popovers; never pinned (a pick or a click elsewhere ends it, like a menu).
//!
//! ```text
//! layout.rs   Layout, Hit    the boxes: header, grid (5 columns at most), body of an empty folder, footer (pure)
//! input.rs    Focus, Walk    hover, click, the drag threshold, the keyboard (pure apart from the injected hooks)
//! paint.rs    more_text      thumbnails, names in two lines, the footer; the pure texts
//! ```
//!
//! # Who does what
//!
//! The popover is **asked for** like the window list: the dock calls [`submit`] with what it knows (the folder, its
//! name, the last listing or none) and the app opens the content, [`Stack::new`], from the request. It lists nothing and
//! watches nothing: the dock's `dbb-stack` worker lists the folder (`dbb_win::folder_list::newest`) and hands every
//! result to [`update`]; the app holds the `DirWatch` of the folder while [`is_open`] and asks the worker again after a
//! change burst. The open popover swaps the new list in on [`Content::external_changed`], keeping the lit item by its path.
//!
//! # What a click does
//!
//! Nothing runs in the popover. A click, a key or a drag closes it with an [`Action`], and from [`Content::closed`] a
//! [`Pick`] (the action and the path it is about) is queued for [`take_pick`] and `WM_APP_DRAG_OUT` is posted to the app
//! window. The app runs it after the popover is gone: open the item or the folder, the item menu (ours, or the shell's
//! with `shell`), the move to the bin, the drag (`dbb_win::ole::drag_paths`, the button still held).
//!
//! # Thumbnails
//!
//! The popover owns an `IconCache` made at open and dropped at close. Each cell draws its thumbnail when the cache has
//! it, else the icon of the file's type from the shared cache (a folder has none until its own icon comes). A cloud
//! placeholder only asks for what the shell already has, so no file is downloaded. The cache's worker posts
//! `WM_APP_STACK` to the app window, whose handler must call `popup::content_changed()` for the thumbnails to be drawn.
//!
//! Nothing runs while the popover is open and still: no timer, no frame clock, no wait handle of its own.

mod input;
mod layout;
mod paint;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

use dbb_glass::RectF;
use dbb_win::{backdrop::Rect, folder_list::Entry};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::{GetSystemMetrics, PostMessageW, SM_CXDRAG, SM_CYDRAG},
};

use super::{measure, plan as plan_of, Measurer};
use crate::apps::icons::{IconCache, IconImage, Notify};
use crate::glass_window::{GlassWindow, Look};
use crate::menu::style::{self, px, Hc};
use crate::msgs::{
    self,
    dock_extras::{WM_APP_DRAG_OUT, WM_APP_STACK},
};
use crate::popup::{self, place, Anchor, CloseReason, Content, Event, Plan, Reply};
use input::{Focus, Press};
use layout::{Hit, Layout, MAX_ITEMS};

/// What the user asked of the popover, by item index. Every one closes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// A click or Enter on an item: its default verb (a folder opens in Explorer).
    Open(usize),
    /// The "Open in Explorer" link.
    OpenFolder,
    /// The pointer went past the drag threshold with the button down on an item: start the drag of its file.
    DragOut(usize),
    /// Delete: move the item to the Recycle Bin.
    Trash(usize),
    /// The item menu at screen point `at`. `shell`: Shift + right click, the real shell menu (`docs/dock-extras.md` 4.6);
    /// else our glass menu (Open, Open with, Show in Explorer, Copy, Move to Recycle Bin).
    Menu {
        item: usize,
        at: (i32, i32),
        shell: bool,
    },
}

/// An [`Action`] and the path it is about: the item's, or the folder's for [`Action::OpenFolder`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    pub action: Action,
    pub path: PathBuf,
}

/// One folder listing: the items shown, newest first by the stack's sort, and the folder's total when the lister knows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub entries: Vec<Entry>,
    /// Items in the folder (the same exclusions as `entries`): "N more" says how many the grid leaves out. `None`: unknown,
    /// no such text.
    pub total: Option<usize>,
}

/// What the popover shows of the folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Contents {
    /// The first listing is on its way (and there was no earlier one): an empty grid, no text.
    #[default]
    Pending,
    #[allow(dead_code)] // first caller: DK2
    Listed(Listing),
    /// The folder is missing or denied: "Folder not available", no footer.
    #[allow(dead_code)] // first caller: DK2
    Unavailable,
}

/// What the dock hands the popover: the stack and the last thing known of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// The folder's display name: the header.
    pub name: String,
    pub folder: PathBuf,
    pub contents: Contents,
}

/// What the popover reads and does outside itself (injected in the tests).
#[derive(Clone, Copy)]
struct Hooks {
    /// Hands the pick of the closed popover to the app.
    deliver: fn(Pick),
    /// Shift is down (Shift + right click, Shift + F10, Shift + Tab).
    shift: fn() -> bool,
    /// Half the drag rectangle (`SM_CXDRAG`, `SM_CYDRAG`), device pixels.
    drag: fn() -> (i32, i32),
}

impl Hooks {
    fn system() -> Self {
        Self {
            deliver,
            shift: popup::shift_down,
            drag: || {
                // SAFETY: plain calls.
                unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) }
            },
        }
    }
}

thread_local! {
    /// What [`submit`] kept for the popover the app opens next.
    static SNAPSHOT: RefCell<Option<Snapshot>> = const { RefCell::new(None) };
    /// The newest [`update`], taken by the open popover.
    static UPDATE: RefCell<Option<Contents>> = const { RefCell::new(None) };
    static PICKS: RefCell<VecDeque<Pick>> = const { RefCell::new(VecDeque::new()) };
    static OPEN: Cell<bool> = const { Cell::new(false) };
}

/// Keeps what the popover opens with; the app's turn of the loop opens it (`popover::Request`). UI thread only.
#[allow(dead_code)] // first caller: DK2
pub fn submit(snapshot: Snapshot) {
    SNAPSHOT.with(|s| *s.borrow_mut() = Some(snapshot));
}

/// A new listing (or the failure of one) for the open popover, which swaps it in. Nothing happens when none is open.
#[allow(dead_code)] // first caller: DK2
pub fn update(contents: Contents) {
    if is_open() {
        UPDATE.with(|u| *u.borrow_mut() = Some(contents));
        popup::content_changed();
    }
}

/// The popover is open: the app holds the folder's change notification meanwhile.
#[allow(dead_code)] // first caller: DK2
pub fn is_open() -> bool {
    OPEN.with(Cell::get)
}

/// The next pick of a closed popover, oldest first (`WM_APP_DRAG_OUT` says there is one).
#[allow(dead_code)] // first caller: X9
pub fn take_pick() -> Option<Pick> {
    PICKS.with(|p| p.borrow_mut().pop_front())
}

/// The product's delivery: queued, and the app window woken.
fn deliver(pick: Pick) {
    PICKS.with(|p| p.borrow_mut().push_back(pick));
    let app = msgs::app_hwnd();
    if app != 0 {
        // SAFETY: a plain call; a window that is gone makes it fail, which is fine.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(app as *mut _)),
                WM_APP_DRAG_OUT,
                WPARAM(0),
                LPARAM(0),
            )
        };
    }
}

pub struct Stack {
    name: String,
    folder: PathBuf,
    contents: Contents,
    layout: Layout,
    /// The two lines of each item's name.
    names: Vec<[String; 2]>,
    anchor: Anchor,
    work: Rect,
    /// The glass rectangle on the screen.
    glass: Rect,
    dpi: u32,
    hc: Hc,
    hover: Option<Hit>,
    focus: Option<Focus>,
    press: Option<Press>,
    /// The action that closes the popover, delivered by [`Content::closed`].
    picked: Option<Action>,
    /// The thumbnails' own cache (`None` in the tests); dropped with the popover.
    cache: Option<IconCache>,
    /// The picture each image slot holds.
    images: Vec<Option<Arc<IconImage>>>,
    /// Items drawn last time (the slots past a shorter list are cleared).
    drawn: usize,
    hooks: Hooks,
    measure: Measurer,
}

impl Stack {
    /// The popover above `anchor` (the stack's icon) on the monitor with work area `work`, from the snapshot [`submit`] kept.
    #[allow(dead_code)] // first caller: X9
    pub fn new(anchor: Anchor, work: Rect, dpi: u32) -> Self {
        let snapshot = SNAPSHOT.with(|s| s.borrow_mut().take()).unwrap_or_default();
        let cache = IconCache::new(Notify {
            hwnd: msgs::app_hwnd(),
            msg: WM_APP_STACK,
        });
        Self::with(
            anchor,
            work,
            dpi,
            snapshot,
            Hooks::system(),
            Some(cache),
            measure,
        )
    }

    fn with(
        anchor: Anchor,
        work: Rect,
        dpi: u32,
        snapshot: Snapshot,
        hooks: Hooks,
        cache: Option<IconCache>,
        measure: Measurer,
    ) -> Self {
        let mut contents = snapshot.contents;
        cut(&mut contents);
        OPEN.with(|o| o.set(true));
        let mut this = Self {
            name: snapshot.name,
            folder: snapshot.folder,
            contents,
            layout: Layout::new(dpi, 0, None),
            names: Vec::new(),
            anchor,
            work,
            // Placed by the `relayout` below.
            glass: work,
            dpi,
            hc: style::system_hc(),
            hover: None,
            focus: None,
            press: None,
            picked: None,
            cache,
            images: Vec::new(),
            drawn: 0,
            hooks,
            measure,
        };
        this.relayout();
        this
    }

    /// The items shown.
    fn entries(&self) -> &[Entry] {
        match &self.contents {
            Contents::Listed(l) => &l.entries,
            _ => &[],
        }
    }

    /// The boxes, the names and the place on the screen for the contents now.
    fn relayout(&mut self) {
        let n = self.entries().len();
        let footer = paint::footer_of(&self.contents, n, self.measure, self.dpi);
        self.layout = Layout::new(self.dpi, n, footer);
        let hint = style::styles(self.dpi).hint;
        let measure = self.measure;
        let width = |s: &str| measure(s, &hint).0;
        self.names = (0..n)
            .map(|i| paint::split_name(&self.entries()[i].name, self.layout.name(i).w, &width))
            .collect();
        self.glass = place::place(
            self.anchor,
            (self.layout.w, self.layout.h),
            self.work,
            px(style::ANCHOR_GAP, self.dpi),
        );
    }

    /// Swaps in a new listing: the lit item and the item under the pointer are followed by their paths.
    fn apply(&mut self, mut contents: Contents) -> Reply {
        cut(&mut contents);
        if contents == self.contents {
            return Reply::IDLE;
        }
        let path_of = |s: &Self, i: usize| s.entries().get(i).map(|e| e.path.clone());
        let hover = match self.hover {
            Some(Hit::Item(i)) => Some(path_of(self, i)),
            _ => None,
        };
        let focus = match self.focus {
            Some(Focus::Item(i)) => Some(path_of(self, i)),
            _ => None,
        };
        let (hover_footer, focus_footer) = (
            self.hover == Some(Hit::Footer),
            self.focus == Some(Focus::Footer),
        );
        self.contents = contents;
        self.relayout();
        let find = |s: &Self, p: Option<PathBuf>| {
            p.and_then(|p| s.entries().iter().position(|e| e.path == p))
        };
        self.hover = match hover {
            Some(p) => find(self, p).map(Hit::Item),
            None => hover_footer
                .then_some(Hit::Footer)
                .filter(|_| self.layout.has_footer),
        };
        self.focus = match focus {
            Some(p) => find(self, p).map(Focus::Item),
            None => focus_footer
                .then_some(Focus::Footer)
                .filter(|_| self.layout.has_footer),
        };
        self.press = None;
        Reply {
            redraw: true,
            ..Reply::IDLE
        }
    }

    /// The path an action is about.
    fn path_of(&self, action: Action) -> Option<PathBuf> {
        match action {
            Action::OpenFolder => Some(self.folder.clone()),
            Action::Open(i)
            | Action::DragOut(i)
            | Action::Trash(i)
            | Action::Menu { item: i, .. } => self.entries().get(i).map(|e| e.path.clone()),
        }
    }
}

/// Keeps at most [`MAX_ITEMS`] items.
fn cut(contents: &mut Contents) {
    if let Contents::Listed(l) = contents {
        l.entries.truncate(MAX_ITEMS);
    }
}

impl Content for Stack {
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
        let pal = style::palette(look, &self.hc);
        self.paint_all(win, [glass.x, glass.y], &pal);
    }

    fn event(&mut self, event: Event) -> Reply {
        self.on_event(event)
    }

    /// The new listing, or thumbnails that arrived in the popover's own cache.
    fn external_changed(&mut self) -> Reply {
        let arrived = self.cache.as_mut().is_some_and(|c| !c.pump().is_empty());
        let reply = match UPDATE.with(|u| u.borrow_mut().take()) {
            Some(contents) => self.apply(contents),
            None => Reply::IDLE,
        };
        Reply {
            redraw: reply.redraw || arrived,
            ..reply
        }
    }

    /// The app pumped the shared icon cache (the type icons): what arrived is drawn.
    fn time_changed(&mut self) -> Reply {
        Reply {
            redraw: true,
            ..Reply::IDLE
        }
    }

    fn wants_middle(&self) -> bool {
        true
    }

    /// The item menu opens at once from the pick: the foreground stays away from the user's window.
    fn hands_over(&self) -> bool {
        matches!(self.picked, Some(Action::Menu { .. }))
    }

    fn closed(&mut self, _: CloseReason) {
        OPEN.with(|o| o.set(false));
        UPDATE.with(|u| *u.borrow_mut() = None);
        let Some(action) = self.picked.take() else {
            return;
        };
        if let Some(path) = self.path_of(action) {
            (self.hooks.deliver)(Pick { action, path });
        }
    }
}

#[cfg(test)]
mod tests;
