use super::*;
use crate::popover::VK_ESCAPE;

/// A popover of 200 x 100 at (1000, 50) with one row control at the left and the pin button at the top right.
#[derive(Default)]
struct Probe {
    seen: Vec<Event>,
    /// What a pick (`MouseUp`, Enter) and Escape ask for.
    close_on_pick: bool,
    external_close: bool,
    /// The `shown` values `visibility` got, and what `expects_system_change` answers.
    shown: Vec<bool>,
    expects: bool,
}

const GLASS: Rect = Rect {
    left: 1000,
    top: 50,
    right: 1200,
    bottom: 150,
};
const PIN: IRect = IRect {
    x: 170,
    y: 6,
    w: 24,
    h: 24,
};

impl Content for Probe {
    fn max_levels(&self) -> usize {
        1
    }
    fn plan(&mut self) -> Vec<Plan> {
        vec![Plan {
            glass: GLASS,
            radius: 14,
            margin: 12,
        }]
    }
    fn paint(&mut self, _: usize, _: &mut GlassWindow, _: RectF, _: &Look) {}
    fn event(&mut self, event: Event) -> Reply {
        self.seen.push(event);
        let close = match event {
            Event::Key(vk) => vk == VK_ESCAPE || (self.close_on_pick && is_pick(event)),
            Event::MouseUp { .. } => self.close_on_pick,
            _ => false,
        };
        Reply {
            redraw: false,
            close,
            timer: TimerRequest::Keep,
        }
    }
    fn external_changed(&mut self) -> Reply {
        Reply {
            redraw: false,
            close: self.external_close,
            timer: TimerRequest::Keep,
        }
    }
    fn expects_system_change(&mut self, dpi: Option<u32>) -> bool {
        self.expects && dpi.is_none()
    }
    fn visibility(&mut self, shown: bool) -> TimerRequest {
        self.shown.push(shown);
        if shown {
            TimerRequest::Arm(250)
        } else {
            TimerRequest::Cancel
        }
    }
    fn closed(&mut self, _: CloseReason) {}
}

impl Pinnable for Probe {
    fn id(&self) -> &'static str {
        "probe"
    }
    fn pin_rect(&self) -> IRect {
        PIN
    }
}

fn hc() -> Hc {
    Hc {
        text: [1.0; 4],
        highlight: [0.0; 4],
        highlight_text: [0.0; 4],
        gray: [0.5; 4],
    }
}

fn popover(pinned: bool) -> Pin<Probe> {
    Pin::with_colours(Probe::default(), pinned, hc())
}

/// A screen point on the pin button, and one on the popover's row.
const ON_PIN: (i32, i32) = (1000 + 180, 50 + 16);
const ON_ROW: (i32, i32) = (1000 + 20, 50 + 60);

fn down(p: &mut Pin<Probe>, at: (i32, i32)) -> Reply {
    p.event(Event::MouseDown {
        x: at.0,
        y: at.1,
        primary: true,
    })
}

fn up(p: &mut Pin<Probe>, at: (i32, i32)) -> Reply {
    p.event(Event::MouseUp {
        x: at.0,
        y: at.1,
        primary: true,
    })
}

#[test]
fn a_click_on_the_pin_pins_and_the_host_is_asked_once() {
    let mut p = popover(false);
    assert_eq!(p.pin_id(), Some("probe"));
    assert!(down(&mut p, ON_PIN).redraw, "the pressed plate");
    assert_eq!(p.take_pin_request(), None, "a press alone does nothing");
    assert!(up(&mut p, ON_PIN).redraw);
    assert_eq!(p.take_pin_request(), Some(true));
    assert_eq!(p.take_pin_request(), None, "taken once");
    assert!(
        p.inner.seen.is_empty(),
        "the popover never sees a click on the pin: {:?}",
        p.inner.seen
    );
    // The second click unpins.
    down(&mut p, ON_PIN);
    up(&mut p, ON_PIN);
    assert_eq!(p.take_pin_request(), Some(false));
}

#[test]
fn a_press_on_the_pin_released_elsewhere_or_with_another_button_does_not_pin() {
    let mut p = popover(false);
    down(&mut p, ON_PIN);
    let r = up(&mut p, ON_ROW);
    assert!(r.redraw && !r.close, "the pressed plate goes");
    assert_eq!(p.take_pin_request(), None);
    assert!(!p.pressed);
    assert!(p.inner.seen.is_empty(), "the release was the button's too");
    p.event(Event::MouseDown {
        x: ON_PIN.0,
        y: ON_PIN.1,
        primary: false,
    });
    assert!(!p.pressed, "only the primary button presses it");
    up(&mut p, ON_PIN);
    assert_eq!(p.take_pin_request(), None);
    // A press that never gets its release (the capture went) lets go.
    down(&mut p, ON_PIN);
    assert!(p.event(Event::CaptureLost).redraw);
    assert!(!p.pressed);
}

#[test]
fn the_p_key_pins_and_unpins_and_the_popover_does_not_see_it() {
    let mut p = popover(false);
    assert!(p.event(Event::Char('p')).redraw);
    assert_eq!(p.take_pin_request(), Some(true));
    p.event(Event::Char('P'));
    assert_eq!(p.take_pin_request(), Some(false));
    p.event(Event::Char('t'));
    assert_eq!(p.take_pin_request(), None);
    assert_eq!(p.inner.seen, vec![Event::Char('t')]);
}

#[test]
fn a_popover_opened_pinned_asks_for_nothing_until_the_user_acts() {
    let mut p = popover(true);
    assert_eq!(p.take_pin_request(), None);
    p.event(Event::Char('p'));
    assert_eq!(p.take_pin_request(), Some(false), "the first P lets go");
}

#[test]
fn the_pointer_over_the_pin_lights_it_and_every_move_still_reaches_the_popover() {
    let mut p = popover(false);
    assert!(
        p.event(Event::MouseMove {
            x: ON_PIN.0,
            y: ON_PIN.1
        })
        .redraw
    );
    assert!(p.hover);
    assert!(
        !p.event(Event::MouseMove {
            x: ON_PIN.0 + 1,
            y: ON_PIN.1
        })
        .redraw,
        "still on it: nothing changed"
    );
    assert!(
        p.event(Event::MouseMove {
            x: ON_ROW.0,
            y: ON_ROW.1
        })
        .redraw
    );
    assert!(!p.hover);
    // The host sends a move far away when the pointer leaves a pinned popover.
    p.event(Event::MouseMove {
        x: ON_PIN.0,
        y: ON_PIN.1,
    });
    assert!(
        p.event(Event::MouseMove {
            x: -100_000,
            y: -100_000
        })
        .redraw
    );
    assert!(!p.hover);
    assert_eq!(p.inner.seen.len(), 5);
}

#[test]
fn the_pin_sits_apart_from_the_row_so_a_click_on_the_row_is_the_popovers() {
    let mut p = popover(false);
    down(&mut p, ON_ROW);
    up(&mut p, ON_ROW);
    assert_eq!(p.take_pin_request(), None);
    assert_eq!(p.inner.seen.len(), 2);
}

#[test]
fn a_pick_closes_an_open_popover_and_leaves_a_pinned_one_open() {
    let mut open = popover(false);
    open.inner.close_on_pick = true;
    assert!(up(&mut open, ON_ROW).close);
    let mut pinned = popover(true);
    pinned.inner.close_on_pick = true;
    let r = up(&mut pinned, ON_ROW);
    assert!(!r.close && r.redraw, "a pinned popover stays");
    assert!(!pinned.event(Event::Key(VK_RETURN)).close);
    assert!(!pinned.event(Event::Key(VK_SPACE)).close);
}

#[test]
fn escape_still_closes_a_pinned_popover() {
    let mut pinned = popover(true);
    assert!(pinned.event(Event::Key(VK_ESCAPE)).close);
}

#[test]
fn visibility_and_the_expected_system_change_reach_the_popover() {
    let mut p = popover(true);
    assert_eq!(p.visibility(false), TimerRequest::Cancel);
    assert_eq!(p.visibility(true), TimerRequest::Arm(250));
    assert_eq!(p.inner.shown, [false, true]);
    assert!(!p.expects_system_change(None));
    p.inner.expects = true;
    assert!(p.expects_system_change(None));
    assert!(
        !p.expects_system_change(Some(144)),
        "the argument is passed on"
    );
}

#[test]
fn a_close_the_popover_asks_for_itself_closes_a_pinned_one_too() {
    let mut pinned = popover(true);
    pinned.inner.external_close = true;
    assert!(pinned.external_changed().close, "its device is gone");
}
