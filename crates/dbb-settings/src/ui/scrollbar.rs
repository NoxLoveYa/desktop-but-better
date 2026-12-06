//! The page's overlay scroll bar (macOS style): a thin rounded thumb with no track, drawn in a gutter at the right edge of
//! the window, never over the cards. egui's own bar is hidden (`ScrollBarVisibility::AlwaysHidden`); the wheel still
//! scrolls, and this module draws the thumb and lets it be dragged.
//!
//! The thumb shows while the page scrolls and while the pointer is in the strip along the right edge, stays [`HOLD`]
//! seconds after that, then fades out over [`FADE`]. A frame is asked for only while it is waiting to fade or fading; a
//! hidden bar and a bar the pointer rests on cost nothing.

use egui::{pos2, vec2, CornerRadius, Rect, Sense, Ui};

use super::theme::Palette;

/// Width of the thumb.
pub const BAR_W: f32 = 6.0;
/// Space between the thumb and the window's right edge.
pub const EDGE: f32 = 6.0;
/// Width of the strip along the right edge in which the pointer wakes the bar.
pub const NEAR_W: f32 = 28.0;
/// Seconds the thumb stays after the last scroll or pointer movement near it.
const HOLD: f64 = 1.0;
/// Seconds the fade-out takes.
const FADE: f64 = 0.3;
const MIN_THUMB: f32 = 28.0;
/// The grab area is this much wider than the thumb on each side.
const SLACK: f32 = 2.0;
const THUMB_RADIUS: u8 = 3;
/// Space kept free at the bottom of the track (the window's rounded corner and the resize corner zone).
const BOTTOM_GAP: f32 = 16.0;

/// The column the thumb moves in: `full` is the glass body, `top` the space kept free above (the drag strip and buttons).
pub fn track(full: Rect, top: f32) -> Rect {
    Rect::from_min_max(
        pos2(full.right() - EDGE - BAR_W, full.top() + top),
        pos2(full.right() - EDGE, full.bottom() - BOTTOM_GAP),
    )
}

/// The strip along the right edge that wakes the bar.
pub fn near_strip(full: Rect, track: Rect) -> Rect {
    Rect::from_min_max(
        pos2(full.right() - NEAR_W, track.top()),
        pos2(full.right(), full.bottom()),
    )
}

/// The thumb in `track` for a view of `view` points over `content` points scrolled by `offset`; `None` when the content
/// fits.
pub fn thumb_rect(track: Rect, view: f32, content: f32, offset: f32) -> Option<Rect> {
    let max = content - view;
    if view <= 0.0 || max <= 0.5 {
        return None;
    }
    let height =
        (track.height() * view / content).clamp(MIN_THUMB.min(track.height()), track.height());
    let top = track.top() + (track.height() - height) * (offset / max).clamp(0.0, 1.0);
    Some(Rect::from_min_size(
        pos2(track.left(), top),
        vec2(track.width(), height),
    ))
}

/// The scroll offset that puts the top of a thumb `thumb_h` high at `thumb_top`, for content that scrolls `max` points.
pub fn offset_at(track: Rect, thumb_h: f32, max: f32, thumb_top: f32) -> f32 {
    let travel = track.height() - thumb_h;
    if travel <= 0.0 {
        return 0.0;
    }
    ((thumb_top - track.top()) / travel).clamp(0.0, 1.0) * max
}

/// How visible the thumb is, 0 to 1, `now` seconds after the clock's start and the last activity at `active_at`.
pub fn opacity(now: f64, active_at: f64) -> f32 {
    let idle = now - active_at;
    if idle <= HOLD {
        1.0
    } else if idle < HOLD + FADE {
        (1.0 - (idle - HOLD) / FADE) as f32
    } else {
        0.0
    }
}

/// What the bar remembers between frames.
#[derive(Debug, Default)]
pub struct ScrollBar {
    /// The scroll area as of the last frame: offset, height of the view, height of the content.
    offset: f32,
    view: f32,
    content: f32,
    /// Clock time of the last scroll, or of the pointer being in the strip.
    active_at: f64,
    /// The pointer was in the strip at the last frame.
    near: bool,
    /// Where on the thumb a drag took hold (distance from the thumb's top).
    grab: Option<f32>,
    /// The pointer is over the bar or dragging it: the thumb is brighter.
    hot: bool,
    /// Dev switch (`--scroll-to`): scroll to this offset at the next frame.
    pending: Option<f32>,
    /// Dev switch: keep the thumb shown.
    pinned: bool,
}

impl ScrollBar {
    /// Dev switch (`--scroll-to`): scroll to `y` points and keep the thumb shown, for captures.
    pub fn dev_scroll_to(&mut self, y: f32) {
        self.pending = Some(y);
        self.pinned = true;
    }

    /// Call before the scroll area: the offset the thumb's drag asks for, if any.
    pub fn drag(&mut self, ui: &mut Ui, track: Rect) -> Option<f32> {
        if let Some(y) = self.pending.take() {
            return Some(y);
        }
        let Some(thumb) = thumb_rect(track, self.view, self.content, self.offset) else {
            self.grab = None;
            self.hot = false;
            return None;
        };
        let grab_area = track.expand2(vec2(SLACK, 0.0));
        let response = ui.interact(
            grab_area,
            ui.scope_id().with("scroll-bar"),
            Sense::click_and_drag(),
        );
        let pointer = response
            .interact_pointer_pos()
            .filter(|_| response.is_pointer_button_down_on() || response.dragged());
        self.hot = response.hovered() || pointer.is_some();
        let Some(p) = pointer else {
            self.grab = None;
            return None;
        };
        // A press on the thumb keeps the spot; a press beside it centres the thumb on the pointer.
        let grab = *self.grab.get_or_insert(if thumb.contains(p) {
            p.y - thumb.top()
        } else {
            thumb.height() / 2.0
        });
        Some(offset_at(
            track,
            thumb.height(),
            self.content - self.view,
            p.y - grab,
        ))
    }

    /// Call after the scroll area, with what it reported: remembers it, draws the thumb and asks for the frames the fade
    /// needs.
    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        ui: &Ui,
        track: Rect,
        near: Rect,
        pal: &Palette,
        offset: f32,
        view: f32,
        content: f32,
    ) {
        let now = ui.input(|i| i.time);
        let scrolled = self.view > 0.0 && (offset - self.offset).abs() > 0.01;
        let near_now = self.grab.is_some()
            || ui
                .input(|i| i.pointer.latest_pos())
                .is_some_and(|p| near.contains(p));
        // The hold starts when the pointer leaves, not when it last moved inside.
        if scrolled || near_now || self.near {
            self.active_at = now;
        }
        self.near = near_now;
        (self.offset, self.view, self.content) = (offset, view, content);

        let alpha = if self.pinned || near_now {
            1.0
        } else {
            opacity(now, self.active_at)
        };
        if alpha <= 0.0 {
            return;
        }
        if !self.pinned && !near_now {
            let idle = now - self.active_at;
            if idle < HOLD {
                ui.ctx().request_repaint_after_secs((HOLD - idle) as f32);
            } else {
                ui.ctx().request_repaint();
            }
        }
        if let Some(thumb) = thumb_rect(track, view, content, offset) {
            let color = if self.hot { pal.scroll_hot } else { pal.scroll };
            ui.painter().rect_filled(
                thumb,
                CornerRadius::same(THUMB_RADIUS),
                color.gamma_multiply(alpha),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column() -> Rect {
        Rect::from_min_max(pos2(100.0, 40.0), pos2(106.0, 440.0))
    }

    #[test]
    fn the_thumb_follows_the_offset_and_is_absent_when_the_content_fits() {
        let t = column();
        assert!(thumb_rect(t, 400.0, 400.0, 0.0).is_none());
        assert!(thumb_rect(t, 0.0, 800.0, 0.0).is_none());
        let top = thumb_rect(t, 400.0, 800.0, 0.0).unwrap();
        assert_eq!((top.top(), top.height()), (40.0, 200.0));
        let bottom = thumb_rect(t, 400.0, 800.0, 400.0).unwrap();
        assert_eq!(bottom.bottom(), 440.0);
        // A very long page keeps a thumb one can grab; an offset past the end stays in the track.
        let long = thumb_rect(t, 400.0, 100_000.0, 1e9).unwrap();
        assert_eq!(long.height(), MIN_THUMB);
        assert_eq!(long.bottom(), 440.0);
    }

    #[test]
    fn dragging_maps_the_thumb_back_to_an_offset() {
        let t = column();
        let thumb = thumb_rect(t, 400.0, 800.0, 100.0).unwrap();
        let back = offset_at(t, thumb.height(), 400.0, thumb.top());
        assert!((back - 100.0).abs() < 0.01, "{back}");
        assert_eq!(offset_at(t, 200.0, 400.0, -50.0), 0.0);
        assert_eq!(offset_at(t, 200.0, 400.0, 900.0), 400.0);
        assert_eq!(offset_at(t, 400.0, 400.0, 50.0), 0.0);
    }

    #[test]
    fn the_thumb_holds_then_fades_to_nothing() {
        assert_eq!(opacity(10.0, 10.0), 1.0);
        assert_eq!(opacity(10.0 + HOLD, 10.0), 1.0);
        let mid = opacity(10.0 + HOLD + FADE / 2.0, 10.0);
        assert!(mid > 0.4 && mid < 0.6, "{mid}");
        assert_eq!(opacity(10.0 + HOLD + FADE, 10.0), 0.0);
        assert_eq!(opacity(99.0, 10.0), 0.0);
    }

    #[test]
    fn the_track_sits_in_the_gutter_beside_the_cards() {
        let full = Rect::from_min_size(pos2(24.0, 24.0), vec2(880.0, 640.0));
        let t = track(full, 40.0);
        assert_eq!(full.right() - t.right(), EDGE);
        assert_eq!(t.width(), BAR_W);
        assert!(t.top() >= full.top() + 40.0 && t.bottom() < full.bottom());
        let near = near_strip(full, t);
        assert!(near.contains(t.center()));
    }
}
