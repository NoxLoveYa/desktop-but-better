use super::*;

const A: &str = r"c:\a\a.exe";
const B: &str = r"c:\b\b.exe";
/// The window the user was in at the click.
const USER: isize = 0x100;

fn id(path: &str) -> AppId {
    AppId::from_path(path).unwrap()
}

fn pending(ids: Vec<AppId>, at: Ms) -> Pending {
    let mut p = Pending::default();
    p.start(ids, at, USER, 5_000);
    p
}

fn raise(path: &str) -> Verdict {
    Verdict::Raise {
        ids: vec![id(path)],
        click: 5_000,
    }
}

fn user() -> Front {
    Front::Other(vec![id(r"c:\user\editor.exe")])
}

#[test]
fn the_first_window_of_the_app_within_the_time_is_raised() {
    let mut p = pending(vec![id(A)], 1_000);
    assert_eq!(p.window(&id(A), false, 4_000, &user()), raise(A));
    assert_eq!(p.window(&id(B), false, 4_000, &user()), Verdict::Ignore);
}

#[test]
fn another_apps_window_is_ignored_and_the_launch_keeps_waiting() {
    let mut p = pending(vec![id(A)], 0);
    assert_eq!(p.window(&id(B), false, 100, &user()), Verdict::Ignore);
    assert_eq!(p.window(&id(A), false, 200, &user()), raise(A));
}

#[test]
fn any_of_the_identities_of_the_launch_matches() {
    let aumid = AppId::from_aumid("Com.Squirrel.Discord").unwrap();
    let mut p = pending(vec![aumid.clone(), id(r"c:\u\discord\update.exe")], 0);
    assert!(matches!(
        p.window(&aumid, false, 10, &user()),
        Verdict::Raise { .. }
    ));
}

#[test]
fn a_squirrel_window_matches_the_pin_of_its_stub() {
    // The pin points at the stub; the window runs from the versioned folder.
    let pin = id(r"C:\Users\Me\AppData\Local\DiscordCanary\DiscordCanary.exe");
    let window = id(r"C:\Users\Me\AppData\Local\DiscordCanary\app-1.0.9271\DiscordCanary.exe");
    let mut p = pending(vec![pin], 0);
    assert!(matches!(
        p.window(&window, false, 2_000, &user()),
        Verdict::Raise { .. }
    ));
}

#[test]
fn a_splash_that_counts_is_raised_and_the_main_window_after_it_too() {
    let mut p = pending(vec![id(A)], 0);
    assert_eq!(p.window(&id(A), false, 1_000, &user()), raise(A));
    // The splash took the foreground (or our raise did): the app is in front.
    let app = Front::Other(vec![id(A)]);
    assert_eq!(p.window(&id(A), false, 3_000, &app), raise(A));
    // Nobody in front (the splash closed): still raised.
    assert_eq!(p.window(&id(A), false, 3_100, &Front::Empty), raise(A));
}

#[test]
fn a_later_window_is_not_raised_once_the_user_is_elsewhere_or_in_a_menu() {
    let mut p = pending(vec![id(A)], 0);
    assert_eq!(p.window(&id(A), false, 1_000, &user()), raise(A));
    assert_eq!(p.window(&id(A), false, 3_000, &user()), Verdict::Ignore);
    assert_eq!(
        p.window(&id(A), false, 3_000, &Front::Ours),
        Verdict::Ignore
    );
    // Ignored windows do not end the wait: the app coming back to the front lets the next one through.
    assert_eq!(
        p.window(&id(A), false, 4_000, &Front::Other(vec![id(A)])),
        raise(A)
    );
}

#[test]
fn a_splash_that_does_not_count_activates_itself_and_the_main_window_is_raised() {
    let mut p = pending(vec![id(A)], 0);
    // The splash (a tool window, never tracked) comes to the front by itself: its process is the launched app's.
    p.foreground(0x200, false, &[id(A)]);
    assert_eq!(
        p.window(&id(A), false, 2_000, &Front::Other(vec![id(A)])),
        raise(A)
    );
}

#[test]
fn a_window_of_one_pending_app_ends_no_launch() {
    let mut p = pending(vec![id(A)], 0);
    p.start(vec![id(B)], 0, USER, 5_000);
    p.foreground(0x200, false, &[id(A)]);
    assert_eq!(
        p.window(&id(B), false, 100, &user()),
        raise(B),
        "app A in front does not cancel app B"
    );
    assert_eq!(p.window(&id(A), false, 100, &user()), raise(A));
}

#[test]
fn the_user_moving_on_ends_the_launch_but_our_own_windows_and_the_click_window_do_not() {
    let other = [id(r"c:\user\browser.exe")];
    let mut p = pending(vec![id(A)], 0);
    p.foreground(0x300, true, &[]);
    p.foreground(USER, false, &[id(r"c:\user\editor.exe")]);
    assert_eq!(
        p.window(&id(A), false, 100, &user()),
        raise(A),
        "a menu in front and the click window change nothing"
    );
    let mut p = pending(vec![id(A)], 0);
    p.foreground(0x400, false, &other);
    assert_eq!(p.window(&id(A), false, 100, &user()), Verdict::Ignore);
    assert_eq!(p.next_deadline(), None);
}

#[test]
fn a_menu_launch_survives_the_menu_giving_the_foreground_back() {
    // The popup restored the user's window (USER) before the launch was noted: the click stores USER, and the
    // activation of USER that follows ends nothing; a matching window is still raised.
    let mut p = pending(vec![id(A)], 0);
    p.foreground(USER, false, &[id(r"c:\user\editor.exe")]);
    p.foreground(USER, false, &[id(r"c:\user\editor.exe")]);
    assert_eq!(p.window(&id(A), false, 1_500, &user()), raise(A));
}

#[test]
fn a_launch_without_a_click_window_ends_on_the_first_other_foreground() {
    let mut p = Pending::default();
    p.start(vec![id(A)], 0, 0, 5_000);
    p.foreground(0x400, false, &[id(r"c:\user\browser.exe")]);
    assert_eq!(p.next_deadline(), None);
}

#[test]
fn a_popover_in_front_keeps_the_launch_but_raises_nothing() {
    let mut p = pending(vec![id(A)], 0);
    assert_eq!(
        p.window(&id(A), false, 1_000, &Front::Ours),
        Verdict::Seen(vec![id(A)])
    );
    assert!(p.next_deadline().is_some(), "the entry stays");
    // The popover closed, the user's window is back: the next window of the app is raised.
    assert_eq!(p.window(&id(A), false, 2_000, &user()), raise(A));
}

#[test]
fn the_time_limit_ends_the_launch() {
    let mut p = pending(vec![id(A)], 1_000);
    assert_eq!(p.next_deadline(), Some(1_000 + PENDING_MS + 1));
    // Not yet expired at exactly the limit; a window then still counts.
    let mut q = pending(vec![id(A)], 1_000);
    assert!(matches!(
        q.window(&id(A), false, 1_000 + PENDING_MS, &user()),
        Verdict::Raise { .. }
    ));
    // A window after the limit does not, even when no timer ran.
    assert_eq!(
        p.window(&id(A), false, 1_000 + PENDING_MS + 1, &user()),
        Verdict::Ignore
    );
    let mut p = pending(vec![id(A)], 1_000);
    p.expire(1_000 + PENDING_MS);
    assert!(p.next_deadline().is_some());
    p.expire(1_000 + PENDING_MS + 1);
    assert_eq!(p.next_deadline(), None);
}

#[test]
fn a_window_that_starts_minimised_ends_the_launch_without_raising_it() {
    let mut p = pending(vec![id(A)], 0);
    assert_eq!(
        p.window(&id(A), true, 100, &user()),
        Verdict::Seen(vec![id(A)])
    );
    assert_eq!(p.window(&id(A), false, 200, &user()), Verdict::Ignore);
}

#[test]
fn a_second_click_restarts_the_wait_and_a_launch_without_identity_is_not_kept() {
    let mut p = pending(vec![id(A)], 0);
    p.start(vec![id(A)], 20_000, USER, 5_000);
    assert_eq!(p.next_deadline(), Some(20_000 + PENDING_MS + 1));
    p.start(Vec::new(), 0, USER, 5_000);
    assert_eq!(p.next_deadline(), Some(20_000 + PENDING_MS + 1));
}

#[test]
fn a_failed_launch_is_cancelled() {
    let mut p = pending(vec![id(A)], 0);
    p.start(vec![id(B)], 0, USER, 5_000);
    p.cancel(&[id(A)]);
    assert_eq!(p.window(&id(A), false, 100, &user()), Verdict::Ignore);
    assert_eq!(p.window(&id(B), false, 100, &user()), raise(B));
}

#[test]
fn input_after_the_click_is_told_from_the_click_itself() {
    assert!(!input_after_click(5_000, 5_000));
    assert!(!input_after_click(4_000, 5_000), "older input");
    assert!(
        !input_after_click(5_000 + INPUT_GRACE_MS, 5_000),
        "the release of the mouse"
    );
    assert!(input_after_click(5_000 + INPUT_GRACE_MS + 1, 5_000));
    // The tick count wrapped between the click and the input.
    assert!(input_after_click(1_000, u32::MAX - 1_000));
    assert!(
        !input_after_click(u32::MAX - 1_000, 1_000),
        "input from before the wrap"
    );
}

/// One test for the shared registries (tests run in parallel).
#[test]
fn clicks_wait_for_the_tracker_and_a_failed_launch_takes_its_click_back() {
    let _ = take_clicks();
    let _ = take_cancelled();
    note_click(vec![id(A)]);
    note_click(Vec::new());
    let taken = take_clicks();
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].ids, vec![id(A)]);
    assert!(take_clicks().is_empty());
    note_click(vec![id(A)]);
    cancel(&[id(A)]);
    assert!(take_clicks().is_empty());
    assert_eq!(take_cancelled(), vec![id(A)]);
    assert!(take_cancelled().is_empty());
}
