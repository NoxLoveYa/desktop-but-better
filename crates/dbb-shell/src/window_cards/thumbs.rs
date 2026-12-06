//! Live thumbnails of the cards' windows (docs/window-switching.md 4.2).
//!
//! One `dbb_win::thumbnail::Thumbnail` per **visible** card, drawn into a click-through layer window that covers the
//! panel. Registered by [`Thumbs::sync`] when the cards are shown, moved when the layout changes or scrolls, released
//! when a card leaves the view and all at once by [`Thumbs::release`]; the layer window goes with them. List mode has
//! none. Nothing runs between calls: DWM composes the sources while they are registered, and that is the whole cost.
//!
//! A minimised window whose thumbnail is DWM's no-preview picture (`Thumbnail::is_placeholder`) is hidden; the painter
//! draws the app icon in its box instead ([`Thumbs::placeholder`]). Asked once per window, again when it is restored or
//! minimised.
//!
//! **One query per card on a sync that changes nothing.** The source size is asked once per card per sync; a thumbnail
//! is placed (its box set) when it is registered, when its box moves (a list or layout change, a scroll), when its
//! window is resized or when the window's minimised state changes; a sync after a hover finds it placed already and
//! sets nothing. A layer window or a registration that failed
//! is remembered for the life of the [`Thumbs`] (one popup), so a paint does not try and warn again.

use dbb_win::{
    backdrop::Rect,
    thumbnail::{Placement, ThumbLayer, Thumbnail},
    window::raw_window_rect,
};
use windows::Win32::Foundation::HWND;

use super::layout::{fit_thumb, CardsLayout, MAX_VISIBLE};
use crate::popover::IRect;

/// The window behind one card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThumbSource {
    pub hwnd: isize,
    /// The window is minimised (its thumbnail may be DWM's placeholder).
    pub minimized: bool,
}

struct Entry {
    hwnd: isize,
    /// The card it is on now.
    index: usize,
    /// What the thumbnail was placed for (`None`: not yet).
    placed: Option<Placed>,
    /// The box shows the app icon instead of a thumbnail.
    placeholder: bool,
    thumb: Thumbnail,
}

/// What a thumbnail was placed for: where its box is, the size of its window (the aspect the picture is fitted with) and
/// whether the window was minimised.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Placed {
    pub(super) thumb_box: IRect,
    pub(super) source: (i32, i32),
    pub(super) minimized: bool,
}

/// What a sync owes DWM for a thumbnail that was placed for `before` and is wanted for `now`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Work {
    /// Nothing changed: DWM has the placement already.
    Nothing,
    /// The box moved or the window was resized: place it again.
    Place,
    /// The minimised state changed (or it was never placed): tell a placeholder again, then place it.
    ProbeAndPlace,
}

pub(super) fn work(before: Option<Placed>, now: Placed) -> Work {
    match before {
        Some(p) if p == now => Work::Nothing,
        Some(p) if p.minimized == now.minimized => Work::Place,
        _ => Work::ProbeAndPlace,
    }
}

/// The thumbnails of a set of cards and the window they draw into.
#[derive(Default)]
pub struct Thumbs {
    /// Declared before `layer`: thumbnails unregister before their window is destroyed.
    entries: Vec<Entry>,
    layer: Option<ThumbLayer>,
    /// The layer window could not be made: no thumbnails for this popup (the cards show their icons).
    layer_failed: bool,
    /// Windows whose thumbnail could not be registered: not asked again.
    refused: Vec<isize>,
}

/// The visible cards that have a window: `(card index, hwnd)`, at most [`MAX_VISIBLE`]. Empty in list mode.
pub(super) fn wanted(layout: &CardsLayout, sources: &[ThumbSource]) -> Vec<(usize, isize)> {
    if layout.list_mode {
        return Vec::new();
    }
    layout
        .visible()
        .filter_map(|i| Some((i, sources.get(i)?.hwnd)))
        .take(MAX_VISIBLE)
        .collect()
}

/// The windows of `have` that `want` no longer names (their thumbnails are released).
pub(super) fn released(have: &[isize], want: &[(usize, isize)]) -> Vec<isize> {
    have.iter()
        .copied()
        .filter(|h| !want.iter().any(|&(_, w)| w == *h))
        .collect()
}

/// The windows of `want` that `have` has no thumbnail for yet (they are registered).
pub(super) fn added(have: &[isize], want: &[(usize, isize)]) -> Vec<(usize, isize)> {
    want.iter()
        .copied()
        .filter(|(_, w)| !have.contains(w))
        .collect()
}

impl Thumbs {
    pub fn new() -> Self {
        Self::default()
    }

    /// How many thumbnails are registered.
    pub fn live(&self) -> usize {
        self.entries.len()
    }

    /// Card `index` shows the app icon where the thumbnail would be: it has no live thumbnail (a minimised window with no
    /// preview, a registration that failed, a card that is not synced yet).
    pub fn placeholder(&self, index: usize) -> bool {
        self.entries
            .iter()
            .find(|e| e.index == index)
            .is_none_or(|e| e.placeholder)
    }

    /// Makes the thumbnails what `layout` shows: registers the visible cards' windows, moves the ones that were there,
    /// releases the others. `sources[i]` is the window of card `i`; `panel_at` the panel's top-left on the screen. The
    /// layer window is made and shown on the first call that has a card to draw, and sized to the panel.
    pub fn sync(&mut self, layout: &CardsLayout, sources: &[ThumbSource], panel_at: (i32, i32)) {
        if self.layer_failed {
            return;
        }
        let want = wanted(layout, sources);
        if want.is_empty() {
            self.release();
            return;
        }
        let have: Vec<isize> = self.entries.iter().map(|e| e.hwnd).collect();
        let gone = released(&have, &want);
        self.entries.retain(|e| !gone.contains(&e.hwnd));
        if !self.ensure_layer(layout, panel_at) {
            self.entries.clear();
            return;
        }
        let dest = self.layer.as_ref().map_or(0, ThumbLayer::hwnd);
        for (index, hwnd) in added(&have, &want) {
            if self.refused.contains(&hwnd) {
                continue;
            }
            match Thumbnail::register(dest, hwnd) {
                Ok(thumb) => self.entries.push(Entry {
                    hwnd,
                    index,
                    placed: None,
                    placeholder: false,
                    thumb,
                }),
                Err(e) => {
                    log::warn!("window cards: thumbnail of {hwnd:#x}: {e}");
                    self.refused.push(hwnd);
                }
            }
        }
        for (index, hwnd) in want {
            let Some(entry) = self.entries.iter_mut().find(|e| e.hwnd == hwnd) else {
                continue;
            };
            entry.index = index;
            let minimized = sources.get(index).is_some_and(|s| s.minimized);
            place(entry, layout, minimized);
        }
    }

    /// The layer window of the panel, made when missing and moved to the panel. `false`: it could not be made.
    fn ensure_layer(&mut self, layout: &CardsLayout, at: (i32, i32)) -> bool {
        let screen = Rect {
            left: at.0,
            top: at.1,
            right: at.0 + layout.panel.w,
            bottom: at.1 + layout.panel.h,
        };
        match self.layer.as_mut() {
            Some(layer) => layer.set_rect(screen),
            None => match ThumbLayer::new(screen) {
                Ok(layer) => {
                    layer.show();
                    self.layer = Some(layer);
                }
                Err(e) => {
                    log::warn!("window cards: thumbnail layer: {e}");
                    self.layer_failed = true;
                    return false;
                }
            },
        }
        true
    }

    /// Puts the layer at the top of the topmost band again, over the popup's windows: call it from the popup content's
    /// `opened` and `raised`.
    pub fn raise(&self) {
        if let Some(layer) = &self.layer {
            layer.raise();
        }
    }

    /// Releases every thumbnail and destroys the layer window. Also what dropping the value does.
    pub fn release(&mut self) {
        self.entries.clear();
        self.layer = None;
    }
}

/// Tells DWM where the thumbnail of `entry` goes: its source fitted into the card's box, or hidden.
fn place(entry: &mut Entry, layout: &CardsLayout, minimized: bool) {
    let Some(rects) = layout.rects(entry.index) else {
        entry.thumb.hide();
        return;
    };
    // The size of the window is asked once per sync (one cheap call), so a window resized while the cards are open is
    // fitted again.
    let Ok(size) = entry.thumb.source_size() else {
        // The window is gone: the card goes with the next list update; meanwhile it shows its icon.
        entry.placeholder = true;
        entry.thumb.hide();
        return;
    };
    let now = Placed {
        thumb_box: rects.thumb_box,
        source: size,
        minimized,
    };
    match work(entry.placed, now) {
        Work::Nothing => return,
        // The round trip to DWM that tells a placeholder is made once per window and state.
        Work::ProbeAndPlace => entry.placeholder = probe(&entry.thumb, entry.hwnd, minimized),
        Work::Place => {}
    }
    entry.placed = Some(now);
    if entry.placeholder || size.0 <= 0 || size.1 <= 0 {
        entry.thumb.hide();
        return;
    }
    let r = fit_thumb(size, rects.thumb_box);
    entry.thumb.place(Placement::Shown {
        dest: Rect {
            left: r.x,
            top: r.y,
            right: r.x + r.w,
            bottom: r.y + r.h,
        },
        opacity: 255,
    });
}

/// The thumbnail is DWM's no-preview picture: only a minimised window can be.
fn probe(thumb: &Thumbnail, hwnd: isize, minimized: bool) -> bool {
    if !minimized {
        return false;
    }
    let Some((left, top, right, bottom)) = raw_window_rect(HWND(hwnd as *mut _)) else {
        return false;
    };
    thumb.is_placeholder(Rect {
        left,
        top,
        right,
        bottom,
    })
}

#[cfg(test)]
mod tests;
