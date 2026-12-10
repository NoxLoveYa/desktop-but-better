use std::time::Instant;

use dbb_win::stats::Costs;

use super::*;

fn sample(cpu: f32) -> Sample {
    Sample {
        at: Instant::now(),
        cpu: Some(cpu),
        ram_used: None,
        ram_total: None,
        gpu: None,
        gpu_temp_c: None,
        net_down: None,
        net_up: None,
        costs: Costs::default(),
    }
}

fn live(graph: bool, popover: bool) -> Live {
    Live {
        wanted: Wanted {
            cpu: true,
            ..Wanted::NONE
        },
        graph,
        popover,
        shown: Shown::EMPTY,
    }
}

#[test]
fn a_tick_that_moves_no_shown_text_wakes_nobody() {
    let mut l = live(false, false);
    assert!(wakes(&mut l, Some(&sample(12.0))), "the first value");
    // 12 -> 13 is within the hysteresis: the bar text is the same, so no message.
    assert!(!wakes(&mut l, Some(&sample(13.0))));
    assert!(!wakes(&mut l, Some(&sample(12.0))));
    assert!(wakes(&mut l, Some(&sample(14.0))));
}

#[test]
fn the_popover_and_the_graphs_take_every_tick() {
    for (graph, popover) in [(true, false), (false, true), (true, true)] {
        let mut l = live(graph, popover);
        wakes(&mut l, Some(&sample(12.0)));
        assert!(
            wakes(&mut l, Some(&sample(12.0))),
            "graph {graph} popover {popover}"
        );
    }
}

#[test]
fn a_change_of_the_workers_own_state_always_wakes() {
    // `None`: the worker failed and ended; the item hides.
    assert!(wakes(&mut live(false, false), None));
}

#[test]
fn the_popover_flag_is_set_and_read() {
    // The popover's tests set it too: they take turns.
    let _turn = lock(&WORKER_TESTS);
    // No app window exists in a test: the post does nothing.
    set_popover(true);
    assert!(popover_shown());
    set_popover(false);
    assert!(!popover_shown());
}

#[test]
fn apply_tells_the_popover_the_bar_interval() {
    let _turn = lock(&WORKER_TESTS);
    stop();
    let gate = Gate {
        setting: true,
        any_value_on: true,
        shown_on_a_visible_bar: true,
        popover_shown: false,
        display_on: true,
        unlocked: true,
        awake: true,
        interval: Duration::from_secs(4),
    };
    // Heard even while no worker runs: the popover reads it from the settings the app applied.
    apply(&gate, Wanted::NONE, false);
    assert_eq!(interval(), Duration::from_secs(4));
    apply(
        &Gate {
            interval: Duration::from_secs(2),
            ..gate
        },
        Wanted::NONE,
        false,
    );
    assert_eq!(interval(), Duration::from_secs(2));
}

#[test]
fn the_service_starts_and_stops_and_apply_needs_it() {
    let _turn = lock(&WORKER_TESTS);
    let gate = Gate {
        setting: true,
        any_value_on: true,
        shown_on_a_visible_bar: true,
        popover_shown: false,
        display_on: true,
        unlocked: true,
        awake: true,
        interval: std::time::Duration::from_secs(2),
    };
    let bar = Wanted {
        cpu: true,
        ..Wanted::NONE
    };
    stop();
    assert!(!dbb_win::stats::running());
    // Without a worker nothing is remembered: the next start sends its rate.
    apply(&gate, bar, false);
    assert_eq!(*lock(&SENT), None);
    start();
    assert!(dbb_win::stats::running());
    apply(&gate, bar, false);
    assert_eq!(
        *lock(&SENT),
        Some((Rate::Every(std::time::Duration::from_secs(2)), bar))
    );
    // The popover opens: one second, every value.
    let open = Gate {
        popover_shown: true,
        ..gate
    };
    apply(&open, bar, false);
    assert_eq!(
        *lock(&SENT),
        Some((Rate::Every(std::time::Duration::from_secs(1)), Wanted::ALL))
    );
    // A gate that stops it: nothing is read and the values are dropped.
    apply(
        &Gate {
            unlocked: false,
            ..gate
        },
        bar,
        false,
    );
    assert_eq!(*lock(&SENT), Some((Rate::Off, Wanted::NONE)));
    stop();
    assert!(!dbb_win::stats::running());
    assert_eq!(*lock(&SENT), None, "a new worker is told its rate again");
}
