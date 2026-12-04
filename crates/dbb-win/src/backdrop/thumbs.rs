//! [`ThumbSet`]: the DWM thumbnails (`DwmRegisterThumbnail`) of one mirror window, one per window
//! behind the region, at 1:1, in z-order.
//!
//! It diffs a window list ([`behind`](super::windows_set::behind), bottom to top) against what is
//! registered, registers the thumbnails of the windows that changed (DWM draws them in
//! registration order: the first one registered is the bottom one) and sets `rcSource` /
//! `rcDestination` / opacity so each window lands at its screen position minus the region origin,
//! with its DWM shadow (the grown source, see [`layout_thumbnail`]).

use std::collections::HashSet;

use windows::Win32::{
    Foundation::RECT,
    Graphics::Dwm::{
        DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
        DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES,
    },
};

use super::{
    fidelity::{hwnd, is_placeholder, layered_opacity},
    geometry::{layout_thumbnail, Rect, Region},
    windows_set::{window_margin, WinEntry},
};

const DWM_TNP_RECTDESTINATION: u32 = 0x1;
const DWM_TNP_RECTSOURCE: u32 = 0x2;
const DWM_TNP_OPACITY: u32 = 0x4;
const DWM_TNP_VISIBLE: u32 = 0x8;

struct Thumb {
    src: isize,
    handle: isize,
    /// The window rectangle the thumbnail was last laid out for.
    rect: Rect,
    /// DWM showed its no-preview placeholder for this window: the thumbnail is hidden.
    placeholder: bool,
    /// The layered opacity the thumbnail was last laid out with.
    opacity: u8,
}

/// The thumbnails of one mirror window, bottom to top.
pub struct ThumbSet {
    dest: isize,
    region: Region,
    thumbs: Vec<Thumb>,
    /// Windows in the list whose thumbnail is DWM's no-preview placeholder (hidden).
    placeholders: HashSet<isize>,
    /// Registrations DWM refused (the window cannot be thumbnailed).
    pub refused: u64,
}

fn rect_of(r: Rect) -> RECT {
    RECT {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

impl ThumbSet {
    /// An empty set that draws into the window `dest` (`HWND` as an integer), which covers
    /// `region`.
    pub fn new(dest: isize, region: Region) -> Self {
        Self {
            dest,
            region,
            thumbs: Vec::new(),
            placeholders: HashSet::new(),
            refused: 0,
        }
    }

    /// The region the mirror window covers now; the next [`apply`](Self::apply) lays out for it.
    pub fn set_region(&mut self, region: Region) {
        self.region = region;
    }

    /// The region the set lays out for.
    pub fn region(&self) -> Region {
        self.region
    }

    /// True when `src` has a thumbnail in the set.
    pub fn contains(&self, src: isize) -> bool {
        self.thumbs.iter().any(|t| t.src == src)
    }

    /// Sets a thumbnail's rectangles, opacity and visibility. Hidden when the grown window
    /// misses the region or the window has no content of its own (`placeholder`).
    fn lay_out(&self, src: isize, handle: isize, rect: Rect, placeholder: bool) {
        let layout = layout_thumbnail(rect, window_margin(src), self.region);
        let props = match layout {
            Some((source, dest)) if !placeholder => DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_OPACITY | DWM_TNP_VISIBLE,
                rcDestination: rect_of(dest),
                rcSource: rect_of(source),
                // A layered window with LWA_ALPHA is composed at that opacity on the monitor;
                // its thumbnail would be drawn at full opacity.
                opacity: layered_opacity(src),
                fVisible: true.into(),
                fSourceClientAreaOnly: false.into(),
            },
            _ => DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_VISIBLE,
                fVisible: false.into(),
                ..Default::default()
            },
        };
        // SAFETY: `handle` is a live thumbnail of this set, `props` a valid description. A stale
        // handle makes the call fail, not misbehave.
        let _ = unsafe { DwmUpdateThumbnailProperties(handle, &props) };
    }

    /// Whether the registered thumbnail shows DWM's no-preview placeholder. The query is a round
    /// trip to DWM: 50 us for a window with content, about 1 ms when DWM has to make the
    /// placeholder. So it is asked once per window (`placeholders`) and again only when that
    /// window announces itself ([`recheck`](Self::recheck)).
    fn placeholder_at(handle: isize, rect: Rect) -> bool {
        // SAFETY: `handle` is a live thumbnail of the set.
        let Ok(size) = (unsafe { DwmQueryThumbnailSourceSize(handle) }) else {
            return false;
        };
        is_placeholder((size.cx, size.cy), rect)
    }

    /// Makes the registered thumbnails the list `entries` (bottom to top). The longest common
    /// bottom part is kept (only its rectangles are updated); the rest is unregistered and
    /// registered again in order, so the draw order follows the z-order. Returns how many
    /// thumbnails were (re)registered.
    pub fn apply(&mut self, entries: &[WinEntry]) -> usize {
        let keep = self
            .thumbs
            .iter()
            .zip(entries)
            .take_while(|(t, e)| t.src == e.hwnd)
            .count();
        for t in self.thumbs.drain(keep..) {
            // SAFETY: the handle was registered by this set and is unregistered once.
            let _ = unsafe { DwmUnregisterThumbnail(t.handle) };
        }
        let mut registered = 0;
        for e in &entries[keep..] {
            // SAFETY: plain call with two window handles; failure is counted in `refused`.
            match unsafe { DwmRegisterThumbnail(hwnd(self.dest), hwnd(e.hwnd)) } {
                Ok(handle) => {
                    // A window found to have no content stays so until it announces itself.
                    let placeholder = self.placeholders.contains(&e.hwnd)
                        || Self::placeholder_at(handle, e.rect);
                    if placeholder {
                        self.placeholders.insert(e.hwnd);
                    }
                    self.lay_out(e.hwnd, handle, e.rect, placeholder);
                    self.thumbs.push(Thumb {
                        src: e.hwnd,
                        handle,
                        rect: e.rect,
                        placeholder,
                        opacity: layered_opacity(e.hwnd),
                    });
                    registered += 1;
                }
                Err(_) => self.refused += 1,
            }
        }
        // Entries that were refused leave the lists different lengths; update by window. A
        // thumbnail is laid out again only when something it depends on changed (an unchanged
        // update would still make DWM produce a mirror frame): the rectangle or the layered
        // opacity.
        for i in 0..self.thumbs.len() {
            let Some(e) = entries.iter().find(|e| e.hwnd == self.thumbs[i].src) else {
                continue;
            };
            let opacity = layered_opacity(e.hwnd);
            let t = &self.thumbs[i];
            if e.rect != t.rect || opacity != t.opacity {
                let (handle, placeholder) = (t.handle, t.placeholder);
                self.lay_out(e.hwnd, handle, e.rect, placeholder);
                let t = &mut self.thumbs[i];
                (t.rect, t.opacity) = (e.rect, opacity);
            }
        }
        // Windows that left the list are forgotten (their handle may be reused).
        self.placeholders.retain(|h| entries.iter().any(|e| e.hwnd == *h));
        registered
    }

    /// The window `src` announced itself (shown, moved, uncloaked): if its thumbnail was hidden
    /// as a placeholder, ask again whether it has content now.
    pub fn recheck(&mut self, src: isize) {
        if !self.placeholders.contains(&src) {
            return;
        }
        let Some(i) = self.thumbs.iter().position(|t| t.src == src) else {
            return;
        };
        let (handle, rect) = (self.thumbs[i].handle, self.thumbs[i].rect);
        if !Self::placeholder_at(handle, rect) {
            self.placeholders.remove(&src);
            self.thumbs[i].placeholder = false;
            self.lay_out(src, handle, rect, false);
        }
    }

    /// A window of the set moved or resized: lay its thumbnail out again. False when the window
    /// is not in the set.
    pub fn move_window(&mut self, src: isize, rect: Rect) -> bool {
        let Some(i) = self.thumbs.iter().position(|t| t.src == src) else {
            return false;
        };
        if self.thumbs[i].rect != rect {
            let (handle, placeholder) = (self.thumbs[i].handle, self.thumbs[i].placeholder);
            self.lay_out(src, handle, rect, placeholder);
            self.thumbs[i].rect = rect;
        }
        true
    }

    /// Unregisters every thumbnail (DWM then has nothing to update for the mirror).
    pub fn clear(&mut self) {
        for t in self.thumbs.drain(..) {
            // SAFETY: the handle was registered by this set and is unregistered once.
            let _ = unsafe { DwmUnregisterThumbnail(t.handle) };
        }
    }
}

impl Drop for ThumbSet {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_set_has_nothing_and_remembers_its_region() {
        let region = Region { x: 5, y: 6, w: 100, h: 50 };
        let mut set = ThumbSet::new(1, region);
        assert!(!set.contains(1));
        assert_eq!(set.region(), region);
        let moved = Region { x: 7, ..region };
        set.set_region(moved);
        assert_eq!(set.region(), moved);
        assert!(!set.move_window(1, Rect { left: 0, top: 0, right: 1, bottom: 1 }));
        // Applying the empty list registers nothing and needs no window.
        assert_eq!(set.apply(&[]), 0);
        set.clear();
    }
}
