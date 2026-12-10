//! The stats popover (`docs/status-items-extra.md` 6.5). A stub of package X1: a title row and the pin button; T3 replaces
//! this file with the sections and their graphs.
//!
//! What stays when T3 replaces it: [`Stats::new`] (the signature `popover::make` calls), the pin id `stats`, and the calls to
//! `crate::stats::set_popover` in `opened`, `visibility` and `closed`: the sampling gate reads every second, and every
//! value, only while the popover is on the screen.

use dbb_glass::RectF;
use dbb_win::backdrop::Rect;

use super::{
    measure, pin::Pinnable, pin_box, plan as plan_of, put_text, IRect, Measurer, VK_ESCAPE,
};
use crate::glass_window::{GlassWindow, Look};
use crate::menu::style::{self, px, Hc};
use crate::popup::{place, Anchor, CloseReason, Content, Event, Plan, Reply, TimerRequest};

const TITLE: &str = "System";
/// The width at 100 % scale [U: taste]; the glass, its radius, its film and the row height are the menus'.
const WIDTH: i32 = 300;
const TEXT_TITLE: usize = 0;

pub struct Stats {
    glass: Rect,
    dpi: u32,
    hc: Hc,
    /// The title row, in glass pixels.
    row: IRect,
    measure: Measurer,
}

impl Stats {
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

impl Content for Stats {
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
        crate::stats::set_popover(true);
        TimerRequest::Keep
    }

    /// A pinned popover went off the screen behind a fullscreen app, or came back: nobody looks at it while it is gone.
    fn visibility(&mut self, shown: bool) -> TimerRequest {
        crate::stats::set_popover(shown);
        TimerRequest::Keep
    }

    fn closed(&mut self, _: CloseReason) {
        crate::stats::set_popover(false);
    }
}

impl Pinnable for Stats {
    fn id(&self) -> &'static str {
        "stats"
    }

    fn pin_rect(&self) -> IRect {
        pin_box(self.row, self.dpi)
    }
}
