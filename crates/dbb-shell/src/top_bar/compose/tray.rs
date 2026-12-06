//! The tray row of the right group: the chevron, the icons that fit and the "more" item.

use super::super::tray_row::{self, TrayRow};
use super::fit::Cursor;
use super::{Area, Geo, Inputs, Item, TRAY_ICON_PX, TRAY_PX};
use crate::bar::Rect;

/// What the tray row adds to the frame.
pub(super) struct TrayItems {
    /// The chevron's box.
    pub(super) chevron: Option<Rect>,
    pub(super) icons: Vec<Rect>,
    pub(super) more: Option<Rect>,
    /// The row is expanded (the chevron points right).
    pub(super) open: bool,
}

/// Places the tray row after the status items. The chevron is its innermost item and stays where it is whether the row is
/// collapsed or expanded (the pointer is on it when it is clicked); the icons grow to its left, in order, then "more" when
/// they did not all fit, next to the chevron (docs/visual-design.md 4). The row takes what the group has left; with a clock
/// that is room between the clock and the speaker, so the left text is not touched; without one the text is cut by what the
/// row took.
pub(super) fn items(i: &Inputs, g: &Geo, cur: &mut Cursor, areas: &mut Vec<Area>) -> TrayItems {
    let pad = g.pad;
    let (tray_px, tray_icon_px) = (g.s(TRAY_PX), g.s(TRAY_ICON_PX));
    let (chevron_w, icon_w) = (tray_px + 2 * pad, tray_icon_px + 2 * pad);
    let (mut tray, mut tray_icons, mut tray_more) = (None, Vec::new(), None);
    let tray_open = i.tray.is_some_and(|t| t.expanded);
    if let Some(TrayRow { expanded, icons }) = i.tray {
        let fit = tray_row::fit(cur.room(), chevron_w, icon_w, chevron_w, icons, expanded);
        if let Some(chevron_left) = fit.and_then(|_| cur.take(chevron_w)) {
            let f = fit.unwrap_or(tray_row::Fit {
                shown: 0,
                more: false,
            });
            areas.push(Area {
                item: Item::Tray,
                rect: g.plate(chevron_left, chevron_left + chevron_w),
            });
            tray = Some(g.glyph_box(chevron_left + pad, tray_px));
            // `fit` counted the room of all three: these takes succeed.
            let more_left = f.more.then(|| cur.take(chevron_w)).flatten();
            if let Some(at) = more_left {
                areas.push(Area {
                    item: Item::TrayMore,
                    rect: g.plate(at, at + chevron_w),
                });
                tray_more = Some(g.glyph_box(at + pad, tray_px));
            }
            if let Some(first) = (f.shown > 0)
                .then(|| cur.take(f.shown as i32 * icon_w))
                .flatten()
            {
                for n in 0..f.shown {
                    let at = first + n as i32 * icon_w;
                    areas.push(Area {
                        item: Item::TrayIcon(n as u16),
                        rect: g.plate(at, at + icon_w),
                    });
                    tray_icons.push(g.glyph_box(at + pad, tray_icon_px));
                }
            }
        }
    }
    TrayItems {
        chevron: tray,
        icons: tray_icons,
        more: tray_more,
        open: tray_open,
    }
}
