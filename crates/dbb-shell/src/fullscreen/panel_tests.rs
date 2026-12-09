//! The whole chain of the summon with real window facts, not a hand-set `Reach`: a `Reading` (the focus and the front
//! window of each monitor) goes through `judge_monitor`, the very function the app calls for each monitor, and the state
//! says whether the bars come.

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
const GAME: isize = 0x7a;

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
        hwnd: GAME,
        frame: on,
        style: WS_POPUP.0,
        ex_style: 0,
    }
}

/// The game of the owner's log as it reads while our panel has the foreground: `0,0,2560,1439`, style `0x15030000`, ex
/// style `0x200000`, one pixel short of the monitor.
fn owner_game_unfocused() -> Candidate {
    Candidate {
        hwnd: GAME,
        frame: Rect { bottom: 1439, ..A },
        style: 0x1503_0000,
        ex_style: 0x20_0000,
    }
}

/// The same window with the game focused: it covers the monitor.
fn owner_game_focused() -> Candidate {
    Candidate {
        frame: A,
        ..owner_game_unfocused()
    }
}

fn window(frame: Rect) -> Candidate {
    Candidate {
        hwnd: 0x99,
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

/// What the app does for the monitor `index` with the panel open (or not) and the cursor at `cursor`.
fn judged(
    state: &mut FullscreenState,
    reading: &Reading,
    index: usize,
    open: bool,
    cursor: (i32, i32),
) -> Judged {
    let facts = Facts {
        open,
        cursor: Some(cursor),
        ..Facts::default()
    };
    judge_monitor(reading, index, &monitors()[index], state, &facts)
}

fn step(
    state: &mut FullscreenState,
    reading: &Reading,
    index: usize,
    open: bool,
    cursor: (i32, i32),
) -> Step {
    judged(state, reading, index, open, cursor).step
}

/// A game on A that has hidden A's bars.
fn game_on_a() -> FullscreenState {
    let mut s = FullscreenState::default();
    let focused = reading(Focus::App(game(A)), Some(game(A)), None);
    assert_eq!(step(&mut s, &focused, 0, false, (100, 100)), Step::Hide);
    s
}

#[test]
fn our_panel_with_the_foreground_over_the_game_summons_the_bars_and_the_dock_is_held() {
    let mut s = game_on_a();
    // The panel took the foreground (one of our windows); the game is the window last active on A, and the apps model does
    // not list the panel.
    let panel = reading(Focus::Ours, Some(game(A)), None);
    let j = judged(&mut s, &panel, 0, true, (100, 100));
    assert_eq!(j.by.map(|(_, source)| source), Some(Source::Front));
    assert_eq!(j.reach, Reach::Ours);
    assert_eq!(j.step, Step::Restore);
    assert!(s.summoned() && !s.hidden(), "`start_on` holds the dock up");
    // The same reading again changes nothing, and the dock stays held.
    assert_eq!(step(&mut s, &panel, 0, true, (100, 100)), Step::None);
    assert!(s.summoned());
}

#[test]
fn the_game_of_the_owners_log_is_summoned_although_it_reads_one_pixel_short() {
    // The game has the focus and covers A: judged fullscreen, remembered.
    let mut s = FullscreenState::default();
    let focused = reading(
        Focus::App(owner_game_focused()),
        Some(owner_game_focused()),
        None,
    );
    assert_eq!(step(&mut s, &focused, 0, false, (100, 100)), Step::Hide);
    assert_eq!(s.game(), Some(GAME));
    // Our panel opens: the game gives a pixel back, `0,0,2560,1439`. Before the fix this was `Reach::Clear`, the plain
    // restore ran, nothing was summoned and the dock was never held.
    let panel = reading(Focus::Ours, Some(owner_game_unfocused()), None);
    let j = judged(&mut s, &panel, 0, true, (100, 100));
    assert_eq!(j.reach, Reach::Ours);
    assert_eq!(j.by.map(|(_, source)| source), Some(Source::FrontNear));
    assert_eq!(j.known, Some(GAME));
    assert_eq!(j.step, Step::Restore);
    assert!(s.summoned() && !s.hidden());
    // It stays summoned while the panel is open, and the panel closing with a pick that keeps the bars is fine too.
    assert_eq!(step(&mut s, &panel, 0, true, (100, 100)), Step::None);
    assert!(s.summoned());
}

#[test]
fn the_owners_game_is_summoned_each_time_it_shrinks_behind_the_panel_and_regrows_with_the_focus() {
    let mut s = FullscreenState::default();
    let focused = reading(
        Focus::App(owner_game_focused()),
        Some(owner_game_focused()),
        None,
    );
    let panel = reading(Focus::Ours, Some(owner_game_unfocused()), None);
    // Focused at 1440, then the panel (the game reads 1439), then the game again, then the panel again.
    assert_eq!(step(&mut s, &focused, 0, false, (100, 100)), Step::Hide);
    for _ in 0..3 {
        let j = judged(&mut s, &panel, 0, true, (100, 100));
        assert_eq!(j.by.map(|(_, source)| source), Some(Source::FrontNear));
        assert_eq!(j.step, Step::Restore);
        assert!(s.summoned() && !s.hidden());
        // The panel closes and the game gets the foreground back at its full size: down again, remembered again.
        assert_eq!(step(&mut s, &focused, 0, false, (100, 100)), Step::Hide);
        assert_eq!(s.game(), Some(GAME));
    }
}

#[test]
fn a_focused_borderless_window_one_pixel_short_loses_the_memory_of_the_game() {
    let mut s = game_on_a();
    assert_eq!(s.game(), Some(GAME));
    // The remembered window has the focus on A and is short: it was resized, it did not give a pixel back.
    let resized = reading(
        Focus::App(owner_game_unfocused()),
        Some(owner_game_unfocused()),
        None,
    );
    let j = judged(&mut s, &resized, 0, false, (100, 100));
    assert_eq!(j.by, None);
    assert_eq!(s.game(), None);
    // So the panel over it no longer gets the slack.
    let panel = reading(Focus::Ours, Some(owner_game_unfocused()), None);
    assert_eq!(
        judged(&mut s, &panel, 0, true, (100, 100)).reach,
        Reach::Clear
    );
}

#[test]
fn a_remembered_window_with_the_focus_on_another_monitor_is_not_forgotten_for_this_one() {
    let mut s = game_on_a();
    // The same window, focused, but centred on B: the verdict of A is left to its front window.
    let moved = Candidate {
        frame: r(2800, 100, 4000, 1000),
        ..game(A)
    };
    let elsewhere = reading(Focus::App(moved), Some(game(A)), None);
    judged(&mut s, &elsewhere, 0, false, (100, 100));
    assert_eq!(s.game(), Some(GAME));
}

#[test]
fn an_unknown_window_one_pixel_short_is_not_fullscreen_and_summons_nothing() {
    // Nothing remembered it as a game: a borderless window that leaves a pixel on purpose.
    let mut s = FullscreenState::default();
    let panel = reading(Focus::Ours, Some(owner_game_unfocused()), None);
    let j = judged(&mut s, &panel, 0, true, (100, 100));
    assert_eq!(j.reach, Reach::Clear);
    assert_eq!(j.step, Step::None);
    assert!(!s.summoned() && !s.hidden());
    assert_eq!(s.game(), None);
}

#[test]
fn the_memory_of_the_game_ends_when_it_closes_or_another_window_is_in_front() {
    let mut s = game_on_a();
    assert_eq!(s.game(), Some(GAME));
    // It closed: no front window. The plain delay runs, and a window that has its handle later is not the game.
    let closed = reading(Focus::Ours, None, None);
    assert_eq!(
        step(&mut s, &closed, 0, true, (100, 100)),
        Step::StartRestore
    );
    assert_eq!(s.game(), None);
    // Another window in front of it (Alt+Tab to a browser) forgets it too.
    let mut s = game_on_a();
    let browser = reading(
        Focus::App(window(r(200, 100, 1800, 1000))),
        Some(window(r(200, 100, 1800, 1000))),
        None,
    );
    step(&mut s, &browser, 0, false, (100, 100));
    assert_eq!(s.game(), None);
    let back_short = reading(Focus::Ours, Some(owner_game_unfocused()), None);
    assert_eq!(
        judged(&mut s, &back_short, 0, true, (100, 100)).reach,
        Reach::Clear,
        "the monitor no longer knows it"
    );
}

#[test]
fn a_shell_surface_over_the_game_does_not_make_the_monitor_forget_it() {
    let mut s = FullscreenState::default();
    let focused = reading(
        Focus::App(owner_game_focused()),
        Some(owner_game_focused()),
        None,
    );
    step(&mut s, &focused, 0, false, (100, 100));
    // Start on A: the surface decides, the game is not fullscreen for the moment; it is still the front window.
    let start = reading(Focus::Shell(1), Some(owner_game_unfocused()), None);
    judged(&mut s, &start, 0, false, (100, 100));
    assert_eq!(s.game(), Some(GAME));
    // Start closes and nobody gives the focus back: the game reads one pixel short and is fullscreen still.
    let closed = reading(Focus::Clear, Some(owner_game_unfocused()), None);
    assert_ne!(
        judged(&mut s, &closed, 0, false, (100, 100)).reach,
        Reach::Clear
    );
}

#[test]
fn the_dock_is_held_even_when_the_bars_were_never_hidden() {
    // `show` returns `Step::None` when the bars were up already; `summoned()` is what `start_on` reads.
    let mut s = FullscreenState::default();
    let panel = reading(Focus::Ours, Some(game(A)), None);
    assert_eq!(step(&mut s, &panel, 0, true, (100, 100)), Step::None);
    assert!(s.summoned() && !s.hidden());
}

#[test]
fn our_panel_on_the_other_monitor_leaves_the_game_monitor_down() {
    let mut s = game_on_a();
    let panel = reading(Focus::Ours, Some(game(A)), None);
    assert_eq!(step(&mut s, &panel, 0, true, (3000, 100)), Step::None);
    assert!(s.hidden() && !s.summoned());
}

#[test]
fn a_game_that_really_closed_while_the_panel_is_open_is_not_summoned() {
    // The plain rule: no front window covers the monitor any more, the restore delay runs.
    let mut s = game_on_a();
    let panel = reading(Focus::Ours, None, None);
    assert_eq!(
        step(&mut s, &panel, 0, true, (100, 100)),
        Step::StartRestore
    );
    assert!(!s.summoned());
}

#[test]
fn another_app_in_front_of_the_game_on_its_monitor_ends_things_as_before() {
    // Alt+Tab to a window on A that does not cover it: A is not fullscreen, the plain restore delay runs.
    let mut s = game_on_a();
    let alt_tab = reading(
        Focus::App(window(r(200, 100, 1800, 1000))),
        Some(game(A)),
        None,
    );
    assert_eq!(
        step(&mut s, &alt_tab, 0, false, (100, 100)),
        Step::StartRestore
    );
}

const fn r(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
    Rect {
        left,
        top,
        right,
        bottom,
    }
}

#[test]
fn an_app_on_the_other_monitor_with_the_focus_makes_the_cursor_on_the_game_monitor_summon_its_bars()
{
    let mut s = game_on_a();
    let elsewhere = reading(
        Focus::App(window(r(2800, 100, 4000, 1000))),
        Some(game(A)),
        None,
    );
    // The cursor is on B: nothing. It enters A: the bars come, and the game has not taken the foreground.
    assert_eq!(step(&mut s, &elsewhere, 0, false, (3000, 100)), Step::None);
    assert_eq!(
        step(&mut s, &elsewhere, 0, false, (100, 100)),
        Step::Restore
    );
    assert!(s.hovering());
    // The game takes the foreground: down, and the mouse does not matter.
    let focused = reading(Focus::App(game(A)), Some(game(A)), None);
    assert_eq!(step(&mut s, &focused, 0, false, (100, 100)), Step::Hide);
    assert_eq!(step(&mut s, &focused, 0, false, (3000, 100)), Step::None);
    assert_eq!(step(&mut s, &focused, 0, false, (100, 100)), Step::None);
    assert!(s.hidden());
}

#[test]
fn a_transient_focus_over_a_focused_game_starts_no_hover() {
    // The game has the focus; the foreground goes null or to the Alt+Tab host for a moment, the cursor is on A.
    let mut s = game_on_a();
    let transient = reading(Focus::Keep, Some(game(A)), None);
    let j = judged(&mut s, &transient, 0, false, (100, 100));
    assert_eq!(j.reach, Reach::Unsure);
    assert_eq!(j.step, Step::None);
    assert!(s.hidden() && !s.summoned(), "no slide, no hover");
    // A real window of ours in the foreground (a menu of a bar) is a different thing: the cursor decides.
    let ours = reading(Focus::Ours, Some(game(A)), None);
    assert_eq!(step(&mut s, &ours, 0, false, (100, 100)), Step::Restore);
    assert!(s.hovering());
}

#[test]
fn a_transient_focus_leaves_a_hover_and_the_hook_as_they_are() {
    let mut s = game_on_a();
    let elsewhere = reading(
        Focus::App(window(r(2800, 100, 4000, 1000))),
        Some(game(A)),
        None,
    );
    assert_eq!(
        step(&mut s, &elsewhere, 0, false, (100, 100)),
        Step::Restore
    );
    assert!(s.hovering());
    // Alt+Tab host, no foreground window for a moment: the bars stay, the summon does not end.
    let transient = reading(Focus::Keep, Some(game(A)), None);
    assert_eq!(step(&mut s, &transient, 0, false, (100, 100)), Step::None);
    assert!(s.hovering() && !s.hidden());
    // Back to the other app: still hovering.
    assert_eq!(step(&mut s, &elsewhere, 0, false, (100, 100)), Step::None);
    assert!(s.hovering());
}

#[test]
fn a_game_in_front_without_the_foreground_needs_the_mouse_hook_for_a_hover() {
    let elsewhere = reading(
        Focus::App(window(r(2800, 100, 4000, 1000))),
        Some(game(A)),
        None,
    );
    let mut s = game_on_a();
    let failed = Facts {
        cursor: Some((100, 100)),
        hook_failed: true,
        ..Facts::default()
    };
    // Nothing could end a hover: it never starts.
    let j = judge_monitor(&elsewhere, 0, &monitors()[0], &mut s, &failed);
    assert_eq!(j.step, Step::None);
    assert!(s.hidden() && !s.summoned());
    let working = Facts {
        hook_failed: false,
        ..failed
    };
    let j = judge_monitor(&elsewhere, 0, &monitors()[0], &mut s, &working);
    assert_eq!(j.step, Step::Restore);
    assert!(s.hovering());
}
