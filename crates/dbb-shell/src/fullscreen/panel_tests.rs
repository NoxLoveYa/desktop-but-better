//! The whole chain of the summon with real window facts, not a hand-set `Reach`: a `Reading` (the focus and the front
//! window of each monitor) is judged, `Reach::of` and `Facts::input` follow, and the state says whether the bars come.

use windows::Win32::UI::WindowsAndMessaging::{WS_OVERLAPPEDWINDOW, WS_POPUP};

use super::*;

const A: Rect = Rect {
    left: 0,
    top: 0,
    right: 2560,
    bottom: 1440,
};
const B: Rect = Rect {
    left: 2560,
    top: 0,
    right: 5120,
    bottom: 1440,
};

fn monitor(device: &str, rect: Rect, handle: isize) -> MonitorDesc {
    MonitorDesc {
        device: device.into(),
        handle,
        rect,
        dpi: 96,
        refresh_hz: 60,
        primary: rect.left == 0,
    }
}

fn monitors() -> [MonitorDesc; 2] {
    [monitor("A", A, 1), monitor("B", B, 2)]
}

fn game(on: Rect) -> Candidate {
    Candidate {
        frame: on,
        style: WS_POPUP.0,
        ex_style: 0,
    }
}

fn window(frame: Rect) -> Candidate {
    Candidate {
        frame,
        style: WS_OVERLAPPEDWINDOW.0,
        ex_style: 0,
    }
}

/// One reading: the focus and the front window of A and B.
fn reading(focus: Focus, a: Option<Candidate>, b: Option<Candidate>) -> Reading {
    Reading {
        focus,
        start: None,
        fronts: vec![a, b],
    }
}

/// What the app does for the monitor `index` with the panel open (or not) and the cursor at `cursor`: the judging of
/// `App::judge_fullscreen_with` for one monitor.
fn judged(
    state: &mut FullscreenState,
    reading: &Reading,
    index: usize,
    open: bool,
    cursor: (i32, i32),
) -> Step {
    let monitors = monitors();
    let by = reading.judge_by(&monitors)[index];
    let reach = Reach::of(by.map(|(_, s)| s), reading.focus_kept());
    let facts = Facts {
        open,
        cursor: Some(cursor),
        ..Facts::default()
    };
    state.observe_panel(facts.input(reach, monitors[index].rect, false))
}

/// A game on A that has hidden A's bars.
fn game_on_a() -> FullscreenState {
    let mut s = FullscreenState::default();
    let focused = reading(Focus::App(game(A)), Some(game(A)), None);
    assert_eq!(judged(&mut s, &focused, 0, false, (100, 100)), Step::Hide);
    s
}

#[test]
fn our_panel_with_the_foreground_over_the_game_summons_the_bars_and_the_dock_is_held() {
    let mut s = game_on_a();
    // The panel took the foreground (one of our windows: the focus says nothing); the game is the window last active
    // on A, and the apps model does not list the panel.
    let panel = reading(Focus::Keep, Some(game(A)), None);
    let monitors = monitors();
    let by = panel.judge_by(&monitors)[0];
    assert_eq!(by.map(|(_, source)| source), Some(Source::Front));
    assert_eq!(
        Reach::of(by.map(|(_, s)| s), panel.focus_kept()),
        Reach::Ours
    );
    assert_eq!(judged(&mut s, &panel, 0, true, (100, 100)), Step::Restore);
    assert!(s.summoned() && !s.hidden(), "`start_on` holds the dock up");
    // The same reading again changes nothing, and the dock stays held.
    assert_eq!(judged(&mut s, &panel, 0, true, (100, 100)), Step::None);
    assert!(s.summoned());
}

#[test]
fn the_dock_is_held_even_when_the_bars_were_never_hidden() {
    // `show` returns `Step::None` when the bars were up already; `summoned()` is what `start_on` reads.
    let mut s = FullscreenState::default();
    let panel = reading(Focus::Keep, Some(game(A)), None);
    assert_eq!(judged(&mut s, &panel, 0, true, (100, 100)), Step::None);
    assert!(s.summoned() && !s.hidden());
}

#[test]
fn our_panel_on_the_other_monitor_leaves_the_game_monitor_down() {
    let mut s = game_on_a();
    let panel = reading(Focus::Keep, Some(game(A)), None);
    assert_eq!(judged(&mut s, &panel, 0, true, (3000, 100)), Step::None);
    assert!(s.hidden() && !s.summoned());
}

#[test]
fn a_game_that_really_closed_while_the_panel_is_open_is_not_summoned() {
    // The plain rule: no front window covers the monitor any more, the restore delay runs.
    let mut s = game_on_a();
    let panel = reading(Focus::Keep, None, None);
    assert_eq!(
        judged(&mut s, &panel, 0, true, (100, 100)),
        Step::StartRestore
    );
    assert!(!s.summoned());
}

#[test]
fn another_app_in_front_of_the_game_on_its_monitor_ends_things_as_before() {
    // Alt+Tab to a window on A that does not cover it: A is not fullscreen, the plain restore delay runs.
    let mut s = game_on_a();
    let alt_tab = reading(
        Focus::App(window(Rect {
            left: 200,
            top: 100,
            right: 1800,
            bottom: 1000,
        })),
        Some(game(A)),
        None,
    );
    assert_eq!(
        judged(&mut s, &alt_tab, 0, false, (100, 100)),
        Step::StartRestore
    );
}

#[test]
fn an_app_on_the_other_monitor_with_the_focus_makes_the_cursor_on_the_game_monitor_summon_its_bars()
{
    let mut s = game_on_a();
    let elsewhere = reading(
        Focus::App(window(Rect {
            left: 2800,
            top: 100,
            right: 4000,
            bottom: 1000,
        })),
        Some(game(A)),
        None,
    );
    // The cursor is on B: nothing. It enters A: the bars come, and the game has not taken the foreground.
    assert_eq!(
        judged(&mut s, &elsewhere, 0, false, (3000, 100)),
        Step::None
    );
    assert_eq!(
        judged(&mut s, &elsewhere, 0, false, (100, 100)),
        Step::Restore
    );
    assert!(s.hovering());
    // The game takes the foreground: down, and the mouse does not matter.
    let focused = reading(Focus::App(game(A)), Some(game(A)), None);
    assert_eq!(judged(&mut s, &focused, 0, false, (100, 100)), Step::Hide);
    assert_eq!(judged(&mut s, &focused, 0, false, (3000, 100)), Step::None);
    assert_eq!(judged(&mut s, &focused, 0, false, (100, 100)), Step::None);
    assert!(s.hidden());
}
