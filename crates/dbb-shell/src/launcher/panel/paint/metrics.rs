//! Sizes the painter adds to the layout's (`dbb_launcher::layout` has the boxes; these are what goes inside them),
//! in design pixels at 100 % DPI (`docs/start-launcher.md` 8.1).

/// `design` px at `dpi` (96 = 100 %), to the nearest pixel.
pub(in crate::launcher::panel) fn px(design: i32, dpi: u32) -> i32 {
    dbb_launcher::layout::scale(design, dpi)
}

/// Corner radius of a plate (a row, a tile, a footer item).
pub(super) const ROW_RADIUS: i32 = 10;
/// Space between a row's edge and its content.
pub(in crate::launcher::panel) const ROW_PAD: i32 = 12;
/// Space between a row's icon and its text.
pub(super) const ICON_GAP: i32 = 12;
pub(super) const TOP_ICON: i32 = 32;
pub(super) const ROW_ICON: i32 = 24;
pub(super) const TILE_ICON: i32 = 32;
pub(super) const MAGNIFIER: i32 = 20;
pub(super) const FOOTER_GLYPH: i32 = 18;
pub(super) const DISC: i32 = 28;
pub(super) const DOT: i32 = 8;

pub(in crate::launcher::panel) const QUERY_PX: u32 = 20;
pub(super) const TOP_NAME_PX: u32 = 15;
pub(in crate::launcher::panel) const TITLE_PX: u32 = 14;
pub(super) const SECOND_PX: u32 = 12;
pub(super) const HEADER_PX: u32 = 12;
pub(super) const TILE_NAME_PX: u32 = 12;
pub(super) const FOOTER_NAME_PX: u32 = 13;
pub(super) const INITIALS_PX: u32 = 12;
