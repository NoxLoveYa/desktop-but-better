use std::{cell::Cell, rc::Rc};

use super::handler::{held_is_current, Blocked, Held, Kept};
use super::*;
use crate::{backdrop::capture::D3d, clock::dwm_flush};

/// Counts how many of its kind are alive: a stand-in for a pinned capture frame.
struct Pin(Rc<Cell<usize>>);

impl Pin {
    fn new(alive: &Rc<Cell<usize>>) -> Self {
        alive.set(alive.get() + 1);
        Self(alive.clone())
    }
}

impl Drop for Pin {
    fn drop(&mut self) {
        self.0.set(self.0.get() - 1);
    }
}

#[test]
fn a_quiet_spell_pins_one_frame_at_most_and_keeps_the_newest() {
    let alive = Rc::new(Cell::new(0));
    let mut kept = Kept::default();
    for n in 1..=50 {
        let pin = (Pin::new(&alive), n);
        // The newest frame is retained before the one kept before is released: two at the instant of the swap.
        assert!(alive.get() <= 2);
        kept.hold(pin);
        assert_eq!(alive.get(), 1, "frame {n}: the older frame was released");
    }
    assert_eq!(
        kept.take().map(|(_, n)| n),
        Some(50),
        "the newest is checked"
    );
    assert_eq!(alive.get(), 0, "taken and dropped: the buffer is back");
    assert!(kept.take().is_none());
    kept.hold((Pin::new(&alive), 51));
    kept.release();
    assert_eq!(
        alive.get(),
        0,
        "a frame checked on its own releases the kept one"
    );
}

/// A frame that found no slot is kept (one wait is armed), the newest replaces it, and the wake of fence B hands back the
/// newest, once.
#[test]
fn a_frame_without_a_slot_is_kept_replaced_by_a_newer_one_and_handed_back_at_the_wake() {
    let alive = Rc::new(Cell::new(0));
    let mut blocked = Blocked::default();
    assert!(blocked.on_ready().is_none(), "nothing kept");
    assert!(blocked.hold((Pin::new(&alive), 1)), "the first frame arms");
    assert!(blocked.is_held());
    // A newer frame also finds no slot: it replaces the first, the armed wait serves it.
    assert!(!blocked.hold((Pin::new(&alive), 2)));
    assert_eq!(alive.get(), 1, "the older frame was released");
    assert_eq!(blocked.on_ready().map(|(_, n)| n), Some(2), "the newest");
    assert_eq!(alive.get(), 0);
    assert!(blocked.on_ready().is_none(), "handed back once");
    // The wake found it: the next frame that finds no slot arms again.
    assert!(blocked.hold((Pin::new(&alive), 3)));
}

/// A frame that goes through on its own makes the kept one stale; the wake that follows finds nothing and the next kept
/// frame arms the wait again.
#[test]
fn a_newer_frame_that_went_through_makes_the_kept_one_stale() {
    let alive = Rc::new(Cell::new(0));
    let mut blocked = Blocked::default();
    assert!(blocked.hold((Pin::new(&alive), 1)));
    blocked.clear();
    assert_eq!(alive.get(), 0, "the buffer is back in the pool");
    assert!(!blocked.is_held());
    // The wait is still armed: a frame kept now is found by its wake, no second arm.
    assert!(!blocked.hold((Pin::new(&alive), 2)));
    assert_eq!(blocked.on_ready().map(|(_, n)| n), Some(2));
    // A stale wake with nothing kept disarms.
    blocked.clear();
    assert!(blocked.on_ready().is_none());
    assert!(blocked.hold((Pin::new(&alive), 3)), "armed again");
}

/// A wait that could not be armed loses the frame and does not leave the next one waiting for a wake that never comes.
#[test]
fn a_wait_that_could_not_be_armed_is_not_waited_for() {
    let alive = Rc::new(Cell::new(0));
    let mut blocked = Blocked::default();
    assert!(blocked.hold((Pin::new(&alive), 1)));
    blocked.unarmed();
    assert_eq!(alive.get(), 0);
    assert!(blocked.hold((Pin::new(&alive), 2)), "the next frame arms");
}

#[test]
fn a_frame_of_a_window_that_has_not_taken_its_size_is_not_a_frame_of_the_region() {
    let region = Region {
        x: 0,
        y: 0,
        w: 300,
        h: 60,
    };
    let size = (300, 60);
    assert_eq!(frame_fit(size, size, region), Fit::Fits);
    // The pool's buffers have the region's size while the window is still one pixel: the content tells.
    assert_eq!(frame_fit(size, (1, 1), region), Fit::WrongContent);
    assert_eq!(frame_fit(size, (300, 1), region), Fit::WrongContent);
    // A buffer of another size with the right content (an old pool): only the GPU ring refuses it.
    assert_eq!(frame_fit((301, 60), size, region), Fit::WrongBuffer);
    // Both wrong: the content decides.
    assert_eq!(frame_fit((1, 1), (1, 1), region), Fit::WrongContent);
}

#[test]
fn a_kept_frame_is_published_only_while_its_epoch_region_and_session_are_current() {
    let region = Region {
        x: 10,
        y: 0,
        w: 300,
        h: 60,
    };
    let held = Held {
        time: 5,
        region,
        size: (300, 60),
        epoch: 3,
    };
    assert!(held_is_current(&held, 3, true, region, false));
    assert!(
        !held_is_current(&held, 4, true, region, false),
        "a pause since: a new epoch"
    );
    assert!(!held_is_current(&held, 3, false, region, false), "parked");
    assert!(
        !held_is_current(&held, 3, true, region, true),
        "resumed: restart pending"
    );
    assert!(
        !held_is_current(&held, 3, true, Region { x: 11, ..region }, false),
        "the glass moved"
    );
    let other = Held {
        size: (301, 60),
        ..held
    };
    assert!(
        !held_is_current(&other, 3, true, region, false),
        "the copy has another size than the region"
    );
}

/// A measurement, not a check (`cargo test -p dbb-win -- --ignored --nocapture start_steps`): what the parts of a
/// capture start cost that need no window, and what a [`FeedKeep`] saves on the next start of the same size.
#[test]
#[ignore = "measurement; needs a DX12 adapter and the desktop compositor"]
fn start_steps_without_a_window() {
    let Ok(gpu) = dbb_glass::Gpu::new(wgpu::Backends::DX12) else {
        eprintln!("no DX12 adapter: skipped");
        return;
    };
    let handles = GpuHandles {
        device: gpu.device.clone(),
        token: None,
    };
    let mut steps = Steps::default();
    let luid = handles.adapter_luid().expect("luid");
    let d3d = steps
        .time("capture device", || D3d::on_adapter(luid))
        .expect("device");
    let first = steps
        .time("shared ring (first)", || {
            SharedRing::new(&handles, &d3d, (1920, 100))
        })
        .expect("ring");
    let second = steps
        .time("shared ring (second)", || {
            SharedRing::new(&handles, &d3d, (1920, 100))
        })
        .expect("ring");
    assert_eq!(first.size(), second.size());
    steps.time("dwm flush", dwm_flush);
    steps.time("dwm flush", dwm_flush);
    eprintln!("start steps: {}", steps.describe());
}
