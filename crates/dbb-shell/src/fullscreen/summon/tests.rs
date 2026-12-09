use super::*;
use crate::bar::Rect;

const fn r(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
    Rect {
        left,
        top,
        right,
        bottom,
    }
}
const A: Rect = r(0, 0, 2560, 1440);
const B: Rect = r(2560, 0, 5120, 1440);

/// A monitor with a game on it, fullscreen since the first reading.
fn game_monitor() -> FullscreenState {
    let mut s = FullscreenState::default();
    assert_eq!(s.observe(true), Step::Hide);
    s
}

fn input(reach: Reach, panel: Panel, here: bool) -> Input {
    Input {
        reach,
        panel,
        here,
        away: false,
        start_here: false,
        hook_failed: false,
    }
}

/// The panel is open and the cursor is on the monitor.
fn open_here(s: &mut FullscreenState) -> Step {
    s.observe_panel(input(Reach::Ours, Panel::Open, true))
}

/// A monitor whose panel closed with a click on our bars: the bars stay, the game has the foreground back.
fn held_after_bar_click() -> FullscreenState {
    let mut s = game_monitor();
    open_here(&mut s);
    let closed = input(Reach::Game, Panel::Closed { keep: true }, true);
    assert_eq!(s.observe_panel(closed), Step::None);
    s
}

#[test]
fn the_panel_summons_the_bars_of_the_cursors_monitor_at_once_and_only_there() {
    // Games on both monitors; the cursor is on A.
    let (mut a, mut b) = (game_monitor(), game_monitor());
    let facts = Facts {
        open: true,
        cursor: Some((100, 100)),
        ..Facts::default()
    };
    assert_eq!(
        a.observe_panel(facts.input(Reach::Ours, A, false)),
        Step::Restore
    );
    assert_eq!(
        b.observe_panel(facts.input(Reach::Ours, B, false)),
        Step::None
    );
    assert!(!a.hidden() && a.summoned(), "A's bars are topmost");
    assert!(b.hidden() && !b.summoned(), "B's game keeps its bars down");
    assert!(a.restore_deadline().is_none(), "no restore delay");
    // Reading again changes nothing.
    assert_eq!(open_here(&mut a), Step::None);
}

#[test]
fn a_panel_over_a_window_that_is_not_fullscreen_changes_nothing() {
    let mut s = FullscreenState::default();
    assert_eq!(
        s.observe_panel(input(Reach::Clear, Panel::Open, true)),
        Step::None
    );
    assert!(!s.hidden() && !s.summoned());
    // A monitor whose game left while the panel is open: the plain rule, the restore delay runs.
    let mut g = game_monitor();
    assert_eq!(
        g.observe_panel(input(Reach::Clear, Panel::Open, true)),
        Step::StartRestore,
        "the plain rule: the delay runs"
    );
    assert!(!g.summoned());
}

#[test]
fn the_summon_follows_the_cursor_between_monitors_while_the_panel_is_open() {
    let (mut a, mut b) = (game_monitor(), game_monitor());
    assert_eq!(open_here(&mut a), Step::Restore);
    // The cursor crosses to B: A's bars go down, B's come up.
    assert_eq!(
        a.observe_panel(input(Reach::Ours, Panel::Open, false)),
        Step::Hide
    );
    assert_eq!(
        b.observe_panel(input(Reach::Ours, Panel::Open, true)),
        Step::Restore
    );
    assert!(a.hidden() && !a.summoned() && !b.hidden());
    // And back.
    assert_eq!(
        b.observe_panel(input(Reach::Ours, Panel::Open, false)),
        Step::Hide
    );
    assert_eq!(open_here(&mut a), Step::Restore);
}

#[test]
fn a_monitor_without_a_fullscreen_app_is_not_touched_by_the_cursor_or_the_panel() {
    let mut free = FullscreenState::default();
    for here in [true, false, true] {
        assert_eq!(
            free.observe_panel(input(Reach::Clear, Panel::Open, here)),
            Step::None
        );
    }
    assert_eq!(
        free.observe_panel(input(Reach::Clear, Panel::Closed { keep: true }, true)),
        Step::None
    );
    assert!(!free.hidden() && !free.summoned());
}

#[test]
fn closing_the_panel_with_a_click_on_the_bars_keeps_them_even_though_the_game_gets_the_foreground_back(
) {
    let mut s = held_after_bar_click();
    assert!(!s.hidden() && s.summoned());
    // Windows hands the foreground back to the game, and a menu of a bar closes the same way: nothing hides.
    for reach in [Reach::Game, Reach::Ours, Reach::Game, Reach::Game] {
        assert_eq!(
            s.observe_panel(input(reach, Panel::Absent, true)),
            Step::None,
            "{reach:?}"
        );
    }
    assert!(!s.hidden());
}

#[test]
fn closing_the_panel_any_other_way_hides_the_bars_at_once() {
    // Esc, a click away from the bars, the focus going elsewhere.
    let mut s = game_monitor();
    open_here(&mut s);
    let closed = input(Reach::Game, Panel::Closed { keep: false }, true);
    assert_eq!(s.observe_panel(closed), Step::Hide);
    assert!(s.hidden() && !s.summoned());
    assert!(s.restore_deadline().is_none());
}

#[test]
fn closing_the_panel_with_the_cursor_on_another_monitor_hides_the_bars() {
    let mut s = game_monitor();
    open_here(&mut s);
    let closed = input(Reach::Game, Panel::Closed { keep: true }, false);
    assert_eq!(s.observe_panel(closed), Step::Hide);
}

#[test]
fn the_mouse_leaving_hides_the_bars_that_stay_and_a_return_does_not_bring_them_back() {
    let mut s = held_after_bar_click();
    assert_eq!(
        s.observe_panel(input(Reach::Game, Panel::Absent, false)),
        Step::Hide
    );
    assert!(s.hidden() && !s.summoned());
    assert_eq!(
        s.observe_panel(input(Reach::Game, Panel::Absent, true)),
        Step::None,
        "the session is over"
    );
    assert!(s.hidden());
}

#[test]
fn a_click_into_the_game_ends_the_summon() {
    let mut s = held_after_bar_click();
    let click = Input {
        away: true,
        ..input(Reach::Game, Panel::Absent, true)
    };
    assert_eq!(s.observe_panel(click), Step::Hide);
    assert!(s.hidden() && !s.summoned());
}

#[test]
fn alt_tab_to_the_game_after_another_window_had_the_focus_ends_the_summon() {
    let mut s = held_after_bar_click();
    // Another app has the focus: the bars stay (the game is still the front window of the monitor).
    assert_eq!(
        s.observe_panel(input(Reach::Behind, Panel::Absent, true)),
        Step::None
    );
    assert!(!s.hidden());
    assert_eq!(
        s.observe_panel(input(Reach::Game, Panel::Absent, true)),
        Step::Hide
    );
}

#[test]
fn a_window_that_opens_over_the_game_ends_the_summon_without_hiding_the_bars() {
    // A pick of the panel started an app on this monitor: it is the front window, the game is not.
    let mut s = held_after_bar_click();
    assert_eq!(
        s.observe_panel(input(Reach::Clear, Panel::Absent, true)),
        Step::None
    );
    assert!(!s.hidden() && !s.summoned());
    // The game comes back later: the plain rule hides the bars at once.
    assert_eq!(
        s.observe_panel(input(Reach::Game, Panel::Absent, true)),
        Step::Hide
    );
}

#[test]
fn a_pick_that_gives_the_foreground_to_an_app_keeps_the_bars_until_the_app_shows() {
    let mut s = game_monitor();
    open_here(&mut s);
    // The panel closed with a pick: the app has not shown yet, the game is still the front window.
    let closed = input(Reach::Ours, Panel::Closed { keep: true }, true);
    assert_eq!(s.observe_panel(closed), Step::None);
    assert!(!s.hidden());
    assert_eq!(
        s.observe_panel(input(Reach::Clear, Panel::Absent, true)),
        Step::None
    );
    assert!(!s.hidden() && !s.summoned());
}

#[test]
fn the_panel_opened_again_while_the_bars_stay_takes_them_over() {
    let mut s = held_after_bar_click();
    assert_eq!(open_here(&mut s), Step::None);
    assert!(s.summoned() && !s.hidden());
    let esc = input(Reach::Game, Panel::Closed { keep: false }, true);
    assert_eq!(s.observe_panel(esc), Step::Hide);
}

#[test]
fn a_game_on_the_other_monitor_is_not_touched_by_the_summon_ending_here() {
    let (mut a, mut b) = (held_after_bar_click(), game_monitor());
    let click = Facts {
        press_away: Some((100, 100)),
        cursor: Some((100, 100)),
        ..Facts::default()
    };
    assert_eq!(
        a.observe_panel(click.input(Reach::Game, A, false)),
        Step::Hide
    );
    assert_eq!(
        b.observe_panel(click.input(Reach::Game, B, false)),
        Step::None,
        "the click was on A"
    );
    assert!(b.hidden());
}

#[test]
fn start_still_brings_the_bars_back_when_nothing_is_summoned() {
    let mut s = game_monitor();
    let start = Input {
        start_here: true,
        ..input(Reach::Clear, Panel::Absent, true)
    };
    assert_eq!(s.observe_panel(start), Step::Restore);
}

#[test]
fn facts_say_which_monitor_the_cursor_and_the_click_are_on() {
    let facts = Facts {
        open: true,
        cursor: Some((3000, 10)),
        press_away: Some((10, 10)),
        ..Facts::default()
    };
    let (a, b) = (
        facts.input(Reach::Game, A, false),
        facts.input(Reach::Game, B, false),
    );
    assert!(!a.here && a.away);
    assert!(b.here && !b.away);
    assert_eq!(a.panel, Panel::Open);
    // Closed since the last reading; an unreadable cursor is on no monitor.
    let closed = Facts {
        closed: Some(true),
        ..Facts::default()
    };
    let i = closed.input(Reach::Game, A, false);
    assert_eq!(i.panel, Panel::Closed { keep: true });
    assert!(!i.here && !i.away);
    let open = Facts {
        open: true,
        ..Facts::default()
    };
    assert!(
        !open.input(Reach::Ours, A, false).here && !open.input(Reach::Ours, B, false).here,
        "no monitor is summoned for a cursor nobody can read"
    );
    assert_eq!(
        Facts::default().input(Reach::Game, A, false).panel,
        Panel::Absent
    );
}

#[test]
fn reach_tells_the_game_from_what_has_the_focus() {
    let other = Focus::Clear;
    for focus in [Focus::Ours, Focus::Keep, other] {
        assert_eq!(Reach::of(None, focus), Reach::Clear);
        assert_eq!(Reach::of(Some(Source::Foreground), focus), Reach::Game);
    }
    for source in [Source::Front, Source::FrontNear] {
        assert_eq!(Reach::of(Some(source), Focus::Ours), Reach::Ours);
        assert_eq!(Reach::of(Some(source), Focus::Keep), Reach::Unsure);
        assert_eq!(Reach::of(Some(source), other), Reach::Behind);
    }
    assert!(Reach::Ours.unfocused() && Reach::Behind.unfocused());
    assert!(
        !Reach::Unsure.unfocused(),
        "a transient reading starts no hover"
    );
}

#[test]
fn a_transient_focus_starts_no_hover_and_leaves_the_summon_as_it_is() {
    let mut s = game_monitor();
    assert_eq!(s.observe_panel(hovering(Reach::Unsure, true)), Step::None);
    assert!(s.hidden() && !s.summoned());
    // A hover that runs goes on through it, and ends only by the cursor leaving.
    s.observe_panel(hovering(Reach::Behind, true));
    assert_eq!(s.observe_panel(hovering(Reach::Unsure, true)), Step::None);
    assert!(s.hovering() && !s.hidden());
    assert_eq!(s.observe_panel(hovering(Reach::Behind, true)), Step::None);
    // Bars that stay after a click on a bar are not ended by it either.
    let mut held = held_after_bar_click();
    assert_eq!(
        held.observe_panel(hovering(Reach::Unsure, true)),
        Step::None
    );
    assert!(held.summoned() && !held.hidden());
    // The panel being open is explicit: it still summons.
    let mut open = game_monitor();
    assert_eq!(
        open.observe_panel(input(Reach::Unsure, Panel::Open, true)),
        Step::Restore
    );
}

#[test]
fn no_hover_starts_when_the_mouse_hook_could_not_be_installed() {
    let mut s = game_monitor();
    let no_hook = Input {
        hook_failed: true,
        ..hovering(Reach::Behind, true)
    };
    assert_eq!(s.observe_panel(no_hook), Step::None);
    assert!(s.hidden() && !s.summoned());
    // The panel does not need the hook to open.
    let open = Input {
        hook_failed: true,
        ..input(Reach::Ours, Panel::Open, true)
    };
    assert_eq!(s.observe_panel(open), Step::Restore);
    let facts = Facts {
        hook_failed: true,
        ..Facts::default()
    };
    assert!(facts.input(Reach::Behind, A, false).hook_failed);
}

#[test]
fn a_running_hover_ends_once_the_hook_is_known_to_have_failed() {
    // The failure is read before the judging installs the hook, so the first hover starts with `hook_failed` false.
    for reach in [Reach::Behind, Reach::Ours, Reach::Unsure] {
        let mut s = game_monitor();
        assert_eq!(
            s.observe_panel(hovering(Reach::Behind, true)),
            Step::Restore
        );
        assert!(s.hovering());
        let failed = Input {
            hook_failed: true,
            ..hovering(reach, true)
        };
        assert_eq!(s.observe_panel(failed), Step::Hide, "{reach:?}");
        assert!(s.hidden() && !s.summoned(), "{reach:?}");
        // And it does not start again.
        assert_eq!(s.observe_panel(failed), Step::None);
        assert!(s.hidden() && !s.summoned());
    }
}

#[test]
fn the_dock_is_told_why_the_summon_holds_it() {
    let mut s = game_monitor();
    open_here(&mut s);
    assert_eq!(s.summon_reason(), "the launcher is open");
    let mut h = game_monitor();
    h.observe_panel(hovering(Reach::Behind, true));
    assert_eq!(h.summon_reason(), "the cursor is on a game monitor");
}

// --- the bars follow the mouse while the game is not the foreground window --------------------------------------

/// A game that has the focus: its bars are down.
fn focused_game() -> FullscreenState {
    game_monitor()
}

fn hovering(reach: Reach, here: bool) -> Input {
    input(reach, Panel::Absent, here)
}

#[test]
fn a_game_behind_another_app_brings_its_bars_in_when_the_cursor_enters_and_out_when_it_leaves() {
    let mut s = game_monitor();
    // Another app has the focus; the cursor is on the other monitor: nothing changes.
    assert_eq!(s.observe_panel(hovering(Reach::Behind, false)), Step::None);
    assert!(s.hidden() && !s.summoned());
    // The cursor enters the game's monitor: the bars come up at once.
    assert_eq!(
        s.observe_panel(hovering(Reach::Behind, true)),
        Step::Restore
    );
    assert!(!s.hidden() && s.summoned() && s.hovering());
    assert!(s.restore_deadline().is_none(), "no restore delay");
    assert_eq!(s.observe_panel(hovering(Reach::Behind, true)), Step::None);
    // It leaves: they go down, and the rule is over.
    assert_eq!(s.observe_panel(hovering(Reach::Behind, false)), Step::Hide);
    assert!(s.hidden() && !s.summoned());
    // And again.
    assert_eq!(
        s.observe_panel(hovering(Reach::Behind, true)),
        Step::Restore
    );
}

#[test]
fn the_game_taking_the_foreground_hides_the_bars_and_the_mouse_does_not_bring_them_back() {
    let mut s = game_monitor();
    s.observe_panel(hovering(Reach::Behind, true));
    assert!(s.summoned());
    assert_eq!(s.observe_panel(hovering(Reach::Game, true)), Step::Hide);
    assert!(s.hidden() && !s.summoned());
    for here in [false, true, true, false, true] {
        assert_eq!(
            s.observe_panel(hovering(Reach::Game, here)),
            Step::None,
            "here {here}"
        );
        assert!(s.hidden() && !s.summoned());
    }
}

#[test]
fn the_focus_leaving_the_game_again_with_the_cursor_on_its_monitor_brings_the_bars_back() {
    let mut s = focused_game();
    assert_eq!(s.observe_panel(hovering(Reach::Game, true)), Step::None);
    // Alt+Tab to another app, the cursor still on the game's monitor.
    assert_eq!(
        s.observe_panel(hovering(Reach::Behind, true)),
        Step::Restore
    );
    assert!(s.hovering() && !s.hidden());
}

#[test]
fn an_app_of_ours_with_the_focus_counts_like_another_app_for_the_cursor() {
    let mut s = game_monitor();
    assert_eq!(s.observe_panel(hovering(Reach::Ours, true)), Step::Restore);
    // The bars are in use: a menu of theirs has the focus, and the cursor stays: nothing hides.
    assert_eq!(s.observe_panel(hovering(Reach::Ours, true)), Step::None);
    assert_eq!(s.observe_panel(hovering(Reach::Behind, true)), Step::None);
}

#[test]
fn the_game_closing_ends_the_hover_without_hiding_and_a_monitor_without_a_game_is_left_alone() {
    let mut s = game_monitor();
    s.observe_panel(hovering(Reach::Behind, true));
    assert_eq!(s.observe_panel(hovering(Reach::Clear, true)), Step::None);
    assert!(!s.hidden() && !s.summoned());
    let mut free = FullscreenState::default();
    for here in [true, false, true] {
        assert_eq!(free.observe_panel(hovering(Reach::Clear, here)), Step::None);
        assert!(!free.summoned());
    }
}

#[test]
fn a_game_that_never_hid_its_bars_is_still_held_up_by_the_cursor() {
    // The game started behind another app: the bars were never down, but the dock must be held revealed.
    let mut s = FullscreenState::default();
    assert_eq!(s.observe_panel(hovering(Reach::Behind, true)), Step::None);
    assert!(s.summoned() && !s.hidden());
    assert_eq!(s.observe_panel(hovering(Reach::Behind, false)), Step::Hide);
}

#[test]
fn the_panel_takes_the_hover_over_and_gives_it_back_when_it_closes_without_keeping_the_bars() {
    let mut s = game_monitor();
    s.observe_panel(hovering(Reach::Behind, true));
    // The panel opens on the monitor: the same bars, no new run.
    assert_eq!(open_here(&mut s), Step::None);
    assert!(s.summoned() && !s.hovering() && !s.hidden());
    // Esc with another app in front: the summon ends at once (the panel rule), the cursor rule starts again on the
    // next reading.
    let esc = input(Reach::Behind, Panel::Closed { keep: false }, true);
    assert_eq!(s.observe_panel(esc), Step::Hide);
    assert_eq!(
        s.observe_panel(hovering(Reach::Behind, true)),
        Step::Restore
    );
}

#[test]
fn the_cursor_leaving_while_the_panel_is_open_over_a_hover_follows_the_panel_rule() {
    let mut s = game_monitor();
    s.observe_panel(hovering(Reach::Behind, true));
    assert_eq!(
        s.observe_panel(input(Reach::Behind, Panel::Open, false)),
        Step::Hide
    );
}

#[test]
fn the_panel_summons_still_end_as_decided_when_the_game_is_not_in_front() {
    // Bars that stay after a click on a bar: the game coming back after another app had the focus ends them (Alt+Tab).
    let mut s = held_after_bar_click();
    assert_eq!(s.observe_panel(hovering(Reach::Behind, true)), Step::None);
    assert_eq!(s.observe_panel(hovering(Reach::Game, true)), Step::Hide);
}
