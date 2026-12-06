//! The seam between the shared widgets and the two looks (`docs/settings-glass.md` 5.1). A widget that paints a plate (the
//! window body, the sidebar, a card, the open list of a dropdown) asks the skin to fill it with a [`Role`]. The skin paints
//! the role's veil as a plain egui rect in both looks; with a glass palette it also records a [`Plate`], so the glass layer
//! can draw real glass under the veil. With a classic palette nothing is recorded and the shape is the one the widget
//! painted before the seam existed.

use egui::{layers::ShapeIdx, Color32, Context, CornerRadius, Id, Rect, Shape, Ui};

use super::theme::{Palette, Surface};

/// What a plate is, which picks its veil (and, in the glass layer, its piece of glass).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The window body.
    Body,
    Sidebar,
    Card,
    /// A card that stands out: the preview of a pasted preset.
    Hero,
    /// The open list of a dropdown.
    Popup,
}

impl Role {
    /// The fill of this role in `pal`.
    fn veil(self, pal: &Palette) -> Color32 {
        match self {
            Role::Body => pal.veil,
            Role::Sidebar => pal.sidebar_fill,
            Role::Card => pal.card_fill,
            Role::Hero => pal.hero_fill,
            Role::Popup => pal.menu_fill,
        }
    }
}

/// One plate of the frame: where it is (in points) and what it is.
// The glass layer reads these (P4); until then only the tests do.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plate {
    pub rect: Rect,
    pub radius: CornerRadius,
    pub role: Role,
}

fn plates_id() -> Id {
    Id::unique("dbb-skin-plates")
}

/// A new frame starts: the plates of the last one are dropped.
pub fn begin(ctx: &Context) {
    ctx.data_mut(|d| d.remove_temp::<Vec<Plate>>(plates_id()));
}

/// The plates of this frame, in paint order; the collector is empty afterwards.
#[allow(dead_code)] // the glass layer takes them (P4)
pub fn take(ctx: &Context) -> Vec<Plate> {
    ctx.data_mut(|d| d.remove_temp::<Vec<Plate>>(plates_id()))
        .unwrap_or_default()
}

/// `classic` in the classic look and `glass` in the glass one.
pub fn radius(pal: &Palette, classic: u8, glass: u8) -> CornerRadius {
    CornerRadius::same(match pal.surface {
        Surface::Classic => classic,
        Surface::Glass => glass,
    })
}

/// Paints the plate of `role` at `rect` and, in the glass look, records it.
pub fn fill(ui: &Ui, pal: &Palette, rect: Rect, radius: CornerRadius, role: Role) {
    ui.painter().add(shape(ui.ctx(), pal, rect, radius, role));
}

/// Reserves the place of a plate whose rect is known only after its content is laid out (a card): the plate goes under
/// the content. Fill it with [`fill_slot`].
pub fn slot(ui: &Ui) -> ShapeIdx {
    ui.painter().add(Shape::Noop)
}

/// [`fill`] into the place [`slot`] reserved.
pub fn fill_slot(
    ui: &Ui,
    slot: ShapeIdx,
    pal: &Palette,
    rect: Rect,
    radius: CornerRadius,
    role: Role,
) {
    ui.painter()
        .set(slot, shape(ui.ctx(), pal, rect, radius, role));
}

fn shape(ctx: &Context, pal: &Palette, rect: Rect, radius: CornerRadius, role: Role) -> Shape {
    if pal.surface == Surface::Glass {
        ctx.data_mut(|d| {
            d.get_temp_mut_or_default::<Vec<Plate>>(plates_id())
                .push(Plate { rect, radius, role })
        });
    }
    Shape::rect_filled(rect, radius, role.veil(pal))
}

#[cfg(test)]
mod tests;
