use super::*;
use crate::fullscreen::Facts;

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
/// A monitor the list does not hold.
const C: Rect = Rect {
    left: 5120,
    top: -300,
    right: 7680,
    bottom: 1140,
};

fn monitor(device: &str, rect: Rect) -> MonitorDesc {
    MonitorDesc {
        device: device.into(),
        handle: 1,
        rect,
        dpi: 96,
        refresh_hz: 60,
        primary: rect.left == 0,
    }
}

fn monitors() -> [MonitorDesc; 2] {
    [monitor("A", A), monitor("B", B)]
}

/// A state whose bars the panel holds up: a game, the panel open, the cursor on the monitor `rect`.
fn summoned(rect: Rect) -> FullscreenState {
    let mut s = FullscreenState::default();
    s.observe(true);
    let open = Facts {
        open: true,
        cursor: Some((rect.left + 10, rect.top + 10)),
        ..Facts::default()
    };
    s.observe_panel(open.input(fullscreen::Reach::Ours, rect, false));
    assert!(s.summoned());
    s
}

#[test]
fn a_close_never_keeps_the_bars_when_the_hook_that_would_end_the_summon_failed() {
    let facts = |closed, hook| facts(false, closed, hook, false, None, None, |_, _| true);
    assert_eq!(facts(Some(true), true).closed, Some(true));
    assert_eq!(
        facts(Some(true), false).closed,
        Some(false),
        "no hook: nothing would end the summon"
    );
    assert_eq!(facts(Some(false), true).closed, Some(false));
    assert_eq!(facts(Some(false), false).closed, Some(false));
    assert_eq!(facts(None, true).closed, None, "it did not close");
    assert_eq!(facts(None, false).closed, None);
}

#[test]
fn a_click_on_one_of_our_windows_is_not_a_click_away_and_any_other_is() {
    let ours = |x: i32, _: i32| x < 100;
    let press = |at| facts(true, None, true, false, Some((50, 50)), at, ours).press_away;
    assert_eq!(press(Some((10, 10))), None, "on a bar");
    assert_eq!(press(Some((300, 10))), Some((300, 10)), "on the game");
    assert_eq!(press(None), None, "no click");
    // The panel and the cursor are passed on as they were read.
    let f = facts(true, None, true, false, Some((50, 50)), None, ours);
    assert!(f.open);
    assert_eq!(f.cursor, Some((50, 50)));
}

#[test]
fn a_press_away_closes_the_open_panel_and_nothing_else_does() {
    let ours = |x: i32, _: i32| x < 100;
    let closes =
        |open, press| press_away_closes_panel(&facts(open, None, true, false, None, press, ours));
    assert!(closes(true, Some((300, 10))), "on a topmost overlay");
    assert!(!closes(true, Some((10, 10))), "on one of our windows");
    assert!(!closes(true, None), "no press");
    assert!(!closes(false, Some((300, 10))), "no panel to close");
}

#[test]
fn the_hook_is_aimed_at_the_monitor_under_the_cursor() {
    let nearest = |_| panic!("the list holds the monitor");
    assert_eq!(aim(&monitors(), Some((100, 100)), nearest), Some(A));
    assert_eq!(aim(&monitors(), Some((3000, 100)), nearest), Some(B));
    assert_eq!(
        aim(&monitors(), Some((2560, 0)), nearest),
        Some(B),
        "the shared edge"
    );
}

#[test]
fn a_cursor_on_a_monitor_the_list_does_not_hold_aims_the_hook_at_the_real_monitor() {
    // `--only-monitor` or a stale list: not at the first monitor, which would wake the UI at every move.
    assert_eq!(aim(&monitors(), Some((6000, 0)), |_| Some(C)), Some(C));
    assert_eq!(
        aim(&[], Some((10, 10)), |_| Some(A)),
        Some(A),
        "an empty list"
    );
    // The system knows none either: the aim stays as it is.
    assert_eq!(aim(&monitors(), Some((6000, 0)), |_| None), None);
}

#[test]
fn a_cursor_that_cannot_be_read_leaves_the_aim_alone() {
    let nearest = |_| panic!("no point to ask about");
    assert_eq!(aim(&monitors(), None, nearest), None);
}

#[test]
fn the_summoned_monitor_is_the_one_whose_state_is_summoned() {
    let monitors = monitors();
    let mut states = HashMap::new();
    assert!(summoned_monitor(&monitors, &states).is_none(), "no states");
    states.insert("A".to_string(), FullscreenState::default());
    states.insert("B".to_string(), FullscreenState::default());
    assert!(
        summoned_monitor(&monitors, &states).is_none(),
        "none is summoned"
    );
    states.insert("B".to_string(), summoned(B));
    assert_eq!(
        summoned_monitor(&monitors, &states).map(|m| m.device.as_str()),
        Some("B")
    );
    // A summoned state of a monitor that is gone from the list is nobody's.
    states.insert("B".to_string(), FullscreenState::default());
    states.insert("Z".to_string(), summoned(C));
    assert!(summoned_monitor(&monitors, &states).is_none());
}

#[test]
fn a_bar_the_launcher_summoned_over_a_game_counts_as_visible_for_the_stats() {
    let mut game = FullscreenState::default();
    game.observe(true);
    let states = HashMap::from([("A".to_string(), game), ("B".to_string(), summoned(B))]);
    let hidden = hidden_devices(&states);
    assert_eq!(hidden, ["A"], "only the bars behind the game are down");
    let placed = |device: &str| vec![device.to_string()];
    assert!(!crate::stats::visible_bar(&placed("A"), &hidden));
    assert!(
        crate::stats::visible_bar(&placed("B"), &hidden),
        "the summoned bar shows live values"
    );
    // The summon ends with the game still in front: the bars go down again.
    let mut ended = summoned(B);
    ended.observe_panel(Facts::default().input(fullscreen::Reach::Game, B, false));
    assert!(ended.hidden() && !ended.summoned());
    let states = HashMap::from([("B".to_string(), ended)]);
    assert!(!crate::stats::visible_bar(
        &placed("B"),
        &hidden_devices(&states)
    ));
}

#[test]
fn the_panel_is_told_where_the_cursor_is_only_when_the_monitor_changes() {
    let mut sent = Some(A);
    assert!(!follow_due(&mut sent, A), "it opened on A");
    assert!(follow_due(&mut sent, B), "the cursor crossed to B");
    assert!(!follow_due(&mut sent, B), "and stays there");
    assert!(
        follow_due(&mut sent, A),
        "back to A while the panel moves: told"
    );
    // Nothing was told yet (an open the app did not make).
    let mut none = None;
    assert!(follow_due(&mut none, A));
    assert_eq!(none, Some(A));
}

/// The device the dock hold lands on, with the reason, for the panel at `sent`, Start on `start` and a summon of `summon`.
fn hold(
    open: bool,
    sent: Option<Rect>,
    start: Option<&str>,
    summon: Option<(&'static str, &'static str)>,
) -> Option<(String, &'static str)> {
    let ms = monitors();
    let find = |d: &str| ms.iter().find(|m| m.device == d);
    let panel = open_panel_monitor(&ms, open, sent);
    held_dock(start.and_then(find), panel, summon).map(|(d, why)| (d.to_string(), why))
}

#[test]
fn an_open_panel_holds_the_dock_of_its_monitor() {
    let held = hold(true, Some(A), None, None);
    assert_eq!(held, Some(("A".into(), "the launcher is open")));
}

#[test]
fn the_hold_moves_with_the_panel_and_ends_when_it_closes() {
    let mut sent = Some(A);
    assert_eq!(hold(true, sent, None, None).map(|h| h.0), Some("A".into()));
    // The cursor crossed to B: the panel is told, the hold follows.
    assert!(follow_due(&mut sent, B));
    assert_eq!(hold(true, sent, None, None).map(|h| h.0), Some("B".into()));
    // Closed: `sent` may still be set (the hook stays for a summon), nothing is held.
    assert_eq!(hold(false, sent, None, None), None);
    // A panel monitor the list does not hold: nothing.
    assert_eq!(hold(true, Some(C), None, None), None);
    assert_eq!(hold(true, None, None, None), None);
}

#[test]
fn starts_monitor_wins_over_the_panel_and_the_panel_over_the_summon() {
    let summon = Some(("B", "the cursor is on a game monitor"));
    let held = hold(true, Some(A), Some("B"), summon).unwrap();
    assert_eq!(held, ("B".into(), crate::dock::autohide::START_REASON));
    let held = hold(true, Some(A), None, summon).unwrap();
    assert_eq!(held, ("A".into(), "the launcher is open"));
}

#[test]
fn a_summon_alone_holds_its_monitor_as_before() {
    let summon = Some(("B", "the cursor is on a game monitor"));
    let held = hold(false, Some(A), None, summon).unwrap();
    assert_eq!(held, ("B".into(), "the cursor is on a game monitor"));
    assert_eq!(hold(false, None, None, None), None);
}

#[test]
fn a_failed_hook_is_passed_on_to_the_rule() {
    assert!(facts(false, None, false, true, None, None, |_, _| true).hook_failed);
    assert!(!facts(false, None, true, false, None, None, |_, _| true).hook_failed);
}

#[test]
fn a_fresh_crossing_beats_a_cursor_read_that_has_not_caught_up() {
    // The hook saw the cursor leave A for B; GetCursorPos still says A.
    let ms = monitors();
    let read = Some((2500, 100));
    let crossed = Some(((2561, 100), 3));
    assert_eq!(pick_cursor(&ms, read, crossed), Some((2561, 100)));
    assert_eq!(pick_cursor(&ms, None, crossed), Some((2561, 100)));
    // The edge of the freshness.
    assert_eq!(
        pick_cursor(&ms, read, Some(((2561, 100), CROSSING_FRESH_MS))),
        Some((2561, 100))
    );
    // An old crossing: the UI's own read is the newer one.
    assert_eq!(
        pick_cursor(&ms, read, Some(((2561, 100), CROSSING_FRESH_MS + 1))),
        read
    );
    // No crossing at all.
    assert_eq!(pick_cursor(&ms, read, None), read);
    assert_eq!(pick_cursor(&ms, None, None), None);
}

#[test]
fn a_crossing_point_off_every_monitor_is_not_taken_for_the_cursor() {
    // The hook's point before Windows clamps the cursor: pushed into the top edge, `(100, -1)` is on no monitor.
    let ms = monitors();
    let read = Some((100, 0));
    assert_eq!(pick_cursor(&ms, read, Some(((100, -1), 3))), read);
    assert_eq!(pick_cursor(&ms, None, Some(((100, -1), 3))), None);
    // A point on a monitor the list does not hold is no better (`--only-monitor`, a stale list).
    assert_eq!(pick_cursor(&ms, read, Some(((5200, 0), 3))), read);
}

#[test]
fn a_transient_reading_leaves_the_watching_of_the_hook_as_it_was() {
    let round = |watching, transient| Round {
        watching,
        transient,
        ..Round::default()
    };
    // A game not in front is found: watched. Nothing found: not.
    assert!(round(true, false).watching(false));
    assert!(!round(false, false).watching(true));
    // A transient reading: no hook start, no hook stop.
    assert!(!round(false, true).watching(false));
    assert!(round(false, true).watching(true));
}
