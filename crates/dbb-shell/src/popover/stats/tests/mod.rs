use std::cell::{Cell, RefCell};

use dbb_win::stats::{Costs, Support};
use dbb_win::text::TextStyle;

use super::*;

thread_local! {
    static HISTORY: RefCell<Vec<Sample>> = const { RefCell::new(Vec::new()) };
    static INFO: RefCell<Info> = RefCell::new(Info::default());
    static RUNNING: Cell<bool> = const { Cell::new(true) };
    static LOG: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    static BASE: Instant = Instant::now();
}

/// A sample `ago_ms` before the test's "now" with every value present.
fn sample(ago_ms: u64, cpu: f32) -> Sample {
    Sample {
        at: now() - Duration::from_millis(ago_ms),
        cpu: Some(cpu),
        ram_used: Some(8 << 30),
        ram_total: Some(32 << 30),
        gpu: Some(40.0),
        gpu_temp_c: Some(62.0),
        net_down: Some(1_258_291),
        net_up: Some(80 * 1024),
        costs: Costs::default(),
    }
}

fn gpu_info(load: Support, temp: Support) -> Info {
    Info {
        available: true,
        gpu_name: "NVIDIA GeForce RTX 5080".into(),
        gpu_load: load,
        gpu_temp: temp,
        ..Info::default()
    }
}

/// An injected system: a worker that runs, a GPU that gives both values, and `history` (newest first).
fn system(history: Vec<Sample>) {
    HISTORY.with(|h| *h.borrow_mut() = history);
    INFO.with(|i| *i.borrow_mut() = gpu_info(Support::Yes, Support::Yes));
    RUNNING.with(|r| r.set(true));
    LOG.with(|l| l.borrow_mut().clear());
}

fn history() -> Vec<Sample> {
    HISTORY.with(|h| h.borrow().clone())
}

fn info() -> Info {
    INFO.with(|i| i.borrow().clone())
}

fn now() -> Instant {
    BASE.with(|b| *b)
}

fn interval() -> Duration {
    Duration::from_secs(2)
}

fn fahrenheit() -> bool {
    false
}

fn running() -> bool {
    RUNNING.with(Cell::get)
}

fn open_task_manager() {
    LOG.with(|l| l.borrow_mut().push("taskmgr"));
}

fn calls() -> Vec<&'static str> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

/// Half an em per character: no GDI (measuring on parallel test threads is not stable).
fn fixed_measure(s: &str, style: &TextStyle) -> (i32, i32) {
    (
        s.chars().count() as i32 * style.px as i32 / 2 + 4,
        style.px as i32 + 5,
    )
}

fn work() -> Rect {
    Rect {
        left: 0,
        top: 37,
        right: 1920,
        bottom: 1080 - 85,
    }
}

fn hooks() -> Hooks {
    Hooks {
        history,
        info,
        now,
        interval,
        fahrenheit,
        running,
        open_task_manager,
    }
}

fn popover_at(dpi: u32) -> Stats {
    let anchor = Anchor::Below(Rect {
        left: 1640,
        top: 5,
        right: 1700,
        bottom: 32,
    });
    Stats::with(anchor, work(), dpi, hooks(), fixed_measure)
}

fn popover(history: Vec<Sample>) -> Stats {
    system(history);
    popover_at(96)
}

fn screen(v: &Stats, r: IRect) -> (i32, i32) {
    let [x, y] = r.centre();
    (v.glass.left + x as i32, v.glass.top + y as i32)
}

fn click(v: &mut Stats, r: IRect) -> Reply {
    let (x, y) = screen(v, r);
    v.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    v.event(Event::MouseUp {
        x,
        y,
        primary: true,
    })
}

fn key(v: &mut Stats, vk: u32) -> Reply {
    v.event(Event::Key(vk))
}

fn sections(v: &Stats) -> Vec<Section> {
    v.rows.iter().map(|r| r.section).collect()
}

mod graph;
mod layout;

#[test]
fn it_opens_under_its_anchor_with_a_block_per_value() {
    let mut v = popover(vec![sample(300, 12.0)]);
    assert_eq!(v.max_levels(), 1);
    let plans = v.plan();
    assert_eq!((plans.len(), plans[0].glass), (1, v.glass));
    assert_eq!(
        (v.glass.width(), v.glass.height()),
        (v.layout.w, v.layout.h)
    );
    assert!(
        v.glass.right <= work().right,
        "pulled in from the right edge"
    );
    assert_eq!(v.glass.top, 32 + style::ANCHOR_GAP);
    assert_eq!(
        sections(&v),
        [
            Section::Cpu,
            Section::Memory,
            Section::Gpu,
            Section::Temperature,
            Section::Network
        ]
    );
    assert_eq!(v.rows[0].value, "12 %");
    assert_eq!(v.rows[2].sub, "NVIDIA GeForce RTX 5080");
}

#[test]
fn a_value_whose_source_failed_leaves_its_block_out_and_the_popover_shrinks() {
    let mut v = popover(vec![sample(300, 12.0)]);
    let full = v.layout.h;
    INFO.with(|i| *i.borrow_mut() = gpu_info(Support::Yes, Support::No));
    let r = v.external_changed();
    assert!(r.redraw && !r.close);
    assert_eq!(
        sections(&v),
        [
            Section::Cpu,
            Section::Memory,
            Section::Gpu,
            Section::Network
        ]
    );
    assert!(v.layout.h < full);
    INFO.with(|i| *i.borrow_mut() = gpu_info(Support::No, Support::No));
    v.external_changed();
    assert_eq!(
        sections(&v),
        [Section::Cpu, Section::Memory, Section::Network]
    );
}

#[test]
fn a_tick_that_changes_nothing_draws_nothing() {
    let mut v = popover(vec![sample(300, 12.0)]);
    assert_eq!(v.external_changed(), Reply::IDLE);
    // A new sample moves the graphs and the readings.
    HISTORY.with(|h| h.borrow_mut().insert(0, sample(100, 30.0)));
    let r = v.external_changed();
    assert!(r.redraw && !r.close);
    assert_eq!(v.rows[0].value, "30 %");
}

#[test]
fn the_popover_closes_when_the_stats_go_off() {
    let mut v = popover(vec![sample(300, 12.0)]);
    RUNNING.with(|r| r.set(false));
    assert!(v.external_changed().close);
}

#[test]
fn the_task_manager_row_starts_task_manager_and_closes() {
    let mut v = popover(vec![sample(300, 12.0)]);
    let row = v.layout.task;
    let r = click(&mut v, row);
    assert!(r.close);
    assert_eq!(calls(), ["taskmgr"]);
    assert_eq!(TASK_MANAGER, "taskmgr.exe");
}

#[test]
fn a_press_alone_or_a_release_elsewhere_or_the_secondary_button_does_not_click() {
    let mut v = popover(vec![sample(300, 12.0)]);
    let (x, y) = screen(&v, v.layout.task);
    v.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert!(calls().is_empty(), "the click is the release");
    assert!(
        !v.event(Event::MouseUp {
            x: v.glass.left,
            y: v.glass.top,
            primary: true
        })
        .close,
        "released elsewhere"
    );
    v.event(Event::MouseDown {
        x,
        y,
        primary: false,
    });
    let r = v.event(Event::MouseUp {
        x,
        y,
        primary: false,
    });
    assert!(!r.close && calls().is_empty(), "the secondary button");
    // A block's head is shown only: a click there does nothing.
    let head = v.layout.sections[0].head;
    assert!(!click(&mut v, head).close);
    assert!(calls().is_empty());
}

#[test]
fn the_pointer_lights_the_task_row_and_the_pin_stays_the_hosts() {
    let mut v = popover(vec![sample(300, 12.0)]);
    let (x, y) = screen(&v, v.layout.task);
    assert!(v.event(Event::MouseMove { x, y }).redraw, "enters the row");
    assert!(!v.event(Event::MouseMove { x, y }).redraw, "stays on it");
    assert!(
        v.event(Event::MouseMove {
            x: v.glass.left,
            y: v.glass.top
        })
        .redraw,
        "leaves it"
    );
    let [cx, cy] = v.layout.pin.centre();
    assert!(!v.on_task(v.glass.left + cx as i32, v.glass.top + cy as i32));
}

#[test]
fn the_keys_walk_to_the_row_press_it_and_close() {
    let mut v = popover(vec![sample(300, 12.0)]);
    // Without the focus on the row, Enter and Space do nothing.
    assert!(!key(&mut v, VK_RETURN).close);
    assert!(!key(&mut v, VK_SPACE).close);
    assert!(calls().is_empty());
    for walk in [VK_TAB, VK_DOWN, VK_UP] {
        let mut w = popover(vec![sample(300, 12.0)]);
        assert!(key(&mut w, walk).redraw, "focus arrives");
        assert!(!key(&mut w, walk).redraw, "and stays");
    }
    key(&mut v, VK_TAB);
    assert!(key(&mut v, VK_RETURN).close);
    assert_eq!(calls(), ["taskmgr"]);
    let mut v = popover(vec![sample(300, 12.0)]);
    key(&mut v, VK_DOWN);
    assert!(key(&mut v, VK_SPACE).close);
    assert_eq!(calls(), ["taskmgr"]);
    assert!(key(&mut v, VK_ESCAPE).close);
    assert!(calls().is_empty());
}

#[test]
fn a_pin_click_pins_and_a_pinned_popover_stays_open_when_the_row_starts_task_manager() {
    let v = popover(vec![sample(300, 12.0)]);
    let (pin_at, row_at) = (screen(&v, v.layout.pin), screen(&v, v.layout.task));
    let mut p = super::super::pin::Pin::new(v, false);
    p.event(Event::MouseDown {
        x: pin_at.0,
        y: pin_at.1,
        primary: true,
    });
    p.event(Event::MouseUp {
        x: pin_at.0,
        y: pin_at.1,
        primary: true,
    });
    assert_eq!(p.take_pin_request(), Some(true));
    p.event(Event::MouseDown {
        x: row_at.0,
        y: row_at.1,
        primary: true,
    });
    let r = p.event(Event::MouseUp {
        x: row_at.0,
        y: row_at.1,
        primary: true,
    });
    assert_eq!(calls(), ["taskmgr"]);
    assert!(!r.close, "pinned: Task Manager opens and the popover stays");
    // The stats going off still closes it.
    RUNNING.with(|r| r.set(false));
    assert!(p.external_changed().close);
}

#[test]
fn the_sampling_gate_follows_the_popover() {
    // The flag is global: it takes turns with the tests that read it.
    let _turn = crate::stats::WORKER_TESTS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut v = popover(vec![sample(300, 12.0)]);
    v.opened();
    assert!(crate::stats::popover_shown());
    v.visibility(false);
    assert!(!crate::stats::popover_shown(), "behind a fullscreen app");
    v.visibility(true);
    assert!(crate::stats::popover_shown());
    v.closed(CloseReason::Dismissed);
    assert!(!crate::stats::popover_shown());
}
