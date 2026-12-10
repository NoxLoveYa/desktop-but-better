use std::cell::Cell;
use std::rc::Rc;

use dbb_win::frame_clock::Frame as ClockFrame;
use windows::Win32::Foundation::LPARAM;

use super::*;
use crate::anim::ClockControl;
use crate::top_bar::bars::tray_anim::{fresh_frame, BarMotion, Tick};
use crate::top_bar::tray_motion::{Elem, Layout, Slot, LIST_DURATION, TOGGLE_DURATION};
use crate::top_bar::tray_row::TrayRow;

const MS: i64 = 10_000;
const FRAME: i64 = 166_667;

/// A clock that only counts how often it was switched on and what holds it now.
#[derive(Clone, Default)]
struct Clock(Rc<Counts>);

#[derive(Default)]
struct Counts {
    holds: Cell<i32>,
    starts: Cell<u32>,
}

impl ClockControl for Clock {
    fn acquire(&self) {
        if self.0.holds.get() == 0 {
            self.0.starts.set(self.0.starts.get() + 1);
        }
        self.0.holds.set(self.0.holds.get() + 1);
    }
    fn release(&self) {
        self.0.holds.set(self.0.holds.get() - 1);
        assert!(self.0.holds.get() >= 0, "release without acquire");
    }
    fn ack(&self, _: LPARAM) -> bool {
        true
    }
}

fn icon(n: u32, cx: f32) -> Slot {
    Slot {
        elem: Elem::Icon(IconKey::Id {
            hwnd: 0x100 + n as isize,
            uid: n,
        }),
        cx,
        cy: 18.0,
        side: 18.0,
    }
}

/// An open row of `n` icons next to a chevron at x = 400.
fn row(n: u32) -> Option<Layout> {
    Some(Layout {
        open: true,
        origin: 400.0,
        pad: 7.0,
        base: 385.0,
        slots: (0..n)
            .map(|i| icon(i + 1, 360.0 - (n - 1 - i) as f32 * 32.0))
            .collect(),
    })
}

fn shut() -> Option<Layout> {
    Some(Layout {
        open: false,
        origin: 400.0,
        pad: 7.0,
        base: 385.0,
        slots: Vec::new(),
    })
}

/// A bar's motion with the clock `clock`, motion on, showing `layout`.
fn bar(clock: &Clock, layout: Option<Layout>) -> BarMotion<Clock> {
    let mut m = BarMotion::default();
    m.attach(clock.clone(), true);
    m.retarget(layout, true);
    m
}

/// Frames from `t0` until the run is over; returns the number of frames that moved it and the time of the last.
fn run_out(m: &mut BarMotion<Clock>, t0: i64) -> (u32, i64) {
    let (mut frames, mut now) = (0, t0);
    loop {
        match m.tick(now) {
            Tick::Moving => frames += 1,
            Tick::Done => return (frames, now),
            Tick::Idle => panic!("no run"),
        }
        now += FRAME;
        assert!(frames < 100, "the run never ends");
    }
}

#[test]
fn nothing_asks_for_frames_at_rest() {
    let clock = Clock::default();
    let mut m = bar(&clock, row(2));
    // The first layout, the same layout again and a layout that only moved what is there: no run, no clock.
    m.retarget(row(2), true);
    let mut shifted = row(2).unwrap();
    shifted.slots[0].cx -= 7.0;
    m.retarget(Some(shifted), true);
    assert!(!m.running() && !m.is_animating() && m.drawn().is_none());
    assert_eq!((clock.0.starts.get(), clock.0.holds.get()), (0, 0));
    assert_eq!(m.tick(0), Tick::Idle);
    assert_eq!(m.tick(FRAME), Tick::Idle);
}

/// A clock that says whether the frame is the latest and counts the acknowledgements.
struct Acks {
    fresh: bool,
    acks: Cell<u32>,
}

impl ClockControl for Acks {
    fn acquire(&self) {}
    fn release(&self) {}
    fn ack(&self, _: LPARAM) -> bool {
        self.acks.set(self.acks.get() + 1);
        self.fresh
    }
}

#[test]
fn a_frame_is_acknowledged_once_and_comes_back_only_when_it_is_the_latest() {
    let frame = ClockFrame {
        target: 12_345,
        period: FRAME,
        from_timeout: false,
    };
    let (wp, lp) = frame.to_message_generation(7);
    let clock = Acks {
        fresh: true,
        acks: Cell::new(0),
    };
    let got = fresh_frame(&clock, wp.0, lp.0).expect("the latest frame");
    assert_eq!(
        (got.target, got.period, got.from_timeout),
        (12_345, FRAME, false)
    );
    assert_eq!(clock.acks.get(), 1, "one acknowledgement");
    let stale = Acks {
        fresh: false,
        acks: Cell::new(0),
    };
    assert!(fresh_frame(&stale, wp.0, lp.0).is_none(), "an older frame");
    assert_eq!(stale.acks.get(), 1);
}

#[test]
fn a_run_holds_the_clock_exactly_while_it_moves_and_lasts_its_duration() {
    let clock = Clock::default();
    let mut m = bar(&clock, row(2));
    m.retarget(row(3), true);
    assert!(m.running() && m.is_animating());
    assert_eq!((clock.0.starts.get(), clock.0.holds.get()), (1, 1));
    // The run starts at the first frame; it is over at the first frame 180 ms later, and the clock is given back.
    assert_eq!(m.tick(0), Tick::Moving);
    assert_eq!(
        m.tick(LIST_DURATION.as_millis() as i64 * MS - 1),
        Tick::Moving
    );
    assert_eq!(clock.0.holds.get(), 1);
    assert_eq!(m.tick(LIST_DURATION.as_millis() as i64 * MS), Tick::Done);
    assert_eq!(clock.0.holds.get(), 0, "parked");
    assert!(!m.running() && m.drawn().is_none());
    assert_eq!(
        m.tick(LIST_DURATION.as_millis() as i64 * MS + FRAME),
        Tick::Idle
    );
    assert_eq!(clock.0.starts.get(), 1, "one switch-on for the run");
    // Showing and hiding the row takes the toggle's time, a little longer.
    m.retarget(shut(), true);
    assert_eq!(m.tick(0), Tick::Moving);
    assert_eq!(
        m.tick(TOGGLE_DURATION.as_millis() as i64 * MS - 1),
        Tick::Moving
    );
    assert_eq!(m.tick(TOGGLE_DURATION.as_millis() as i64 * MS), Tick::Done);
    assert_eq!(clock.0.holds.get(), 0);
}

#[test]
fn motion_speed_scales_the_runs_that_start_after_it() {
    let clock = Clock::default();
    let mut m = bar(&clock, row(2));
    // A run that is on keeps its 180 ms ...
    m.retarget(row(3), true);
    m.set_speed(2.0);
    assert_eq!(m.tick(0), Tick::Moving);
    assert_eq!(m.tick(89 * MS), Tick::Moving);
    assert_eq!(m.tick(100 * MS), Tick::Moving, "not shortened");
    assert_eq!(m.tick(180 * MS), Tick::Done);
    // ... the next one lasts half: the list's 180 ms at speed 2 is 90 ms, the toggle's 200 ms is 100 ms.
    m.retarget(row(2), true);
    assert_eq!(m.tick(0), Tick::Moving);
    assert_eq!(m.tick(89 * MS), Tick::Moving);
    assert_eq!(m.tick(90 * MS), Tick::Done);
    m.retarget(shut(), true);
    assert_eq!(m.tick(0), Tick::Moving);
    assert_eq!(m.tick(99 * MS), Tick::Moving);
    assert_eq!(m.tick(100 * MS), Tick::Done);
    // Slow: the toggle's 200 ms takes 400.
    m.set_speed(0.5);
    m.retarget(row(2), true);
    assert_eq!(m.tick(0), Tick::Moving);
    assert_eq!(m.tick(399 * MS), Tick::Moving);
    assert_eq!(m.tick(400 * MS), Tick::Done);
}

#[test]
fn frames_move_a_run_on_at_the_pace_of_the_clock() {
    let clock = Clock::default();
    let mut m = bar(&clock, row(2));
    m.retarget(row(3), true);
    let key3 = Elem::Icon(IconKey::Id {
        hwnd: 0x103,
        uid: 3,
    });
    let mut last = -1.0;
    let mut now = 0;
    while m.tick(now) == Tick::Moving {
        let alpha = m
            .drawn()
            .unwrap()
            .items
            .iter()
            .find(|s| s.elem == key3)
            .unwrap()
            .pose
            .alpha;
        assert!(alpha >= last, "the icon only gets clearer");
        last = alpha;
        now += FRAME;
    }
    assert!(last > 0.9, "and ends clear");
    // 180 ms at about 60 frames a second.
    assert!(
        (10..=12).contains(&((now / FRAME) as u32)),
        "{} frames",
        now / FRAME
    );
}

#[test]
fn a_run_that_ends_on_a_tick_that_is_not_due_still_presents() {
    // `on_tray_frame` without the windows: tick the motion, then ask the bar's limit. 180 ms is 11 ticks of 60 Hz; at a
    // quarter the frames are due at 0, 4, 8, 12: the run ends at tick 11 and still draws (the clock parks with it).
    let clock = Clock::default();
    let mut m = bar(&clock, row(2));
    m.retarget(row(3), true);
    let mut limit = crate::anim::FrameLimit::default();
    limit.set(0.25, 60);
    let (mut now, mut presented) = (0, Vec::new());
    loop {
        let tick = m.tick(now);
        assert_ne!(tick, Tick::Idle, "no run");
        let draws = limit.should_draw(now, FRAME, tick == Tick::Moving);
        if draws {
            presented.push(now / FRAME);
        }
        if tick == Tick::Done {
            assert!(draws, "the ending tick presents");
            break;
        }
        now += FRAME;
        assert!(now < 100 * FRAME, "the run never ends");
    }
    assert_eq!(presented, [0, 4, 8, 11]);
    assert_eq!(clock.0.holds.get(), 0, "parked");
}

#[test]
fn each_bar_runs_on_its_own() {
    let clock = Clock::default();
    let (mut one, mut two) = (bar(&clock, row(2)), bar(&clock, row(2)));
    one.retarget(row(3), true);
    assert!(one.running() && !two.running());
    assert_eq!(two.tick(0), Tick::Idle, "the other bar is not drawn");
    assert_eq!(clock.0.holds.get(), 1);
    // The other monitor's change is its own run; the clock is held once per run and given back by the last.
    two.retarget(shut(), true);
    assert_eq!((clock.0.holds.get(), clock.0.starts.get()), (2, 1));
    assert!(run_out(&mut one, 0).0 > 0);
    assert!(two.running(), "one bar's end does not end the other's run");
    assert_eq!(clock.0.holds.get(), 1);
    run_out(&mut two, 0);
    assert_eq!(clock.0.holds.get(), 0);
}

#[test]
fn with_windows_animations_off_every_change_is_instant_and_the_clock_never_starts() {
    let clock = Clock::default();
    let mut m = BarMotion::default();
    m.attach(clock.clone(), false);
    m.retarget(row(2), false);
    for to in [row(3), shut(), row(1)] {
        m.retarget(to, true);
        assert!(!m.running() && m.drawn().is_none());
    }
    assert_eq!((clock.0.starts.get(), clock.0.holds.get()), (0, 0));
    // The setting turns on: the next change moves.
    assert!(!m.set_enabled(true));
    m.retarget(row(2), true);
    assert!(m.running());
    // And off again mid-run: the run ends where it was going and the clock is parked.
    assert!(
        m.set_enabled(false),
        "something ended: the bar is drawn again"
    );
    assert!(!m.running() && m.drawn().is_none());
    assert_eq!(clock.0.holds.get(), 0);
}

#[test]
fn a_bar_of_another_size_or_scale_is_laid_out_at_once() {
    let clock = Clock::default();
    let mut m = bar(&clock, row(2));
    m.retarget(row(3), false);
    assert!(!m.running());
    assert_eq!(clock.0.starts.get(), 0);
}

#[test]
fn a_bar_without_a_clock_changes_without_motion() {
    // No animator at all (the clock could not be made, or the bar was never laid out with one).
    let mut m = BarMotion::<Clock>::default();
    m.retarget(row(2), true);
    m.retarget(row(3), true);
    assert!(!m.running());
    assert_eq!(m.tick(0), Tick::Idle);
}

struct Fake;

impl Measure for Fake {
    fn image(&self, text: &str, _: dbb_win::text::TextStyle) -> Option<[i32; 2]> {
        Some([text.chars().count() as i32 * 7 + 4, 16])
    }
}

/// The frame of a bar of 900 px with an open row of `n` icons, and the layout the motion takes from it.
fn frame_of(n: u32) -> (Frame, Option<crate::top_bar::tray_motion::Layout>) {
    let icons: Vec<IconView> = (1..=n)
        .map(|i| IconView {
            key: IconKey::Id {
                hwnd: 0x100 + i as isize,
                uid: i,
            },
            hwnd: 0x100 + i as isize,
            uid: i,
            version: 4,
            callback_msg: 0,
            tip: String::new(),
            show_tip: false,
            image: None,
            pid: 0,
        })
        .collect();
    let frame = crate::top_bar::compose::compose(
        &Inputs {
            window_w: 900,
            strip_h: 37,
            dpi: 96,
            name: None,
            title: None,
            clock: "12:00".into(),
            bell: true,
            volume: None,
            display: false,
            microphone: None,
            network: None,
            bluetooth: None,
            keyboard: None,
            stats: None,
            battery: None,
            tray: Some(TrayRow {
                expanded: true,
                icons: n as usize,
            }),
            media: None,
        },
        &Fake,
    );
    let layout = crate::top_bar::tray_motion::layout_of(&frame, &icons);
    (frame, layout)
}

#[test]
fn nothing_is_clicked_or_hovered_on_an_icon_mid_slide_but_the_chevron_stays_live() {
    let mut st = BarState::new(true);
    st.motion.attach(TrayClock::dark(), true);
    let (two, layout) = frame_of(2);
    st.motion.retarget(layout, true);
    let centre = |r: Rect| ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    let (icon, chevron) = (
        centre(two.area(Item::TrayIcon(0)).unwrap()),
        centre(two.area(Item::Tray).unwrap()),
    );
    st.frame = Some(two);
    // At rest the icon takes the pointer.
    assert_eq!(st.item_at(icon.0, icon.1), Some(Item::TrayIcon(0)));
    // An icon comes: while the row moves its slots are out of reach, the chevron is not.
    let (three, layout) = frame_of(3);
    st.motion.retarget(layout, true);
    st.frame = Some(three);
    assert!(st.motion.running());
    for n in 0..3 {
        let at = centre(st.frame.as_ref().unwrap().area(Item::TrayIcon(n)).unwrap());
        assert_eq!(st.item_at(at.0, at.1), None, "icon {n}");
    }
    assert_eq!(st.item_at(chevron.0, chevron.1), Some(Item::Tray));
    // The run is over (here: motion switched off): the icons answer again.
    assert!(st.motion.set_enabled(false));
    let at = centre(st.frame.as_ref().unwrap().area(Item::TrayIcon(1)).unwrap());
    assert_eq!(st.item_at(at.0, at.1), Some(Item::TrayIcon(1)));
}
