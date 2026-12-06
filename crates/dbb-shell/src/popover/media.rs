//! The media popover (docs/media-player.md 6). **Stub** (package P4): the title of what is shown and the pin button, so
//! the request, the id `media` and `--pin-popover media` work. Package P6 replaces this file with the real layout.

use dbb_glass::RectF;
use dbb_win::{backdrop::Rect, text::TextStyle};

use super::{
    measure, pin::Pinnable, pin_box, pin_room, plan as plan_of, put_text, IRect, VK_ESCAPE,
};
use crate::glass_window::{GlassWindow, Look};
use crate::menu::style::{self, px, Hc};
use crate::popup::{place, Anchor, CloseReason, Content, Event, Plan, Reply, TimerRequest};

/// The glass's width and the title row's height at 100 % scale [U: P6 replaces them].
const WIDTH: i32 = 300;
const TITLE_H: i32 = 34;

const TEXT_TITLE: usize = 0;

pub struct Media {
    title: String,
    glass: Rect,
    pin: IRect,
    dpi: u32,
    hc: Hc,
}

/// What the popover shows of the shown session: its title, else the app's name.
fn title_now() -> Option<String> {
    let view = crate::media::view()?;
    let name = crate::media::source_of(&view.session.aumid).name;
    Some(view.display_title(&name).to_string())
}

impl Media {
    /// The popover under `anchor` on the monitor with work area `work`.
    pub fn new(anchor: Anchor, work: Rect, dpi: u32) -> Self {
        let pad = px(style::PAD, dpi);
        let (w, h) = (px(WIDTH, dpi), 2 * pad + px(TITLE_H, dpi));
        let row = IRect {
            x: pad,
            y: pad,
            w: w - 2 * pad,
            h: px(TITLE_H, dpi),
        };
        Self {
            title: title_now().unwrap_or_default(),
            glass: place::place(anchor, (w, h), work, px(style::ANCHOR_GAP, dpi)),
            pin: pin_box(row, dpi),
            dpi,
            hc: style::system_hc(),
        }
    }

    fn text_style(&self) -> TextStyle {
        TextStyle::semibold(px((style::LABEL_PX + 2) as i32, self.dpi).max(1) as u32)
    }
}

impl Content for Media {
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
        let dpi = self.dpi;
        let pal = style::palette(look, &self.hc);
        win.set_glass(0, glass, px(style::RADIUS, dpi) as f32);
        let pad = px(style::PAD, dpi) as f32;
        let inset = px(style::ROW_PAD_X, dpi) as f32;
        let room =
            (self.glass.width() - 2 * px(style::PAD, dpi) - pin_room(self.dpi) - 2 * inset as i32)
                .max(1) as u32;
        let style = self.text_style().with_max_width(room);
        let h = measure("0", &style).1;
        let origin = [
            glass.x + pad + inset,
            glass.y + pad + (px(TITLE_H, dpi) - h) as f32 / 2.0,
        ];
        put_text(win, TEXT_TITLE, &self.title, style, origin, pal.text);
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

    /// The media state changed: the title follows; the popover closes when nothing is shown any more.
    fn external_changed(&mut self) -> Reply {
        let Some(title) = title_now() else {
            return Reply {
                redraw: false,
                close: true,
                timer: TimerRequest::Keep,
            };
        };
        let changed = title != self.title;
        self.title = title;
        Reply {
            redraw: changed,
            close: false,
            timer: TimerRequest::Keep,
        }
    }

    fn closed(&mut self, _: CloseReason) {}
}

impl Pinnable for Media {
    fn id(&self) -> &'static str {
        "media"
    }

    fn pin_rect(&self) -> IRect {
        self.pin
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work() -> Rect {
        Rect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        }
    }

    #[test]
    fn the_stub_has_one_window_with_the_pin_button_inside() {
        let anchor = Anchor::Point { x: 1000, y: 40 };
        let mut m = Media::new(anchor, work(), 96);
        let plans = m.plan();
        assert_eq!(plans.len(), 1);
        let glass = plans[0].glass;
        assert!(glass.width() > 0 && glass.height() > 0);
        assert!(m.pin.x + m.pin.w <= glass.width() && m.pin.y + m.pin.h <= glass.height());
        assert_eq!(Pinnable::id(&m), "media");
    }

    #[test]
    fn escape_closes_and_nothing_shown_closes_on_a_change() {
        let mut m = Media::new(Anchor::Point { x: 1000, y: 40 }, work(), 96);
        assert!(m.event(Event::Key(VK_ESCAPE)).close);
        assert!(!m.event(Event::Key(0x41)).close);
        // No media state exists in a test: there is nothing to show.
        assert!(m.external_changed().close);
    }
}
