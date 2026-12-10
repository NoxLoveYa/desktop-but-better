//! The keyboard popover (`docs/status-items-extra.md` 4.9). A stub of package X1: a title row and the pin button; K2 replaces
//! this file with the list of input methods and the pick.
//!
//! What stays when K2 replaces it: [`Keyboard::new`] (the signature `popover::make` calls), the pin id `keyboard`, and the
//! read of the list when the popover opens (`dbb_win::keyboard::refresh`: the worker publishes it only when it differs, and
//! `WM_APP_KEYBOARD` then reaches `external_changed`).

use dbb_glass::RectF;
use dbb_win::backdrop::Rect;

use super::{
    measure, pin::Pinnable, pin_box, plan as plan_of, put_text, IRect, Measurer, VK_ESCAPE,
};
use crate::glass_window::{GlassWindow, Look};
use crate::menu::style::{self, px, Hc};
use crate::popup::{place, Anchor, CloseReason, Content, Event, Plan, Reply, TimerRequest};

const TITLE: &str = "Keyboard";
/// The width at 100 % scale [U: taste]; the glass, its radius, its film and the row height are the menus'.
const WIDTH: i32 = 260;
const TEXT_TITLE: usize = 0;

pub struct Keyboard {
    glass: Rect,
    dpi: u32,
    hc: Hc,
    /// The title row, in glass pixels.
    row: IRect,
    measure: Measurer,
}

impl Keyboard {
    /// The popover under `anchor` on the monitor with work area `work`.
    pub fn new(anchor: Anchor, work: Rect, dpi: u32) -> Self {
        let pad = px(style::PAD, dpi);
        let (w, row_h) = (px(WIDTH, dpi), px(style::ROW_H, dpi));
        let glass = place::place(
            anchor,
            (w, 2 * pad + row_h),
            work,
            px(style::ANCHOR_GAP, dpi),
        );
        Self {
            glass,
            dpi,
            hc: style::system_hc(),
            row: IRect {
                x: pad,
                y: pad,
                w: w - 2 * pad,
                h: row_h,
            },
            measure,
        }
    }
}

impl Content for Keyboard {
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
        let pal = style::palette(look, &self.hc);
        win.set_glass(0, glass, px(style::RADIUS, self.dpi) as f32);
        let label = style::styles(self.dpi).label;
        let text_h = (self.measure)("0", &label).1;
        let inset = px(style::ROW_PAD_X, self.dpi) as f32;
        let origin = [
            glass.x + self.row.x as f32 + inset,
            glass.y + self.row.y as f32 + (self.row.h - text_h) as f32 / 2.0,
        ];
        put_text(win, TEXT_TITLE, TITLE, label, origin, pal.text);
    }

    fn event(&mut self, event: Event) -> Reply {
        match event {
            Event::Key(VK_ESCAPE) => Reply {
                redraw: false,
                close: true,
                timer: TimerRequest::Keep,
            },
            _ => Reply::IDLE,
        }
    }

    fn opened(&mut self) -> TimerRequest {
        // The list may have changed since the worker read it (a layout added in Settings): read it again.
        dbb_win::keyboard::refresh();
        TimerRequest::Keep
    }

    fn closed(&mut self, _: CloseReason) {}
}

impl Pinnable for Keyboard {
    fn id(&self) -> &'static str {
        "keyboard"
    }

    fn pin_rect(&self) -> IRect {
        pin_box(self.row, self.dpi)
    }
}
