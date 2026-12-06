//! Drawing the overlay: the glass, the cards, the icons and the thumbnails, once the glass shows.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use dbb_glass::RectF;

use super::Overlay;
use crate::apps::{
    icons::{IconCache, IconImage},
    identity,
    launch::Target,
    AppId, Hwnd, SwitchEntry,
};
use crate::dock::items::target_of;
use crate::glass_window::{GlassWindow, Look};
use crate::menu::style;
use crate::window_cards::{CardView, Marks, ThumbSource, View};

impl Overlay {
    /// Draws the cards. Not called while the glass is hidden (the host asks `glass_hidden` first).
    pub(super) fn paint_cards(&mut self, win: &mut GlassWindow, glass: RectF, look: &Look) {
        self.sync_thumbs();
        win.set_glass(0, glass, self.layout.sizes.panel_radius as f32);
        let pal = style::palette(look, &self.hc);
        let cards: Vec<CardView<'_>> = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| CardView {
                title: &e.title,
                placeholder: self.thumbs.placeholder(i),
            })
            .collect();
        let view = View {
            origin: [glass.x, glass.y],
            cards: &cards,
            marks: Marks {
                selected: Some(self.session.selected()),
                hover: self.hover,
                hover_close: self.hover_close,
            },
            pal: &pal,
        };
        let (entries, targets, icons) = (&self.entries, &mut self.targets, &self.icons);
        let mut icon_of = |i: usize, px: u32| icon_for(icons, targets, entries, i, px);
        self.painter.paint(win, &self.layout, &view, &mut icon_of);
    }

    /// Registers, moves and releases the thumbnails to match the layout; raises their layer when it grew or came.
    fn sync_thumbs(&mut self) {
        let sources: Vec<ThumbSource> = self
            .entries
            .iter()
            .map(|e| ThumbSource {
                hwnd: e.hwnd,
                minimized: e.minimized,
            })
            .collect();
        self.thumbs
            .sync(&self.layout, &sources, (self.glass.left, self.glass.top));
        let live = self.thumbs.live();
        if live != self.live {
            // The layer window is made or changed: put it over the popup's windows (topmost band).
            self.thumbs.raise();
            self.live = live;
        }
    }
}

/// The icon of card `i` at `px`, or `None` while it is not ready (the first call asks the worker).
fn icon_for(
    icons: &RefCell<IconCache>,
    targets: &mut HashMap<Hwnd, Option<Target>>,
    entries: &[SwitchEntry],
    i: usize,
    px: u32,
) -> Option<Arc<IconImage>> {
    let entry = entries.get(i)?;
    let target = targets
        .entry(entry.hwnd)
        .or_insert_with(|| target_for(&entry.app, entry.hwnd))
        .as_ref()?;
    icons.borrow_mut().get(target, px)
}

/// What an app's icon is drawn from, as the dock does for a running app: its identity, and the image of the window's
/// process when the identity has no path (an AUMID the apps folder does not list, a process-only identity).
fn target_for(app: &AppId, hwnd: Hwnd) -> Option<Target> {
    let mut target = target_of(app);
    if target.as_ref().is_none_or(|t| t.path.is_none()) {
        let pid = identity::process_id(windows::Win32::Foundation::HWND(hwnd as *mut _));
        match (&mut target, identity::image_path(pid)) {
            (Some(t), path) => t.path = path,
            (None, Some(path)) => target = Some(Target::from_path(path)),
            (None, None) => {}
        }
    }
    target
}
