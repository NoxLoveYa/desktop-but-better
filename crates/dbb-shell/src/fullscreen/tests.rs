use super::*;

#[test]
fn a_fullscreen_app_hides_the_bars_once() {
    let mut s = FullscreenState::default();
    assert_eq!(s.observe(false), Step::None);
    assert_eq!(s.observe(true), Step::Hide);
    assert!(s.hidden());
    assert_eq!(
        s.observe(true),
        Step::None,
        "further events while it runs do nothing"
    );
}

#[test]
fn leaving_waits_for_the_timer_and_the_timer_restores() {
    let mut s = FullscreenState::default();
    s.observe(true);
    assert_eq!(s.observe(false), Step::StartRestore);
    assert!(s.hidden() && s.restoring());
    assert_eq!(s.observe(false), Step::None, "the timer is armed once");
    assert_eq!(s.restore_due(false), Step::Restore);
    assert!(!s.hidden() && !s.restoring());
}

#[test]
fn an_app_that_comes_back_inside_the_delay_keeps_the_bars_down() {
    let mut s = FullscreenState::default();
    s.observe(true);
    s.observe(false);
    assert_eq!(s.observe(true), Step::CancelRestore);
    assert!(s.hidden() && !s.restoring());
    // A late timer from the earlier arm finds nothing to do.
    assert_eq!(s.restore_due(false), Step::None);
    assert!(s.hidden());
}

#[test]
fn a_timer_that_finds_the_app_again_does_not_restore() {
    let mut s = FullscreenState::default();
    s.observe(true);
    s.observe(false);
    assert_eq!(s.restore_due(true), Step::None);
    assert!(s.hidden() && !s.restoring());
    assert_eq!(
        s.observe(false),
        Step::StartRestore,
        "the next leave starts the delay again"
    );
}

#[test]
fn a_timer_without_a_pending_restore_is_ignored() {
    let mut s = FullscreenState::default();
    assert_eq!(s.restore_due(false), Step::None);
}

// --- the front window of each monitor ---------------------------------------------------------------------------

use windows::Win32::UI::WindowsAndMessaging::{WS_OVERLAPPEDWINDOW, WS_POPUP};

const fn r(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
    Rect {
        left,
        top,
        right,
        bottom,
    }
}
/// Monitor A at the origin, monitor B right of it.
const A: Rect = r(0, 0, 2560, 1440);
const B: Rect = r(2560, 0, 5120, 1440);

fn game(monitor: Rect) -> Candidate {
    Candidate {
        frame: monitor,
        style: WS_POPUP.0,
        ex_style: 0,
    }
}
fn browser(frame: Rect) -> Candidate {
    Candidate {
        frame,
        style: WS_OVERLAPPEDWINDOW.0,
        ex_style: 0,
    }
}
/// The `HMONITOR`s of the test monitors.
const A_HANDLE: isize = 1;
const B_HANDLE: isize = 2;
fn handle_of(monitor: Rect) -> isize {
    if monitor == A {
        A_HANDLE
    } else {
        B_HANDLE
    }
}
/// What the rule says for `monitor` with the focus `focus` and the front window `front` of that monitor.
fn says(focus: Focus, front: Option<Candidate>, monitor: Rect) -> bool {
    judge(focus, || front, monitor, handle_of(monitor))
}

#[test]
fn a_game_on_one_monitor_stays_fullscreen_while_the_focus_is_on_the_other() {
    let on_a = Focus::App(browser(r(200, 100, 1800, 1000)));
    assert!(
        says(on_a, Some(game(B)), B),
        "a click on a window of monitor A: B's game still covers B"
    );
    assert!(!says(on_a, Some(game(B)), A), "and A has no fullscreen app");
    // The focus is on the game itself: it decides without the model.
    assert!(says(Focus::App(game(B)), None, B));
    assert!(
        !says(Focus::App(game(B)), None, A),
        "a game on B is not one on A"
    );
}

#[test]
fn a_fullscreen_verdict_names_the_window_that_made_it() {
    let by = |focus, front| judge_by(focus, || front, B, B_HANDLE);
    // A frameless window that covers the monitor (a chat app in its own fullscreen mode) is the verdict; the focus decides.
    let chat = game(B);
    assert_eq!(by(Focus::App(chat), None), Some((chat, Source::Foreground)));
    // The same app maximised with its caption (a frame that starts below the monitor's top) is not.
    let maximised = Candidate {
        frame: r(2560, 29, 5120, 1440),
        style: WS_OVERLAPPEDWINDOW.0,
        ex_style: 0,
    };
    assert_eq!(by(Focus::App(maximised), None), None);
    assert_eq!(
        by(Focus::App(maximised), Some(chat)),
        None,
        "it is on B and not fullscreen: the front is not read"
    );
    // The focus elsewhere: the front window of the monitor made it.
    let elsewhere = Focus::App(browser(r(200, 100, 1800, 1000)));
    assert_eq!(by(elsewhere, Some(chat)), Some((chat, Source::Front)));
    assert_eq!(by(elsewhere, Some(maximised)), None);
    // The log line carries what tells the window: its frame and styles.
    let line = describe_verdict(by(Focus::App(chat), None));
    assert!(
        line.contains("foreground window: frame 2560,0,5120,1440"),
        "{line}"
    );
    assert!(line.contains(&format!("style {:#x}", WS_POPUP.0)), "{line}");
    assert!(describe_verdict(None).is_empty());
    // `judge` is the same verdict as a bool.
    assert!(says(Focus::App(chat), None, B));
}

#[test]
fn a_menu_a_popover_the_desktop_or_the_start_menu_do_not_take_a_monitor_from_its_game() {
    for focus in [Focus::Keep, Focus::Clear] {
        assert!(says(focus, Some(game(B)), B), "{focus:?}");
    }
    // No front window on the monitor (the game closed or was minimised): the monitor is free again.
    for focus in [
        Focus::Keep,
        Focus::Clear,
        Focus::App(browser(r(200, 100, 1800, 1000))),
    ] {
        assert!(!says(focus, None, B), "{focus:?}");
    }
}

#[test]
fn a_normal_window_in_front_of_the_game_on_its_own_monitor_does_bring_the_bars_back() {
    // Alt+Tab to a browser on B: it has the focus and is not fullscreen, whatever the game behind it is.
    let browser_on_b = Focus::App(browser(r(2800, 100, 4400, 1000)));
    assert!(!says(browser_on_b, Some(game(B)), B));
    // A framed maximised window on B is not fullscreen either.
    assert!(!says(
        Focus::Keep,
        Some(browser(r(2552, -8, 5128, 1448))),
        B
    ));
}

#[test]
fn a_frame_that_is_a_pixel_too_big_is_on_one_monitor_only() {
    // A game on A whose frame reaches 1 px into B (the frame bounds of a borderless window): it is not a window of B,
    // so it does not decide for B's own game.
    let on_a = Focus::App(Candidate {
        frame: r(-1, -1, 2561, 1441),
        style: WS_POPUP.0,
        ex_style: 0,
    });
    assert!(says(on_a, Some(game(B)), B));
    assert!(says(on_a, None, A));
    assert!(!says(on_a, None, B));
}

#[test]
fn the_front_is_not_read_when_the_focus_decides() {
    let on_b = Focus::App(browser(r(2800, 100, 4400, 1000)));
    assert!(!judge(on_b, || panic!("the focus decides"), B, B_HANDLE));
    assert!(judge(
        Focus::App(game(B)),
        || panic!("the focus decides"),
        B,
        B_HANDLE
    ));
    assert!(!judge(
        Focus::Shell(B_HANDLE),
        || panic!("the focus decides"),
        B,
        B_HANDLE
    ));
}

#[test]
fn start_on_the_game_monitor_brings_its_bars_back_and_leaves_the_other_games_alone() {
    // Games on both monitors; Start opens on B.
    let start_on_b = Focus::Shell(B_HANDLE);
    assert!(
        !says(start_on_b, Some(game(B)), B),
        "B: Start is the front, not a game"
    );
    assert!(
        says(start_on_b, Some(game(A)), A),
        "A: its game still covers it"
    );
    // Start on A in the same situation.
    let start_on_a = Focus::Shell(A_HANDLE);
    assert!(!says(start_on_a, Some(game(A)), A));
    assert!(says(start_on_a, Some(game(B)), B));
}

#[test]
fn a_cloaked_start_on_the_game_monitor_leaves_it_fullscreen_but_a_visible_one_does_not() {
    // Windows leaves the cloaked host of a closed Start as the foreground window over the game on B.
    let closed = surface_focus(false, B_HANDLE);
    assert_eq!(closed, Focus::Clear);
    assert!(says(closed, Some(game(B)), B), "B stays fullscreen");
    assert!(
        !says(closed, None, A),
        "and says nothing for a free monitor"
    );
    // The same surface on the screen: as built for the Win key.
    let open = surface_focus(true, B_HANDLE);
    assert_eq!(open, Focus::Shell(B_HANDLE));
    assert!(!says(open, Some(game(B)), B));
    // The bars never come back for the closed one: the state machine sees fullscreen throughout.
    let mut b = FullscreenState::default();
    assert_eq!(
        b.observe_start(says(Focus::App(game(B)), None, B), false),
        Step::Hide
    );
    assert_eq!(
        b.observe_start(says(closed, Some(game(B)), B), false),
        Step::None
    );
    assert!(b.hidden() && !b.restoring());
}

#[test]
fn every_listed_shell_surface_class_is_a_surface_and_the_desktop_and_taskbars_are_not() {
    for class in SURFACE_CLASSES {
        assert!(is_surface_class(class), "{class}");
    }
    for class in ["Progman", "WorkerW", "Shell_TrayWnd", "Notepad"] {
        assert!(!is_surface_class(class), "{class}");
    }
}

#[test]
fn start_on_the_other_monitor_changes_nothing_on_the_game_monitor() {
    // The game is on B, A has a browser; Start opens on A.
    let start_on_a = Focus::Shell(A_HANDLE);
    assert!(says(start_on_a, Some(game(B)), B));
    assert!(!says(start_on_a, Some(browser(r(200, 100, 1800, 1000))), A));
    // No game on B: Start on A does not invent one.
    assert!(!says(start_on_a, None, B));
}

#[test]
fn a_fullscreen_monitor_with_start_open_is_not_fullscreen_and_its_bars_are_topmost_at_once() {
    // The game is on B and has the focus: B is fullscreen.
    let mut b = FullscreenState::default();
    assert_eq!(
        b.observe_start(says(Focus::App(game(B)), None, B), false),
        Step::Hide
    );
    // Win key: Start (a shell surface of B) takes the focus. B is not fullscreen, and the bars come back with no delay.
    let start_on_b = Focus::Shell(B_HANDLE);
    let now = says(start_on_b, Some(game(B)), B);
    assert!(!now);
    assert_eq!(b.observe_start(now, true), Step::Restore);
    assert!(!b.hidden() && !b.restoring());
    assert_eq!(b.restore_deadline(), None, "no timer is waited for");
    assert_eq!(b.observe_start(now, true), Step::None, "once");
    // Start closes and the game is in front again: fullscreen again at once, bars down.
    let back = says(Focus::Clear, Some(game(B)), B);
    assert!(back);
    assert_eq!(b.observe_start(back, false), Step::Hide);
    assert!(b.hidden());
}

#[test]
fn start_on_the_other_monitor_keeps_the_delay_and_a_shell_surface_that_is_not_start_too() {
    // Start is open on A, the game is on B: B stays fullscreen, nothing happens there.
    let mut b = FullscreenState::default();
    b.observe_start(true, false);
    let now = says(Focus::Shell(A_HANDLE), Some(game(B)), B);
    assert!(now);
    assert_eq!(b.observe_start(now, false), Step::None);
    assert!(b.hidden());
    // The quick settings (a shell surface, not Start) on B: the usual delay.
    let mut c = FullscreenState::default();
    c.observe_start(true, false);
    let now = says(Focus::Shell(B_HANDLE), Some(game(B)), B);
    assert_eq!(c.observe_start(now, false), Step::StartRestore);
    assert!(c.hidden() && c.restoring());
    // Start opening during that delay ends it at once; the timer that is still set finds nothing to do.
    assert_eq!(c.observe_start(false, true), Step::Restore);
    assert!(!c.hidden() && !c.restoring());
    assert_eq!(c.restore_due(false), Step::None);
    // A monitor with no fullscreen app has nothing to restore.
    let mut free = FullscreenState::default();
    assert_eq!(free.observe_start(false, true), Step::None);
}

#[test]
fn a_frame_over_two_monitors_is_fullscreen_on_both() {
    let both = Focus::App(Candidate {
        frame: r(0, 0, 5120, 1440),
        style: WS_POPUP.0,
        ex_style: 0,
    });
    assert!(says(both, None, A));
    assert!(says(both, None, B));
    // With a caption it is neither, and is on one of them by its centre only (5120 / 2 = 2560 is B's).
    let framed = Focus::App(browser(r(0, 0, 5120, 1440)));
    assert!(
        !says(framed, Some(game(A)), B),
        "centre on B: it decides for B"
    );
    assert!(
        says(framed, Some(game(A)), A),
        "centre not on A: A's own front decides"
    );
}

#[test]
fn a_layout_or_settings_pass_keeps_the_bars_of_a_fullscreen_monitor_down() {
    // Both passes (`layout_all`, `apply_settings`) judge every monitor again and then set the z-order from the states.
    // The game is on B; the owner works on A, clicks a bar, opens a menu: the answer for B never flips.
    let mut b = FullscreenState::default();
    assert_eq!(b.observe(says(Focus::App(game(B)), None, B)), Step::Hide);
    for focus in [
        Focus::App(browser(r(200, 100, 1800, 1000))),
        Focus::Keep,
        Focus::Clear,
        Focus::App(browser(r(10, 10, 900, 700))),
    ] {
        assert_eq!(
            b.observe(says(focus, Some(game(B)), B)),
            Step::None,
            "{focus:?}"
        );
        assert!(
            b.hidden() && !b.restoring(),
            "{focus:?}: the bars of B stay out of topmost"
        );
    }
    // The game quits: the usual delay, then topmost again.
    assert_eq!(b.observe(says(Focus::Clear, None, B)), Step::StartRestore);
    assert_eq!(b.restore_due(says(Focus::Clear, None, B)), Step::Restore);
}

#[test]
fn each_monitor_has_its_own_restore_delay_and_one_timer_waits_for_the_earliest() {
    let t0 = Instant::now();
    let delay = Duration::from_millis(u64::from(RESTORE_DELAY_MS));
    let (mut a, mut b) = (FullscreenState::default(), FullscreenState::default());
    for s in [&mut a, &mut b] {
        s.observe(true);
    }
    assert_eq!(a.observe(false), Step::StartRestore);
    a.arm(t0);
    // Monitor B's game leaves 300 ms later: it must not restart A's delay.
    let t1 = t0 + Duration::from_millis(300);
    assert_eq!(b.observe(false), Step::StartRestore);
    b.arm(t1);
    assert_eq!(a.restore_deadline(), Some(t0 + delay));
    assert_eq!(b.restore_deadline(), Some(t1 + delay));
    let deadlines = [a, b].into_iter().filter_map(|s| s.restore_deadline());
    assert_eq!(next_restore_ms(deadlines, t1), Some(RESTORE_DELAY_MS - 300));
    // At A's deadline only A is over; the timer is armed again for B.
    let at = t0 + delay;
    assert!(a.delay_over(at) && !b.delay_over(at));
    assert_eq!(a.restore_due(false), Step::Restore);
    let deadlines = [a, b].into_iter().filter_map(|s| s.restore_deadline());
    assert_eq!(next_restore_ms(deadlines, at), Some(300));
    assert!(b.delay_over(t1 + delay));
}

#[test]
fn the_restore_timer_rounds_a_fraction_of_a_millisecond_up() {
    let now = Instant::now();
    let after = |us: u64| now + Duration::from_micros(us);
    assert_eq!(next_restore_ms([after(1)], now), Some(1));
    assert_eq!(next_restore_ms([after(1_000)], now), Some(1));
    assert_eq!(next_restore_ms([after(1_001)], now), Some(2));
    assert_eq!(next_restore_ms([after(299_999)], now), Some(300));
}

#[test]
fn the_restore_timer_waits_at_least_a_millisecond_and_not_at_all_without_a_deadline() {
    let now = Instant::now();
    assert_eq!(next_restore_ms([], now), None);
    assert_eq!(
        next_restore_ms([now - Duration::from_secs(1)], now),
        Some(1)
    );
    assert_eq!(
        next_restore_ms([now + Duration::from_secs(2)], now),
        Some(2000)
    );
    let mut s = FullscreenState::default();
    s.observe(true);
    assert!(!s.delay_over(now), "not restoring: nothing is due");
    assert_eq!(s.restore_deadline(), None);
    s.observe(false);
    assert!(s.delay_over(now), "restoring and never armed: due at once");
    s.arm(now);
    s.observe(true);
    assert_eq!(s.restore_deadline(), None, "the app came back");
}

#[test]
fn a_minimised_window_is_judged_on_the_frame_it_comes_back_to() {
    const POPUP: u32 = 0x8000_0000;
    const CAPTION: u32 = 0x00C0_0000;
    let monitor = Rect {
        left: -2560,
        top: 0,
        right: 0,
        bottom: 1440,
    };
    // The restored frame is in workspace coordinates (its origin is not the monitor's): only its size counts.
    let full = Rect {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1440,
    };
    assert!(restored_is_fullscreen(full, monitor, POPUP, 0), "a game");
    assert!(
        !restored_is_fullscreen(full, monitor, POPUP | CAPTION, 0),
        "a maximised window with its caption"
    );
    let windowed = Rect {
        right: 1280,
        bottom: 720,
        ..full
    };
    assert!(!restored_is_fullscreen(windowed, monitor, POPUP, 0));
}
