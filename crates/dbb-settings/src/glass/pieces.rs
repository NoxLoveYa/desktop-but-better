//! Plates to glass pieces, as pure numbers (`docs/settings-glass.md` 4.3 and 5.1): which plates become glass under egui,
//! where they sit in the layer, how a plate that leaves the window is cut, and the glass parameters of a piece.
//!
//! Units: a [`Plate`] is in points and window-local; everything here is in physical pixels. The layer is the size of the
//! window; the scene's canvas is the window grown by [`grow`] on every side, so the glass of a piece near the edge (its
//! film, the dark line, the shadow) still lies inside the canvas, which the scene insists on.

use dbb_glass::look::fit_params;
use dbb_glass::{GlassItem, GlassParams};
use egui::Rect;

use super::look::Look;
use crate::ui::skin::{Plate, Role};

/// The largest corner radius of a plate in points (the popup list's); the cut rule needs one number for all plates.
const MAX_PLATE_RADIUS_PT: f32 = 14.0;
/// How far a plate's shadow may reach past it, in points. A bigger shadow is shrunk to this: it is the same at every
/// scroll position, so a card's shading never changes while it scrolls.
const SHADOW_ROOM_PT: f32 = 24.0;
/// A cut edge lies at most this far outside the window, in points (see [`trim_of`]).
const TRIM_CAP_PT: f32 = 48.0;
/// Widths of the inner glow it takes to fall under half a level at its strongest (0.07 of white): `ln(0.07 * 255 / 0.5)`.
const GLOW_REACH: f32 = 3.6;
/// At most this many cards are glass at once; the farthest from the window's centre keep their veil only.
pub const MAX_CARDS: usize = 8;

/// A rectangle in whole pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PxRect {
    pub left: i32,
    pub top: i32,
    pub w: i32,
    pub h: i32,
}

impl PxRect {
    /// `rect` (points) at `ppp` pixels per point, rounded to whole pixels.
    pub fn of(rect: Rect, ppp: f32) -> Self {
        let f = |v: f32| {
            if v.is_finite() {
                (v * ppp).round() as i32
            } else {
                0
            }
        };
        let (left, top) = (f(rect.min.x), f(rect.min.y));
        Self {
            left,
            top,
            w: (f(rect.max.x) - left).max(0),
            h: (f(rect.max.y) - top).max(0),
        }
    }

    pub fn right(&self) -> i32 {
        self.left + self.w
    }

    pub fn bottom(&self) -> i32 {
        self.top + self.h
    }

    /// The part of `self` inside `other`, or `None` when it has no area.
    pub fn clip(&self, other: &PxRect) -> Option<PxRect> {
        let (left, top) = (self.left.max(other.left), self.top.max(other.top));
        let (right, bottom) = (
            self.right().min(other.right()),
            self.bottom().min(other.bottom()),
        );
        (right > left && bottom > top).then_some(PxRect {
            left,
            top,
            w: right - left,
            h: bottom - top,
        })
    }

    /// `self` grown by `by` on every side.
    pub fn grown(&self, by: i32) -> PxRect {
        PxRect {
            left: self.left - by,
            top: self.top - by,
            w: self.w + 2 * by,
            h: self.h + 2 * by,
        }
    }

    /// The integer centre a `GlassItem` is placed by: the glass edges then fall on `left` and `left + w` exactly for even
    /// and odd sizes alike.
    pub fn centre(&self) -> [i32; 2] {
        [self.left + self.w / 2, self.top + self.h / 2]
    }

    fn size(&self) -> [f32; 2] {
        [self.w as f32, self.h as f32]
    }
}

/// The glass that is drawn for one plate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub role: Role,
    /// Where the plate is, in window pixels, and the part of it that is glass.
    pub full: PxRect,
    pub cut: PxRect,
    /// Corner radius in pixels.
    pub radius: f32,
}

/// The stacking value of a role: sidebar under cards under the hero under the popup (`docs/settings-glass.md` 5.1).
fn z_of(role: Role) -> i32 {
    match role {
        Role::Body => 0,
        Role::Sidebar => 10,
        Role::Card => 20,
        Role::Hero => 30,
        Role::Popup => 40,
    }
}

/// The least a cut edge lies outside the window: the corner of the plate must be out of it.
fn corner_trim(ppp: f32) -> i32 {
    (MAX_PLATE_RADIUS_PT * ppp).ceil() as i32 + 2
}

/// The farthest a cut edge lies outside the window, in px: the most [`trim_of`] gives.
fn trim_cap(ppp: f32) -> i32 {
    ((TRIM_CAP_PT * ppp).ceil() as i32).max(corner_trim(ppp))
}

/// How far outside the window the cut edge of a plate of `full` lies. The layer crops to the window, so the cut never
/// shows, unless the glass of the cut edge reaches into the window. The inner glow does: it falls off as
/// `exp(-depth / width)` with a width that is a fraction of the shorter side, and at its strongest it is about 7 % white,
/// so it must have fallen under half a level by the window's edge (`GLOW_REACH` widths). The plate radius plus 2 px is the
/// least (the corner must be out of the window), the cap bounds the canvas; a plate bigger than the cap allows leaks a
/// little glow.
pub fn trim_of(full: &PxRect, ppp: f32) -> i32 {
    let min_side = full.w.min(full.h) as f32;
    let glow = GlassParams::default().glow_rel * min_side;
    let wanted = (GLOW_REACH * glow).ceil() as i32;
    wanted.max(corner_trim(ppp)).min(trim_cap(ppp))
}

/// Pixels the canvas reaches past the window on every side: the largest trim plus the shadow's room, up to a whole 8 px.
pub fn grow(ppp: f32) -> u32 {
    let px = trim_cap(ppp) as f32 + SHADOW_ROOM_PT * ppp;
    (px / 8.0).ceil() as u32 * 8
}

/// The room a piece's draw rect may use past its glass: what is left between the farthest cut edge and the canvas. A piece
/// that is cut nearer, or not at all, has more, but every piece gets this, so the shading does not depend on where the
/// piece is.
pub fn room(ppp: f32) -> i32 {
    grow(ppp) as i32 - trim_cap(ppp)
}

/// The pieces of one frame, in paint order: the plates that are glass (not the body, which DWM draws), each cut to
/// `window.grown(trim_of)`, and at most [`MAX_CARDS`] cards.
pub fn pieces(plates: &[Plate], ppp: f32, window: [u32; 2]) -> Vec<Piece> {
    let window = PxRect {
        left: 0,
        top: 0,
        w: window[0] as i32,
        h: window[1] as i32,
    };
    let mut out: Vec<Piece> = plates
        .iter()
        .filter(|p| p.role != Role::Body)
        .filter_map(|p| {
            let full = PxRect::of(p.rect, ppp);
            Some(Piece {
                role: p.role,
                full,
                cut: full.clip(&window.grown(trim_of(&full, ppp)))?,
                radius: f32::from(p.radius.nw) * ppp,
            })
        })
        .collect();
    cull_cards(&mut out, window.h as f32 / 2.0);
    out
}

/// Keeps the [`MAX_CARDS`] cards whose centre is nearest `middle` (a y in window pixels); ties go to the earlier card.
fn cull_cards(out: &mut Vec<Piece>, middle: f32) {
    let mut cards: Vec<(usize, f32)> = out
        .iter()
        .enumerate()
        .filter(|(_, p)| p.role == Role::Card)
        .map(|(i, p)| {
            (
                i,
                (p.full.top as f32 + p.full.h as f32 / 2.0 - middle).abs(),
            )
        })
        .collect();
    if cards.len() <= MAX_CARDS {
        return;
    }
    cards.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    let dropped: Vec<usize> = cards[MAX_CARDS..].iter().map(|c| c.0).collect();
    let mut index = 0;
    out.retain(|_| {
        index += 1;
        !dropped.contains(&(index - 1))
    });
}

/// `full` (the parameters of the whole piece) for the cut piece of size `cut`, with every size-relative field scaled so
/// that it resolves to the pixels it has on the whole piece. The glow width, the shadow, the lens and the blur are
/// fractions of the shorter side (`GlassParams::resolve`), so a card whose height is cut by the window edge would change
/// them while it scrolls.
fn pinned(full: GlassParams, cut: [f32; 2]) -> GlassParams {
    let (was, now) = (full.size_px[0].min(full.size_px[1]), cut[0].min(cut[1]));
    if !(was > 0.0 && now > 0.0) || was == now {
        return GlassParams {
            size_px: cut,
            ..full
        };
    }
    let k = was / now;
    GlassParams {
        size_px: cut,
        glow_rel: full.glow_rel * k,
        shadow_radius_rel: full.shadow_radius_rel * k,
        shadow_offset_rel: full.shadow_offset_rel * k,
        lens_depth_rel: full.lens_depth_rel * k,
        lens_disp_rel: full.lens_disp_rel * k,
        blur_scale: full.blur_scale * k,
        ..full
    }
}

/// The overlay glass of `piece` (option B: the rim, the dark line and the film; DWM draws the body), in the scene whose
/// canvas is the window grown by [`grow`]. `None` when it cannot be drawn (no area).
pub fn glass_item(piece: &Piece, look: &Look, ppp: f32) -> Option<GlassItem> {
    let dpi = (96.0 * ppp).round().max(1.0) as u32;
    let radius = piece
        .radius
        .min(piece.full.w.min(piece.full.h) as f32 / 2.0);
    let full = GlassParams {
        overlay: true,
        ..look.base(piece.full.size(), radius, dpi)
    };
    let params = fit_params(pinned(full, piece.cut.size()), room(ppp))?;
    let g = grow(ppp) as i32;
    let [x, y] = piece.cut.centre();
    Some(GlassItem {
        centre: [x + g, y + g],
        params,
    })
}

/// The scene items of `pieces`: `(z, item)` in paint order. Each z is distinct (the role's value, then the order), as the
/// scene asks of glass items.
pub fn items(pieces: &[Piece], look: &Look, ppp: f32) -> Vec<(i32, GlassItem)> {
    pieces
        .iter()
        .enumerate()
        .filter_map(|(i, p)| Some((z_of(p.role) * 1000 + i as i32, glass_item(p, look, ppp)?)))
        .collect()
}

#[cfg(test)]
mod tests;
