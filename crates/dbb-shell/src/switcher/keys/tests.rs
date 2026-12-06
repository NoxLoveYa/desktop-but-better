use super::*;

const NONE: UiState = UiState { acked: 0, ended: 0 };

fn down(vk: u32, now: u32) -> Key {
    Key {
        vk,
        now,
        ..Key::default()
    }
}

fn up(vk: u32, now: u32) -> Key {
    Key {
        vk,
        up: true,
        now,
        ..Key::default()
    }
}

/// A key with Alt held (the event's `LLKHF_ALTDOWN`).
fn alt(k: Key) -> Key {
    Key { alt: true, ..k }
}

fn shift(k: Key) -> Key {
    Key { shift: true, ..k }
}

fn acked(session: u32) -> UiState {
    UiState {
        acked: session,
        ended: 0,
    }
}

fn post_of(v: Verdict) -> Cmd {
    v.post.expect("a post").cmd
}

/// A machine with session 1 open at tick 1000, taken by the UI.
fn open_machine() -> (Machine, UiState) {
    let mut m = Machine::new(0);
    let v = m.step(alt(down(VK_TAB, 1000)), NONE);
    assert!(v.swallow);
    (m, acked(1))
}

// --- Idle: nothing of ours -------------------------------------------------------------------------------------------

#[test]
fn idle_passes_every_key_that_is_not_alt_tab() {
    let mut m = Machine::new(0);
    for k in [
        down(VK_TAB, 1),         // Tab without Alt
        down(0x41, 2),           // A
        alt(down(0x41, 3)),      // Alt+A
        alt(down(VK_ESCAPE, 4)), // Alt+Esc: Windows' window cycling
        alt(down(VK_F4, 5)),     // Alt+F4
        down(VK_LMENU, 6),       // Alt itself
        up(VK_LMENU, 7),
        alt(up(VK_TAB, 8)), // Tab up
        alt(shift(down(0x41, 9))),
    ] {
        assert_eq!(m.step(k, NONE), Verdict::PASS, "{k:?}");
    }
    assert!(!m.is_open());
}

const VK_F4: u32 = 0x73;

#[test]
fn win_tab_ctrl_alt_tab_and_altgr_tab_pass() {
    let mut m = Machine::new(0);
    let win_tab = Key {
        win: true,
        ..down(VK_TAB, 1)
    };
    let ctrl_alt_tab = Key {
        ctrl: true,
        ..alt(down(VK_TAB, 2))
    };
    // AltGr sends a Ctrl press with it, and the Alt flag.
    let altgr_tab = Key {
        ctrl: true,
        ..alt(down(VK_TAB, 3))
    };
    let alt_win_tab = Key {
        win: true,
        ..alt(down(VK_TAB, 4))
    };
    for k in [win_tab, ctrl_alt_tab, altgr_tab, alt_win_tab] {
        assert_eq!(m.step(k, NONE), Verdict::PASS, "{k:?}");
    }
    assert!(!m.is_open());
    assert_eq!(m.session(), 0);
}

// --- opening ---------------------------------------------------------------------------------------------------------

#[test]
fn alt_tab_opens_session_one_and_is_swallowed() {
    let mut m = Machine::new(0);
    let v = m.step(alt(down(VK_TAB, 5000)), NONE);
    assert!(v.swallow);
    assert_eq!(
        v.post,
        Some(Post {
            cmd: Cmd::Open { reverse: false },
            session: 1,
            tick: 5000
        })
    );
    assert!(m.is_open());
}

#[test]
fn alt_shift_tab_opens_reversed() {
    let mut m = Machine::new(0);
    let v = m.step(shift(alt(down(VK_TAB, 10))), NONE);
    assert_eq!(post_of(v), Cmd::Open { reverse: true });
}

#[test]
fn a_new_machine_numbers_above_what_the_ui_may_hold() {
    let mut m = Machine::new(41);
    let v = m.step(alt(down(VK_TAB, 10)), NONE);
    assert_eq!(v.post.map(|p| p.session), Some(42));
}

#[test]
fn the_session_number_skips_zero_when_it_wraps() {
    let mut m = Machine::new(u32::MAX);
    let v = m.step(alt(down(VK_TAB, 10)), NONE);
    assert_eq!(v.post.map(|p| p.session), Some(1));
}

// --- an open session -------------------------------------------------------------------------------------------------

#[test]
fn a_quick_tap_opens_commits_on_alt_up_and_returns_to_idle() {
    let (mut m, ui) = open_machine();
    // The Tab release is swallowed.
    assert_eq!(m.step(alt(up(VK_TAB, 1040)), ui), Verdict::SWALLOW);
    let v = m.step(up(VK_LMENU, 1080), ui);
    assert!(!v.swallow, "Alt's release is never swallowed");
    assert_eq!(
        v.post,
        Some(Post {
            cmd: Cmd::Commit,
            session: 1,
            tick: 1080
        })
    );
    assert!(!m.is_open());
    // The next Alt+Tab is a new session.
    let v = m.step(alt(down(VK_TAB, 2000)), acked(1));
    assert_eq!(v.post.map(|p| p.session), Some(2));
}

#[test]
fn tab_cycles_forward_and_shift_tab_backward() {
    let (mut m, ui) = open_machine();
    let v = m.step(alt(down(VK_TAB, 1100)), ui);
    assert!(v.swallow);
    assert_eq!(post_of(v), Cmd::Next);
    let v = m.step(shift(alt(down(VK_TAB, 1200))), ui);
    assert!(v.swallow);
    assert_eq!(post_of(v), Cmd::Prev);
    // Auto-repeat of a held Tab is the same event again.
    let v = m.step(alt(down(VK_TAB, 1230)), ui);
    assert_eq!(post_of(v), Cmd::Next);
    assert!(m.is_open());
}

#[test]
fn the_keys_of_a_session_are_swallowed_and_posted() {
    let (mut m, ui) = open_machine();
    for vk in [
        VK_ESCAPE, VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_HOME, VK_END, VK_RETURN, VK_DELETE, VK_W,
    ] {
        let v = m.step(alt(down(vk, 1100)), ui);
        assert!(v.swallow, "{vk:#x}");
        assert_eq!(post_of(v), Cmd::Key(vk));
        // Their releases are swallowed without a post.
        assert_eq!(
            m.step(alt(up(vk, 1110)), ui),
            Verdict::SWALLOW,
            "{vk:#x} up"
        );
    }
}

#[test]
fn any_other_key_of_a_session_is_swallowed_without_a_post() {
    let (mut m, ui) = open_machine();
    // Q does nothing (no "quit app" here), F4 and letters would reach the app behind as Alt+key.
    for vk in [0x51, VK_F4, 0x41, 0x20, 0x70] {
        assert_eq!(m.step(alt(down(vk, 1100)), ui), Verdict::SWALLOW, "{vk:#x}");
        assert_eq!(
            m.step(alt(up(vk, 1110)), ui),
            Verdict::SWALLOW,
            "{vk:#x} up"
        );
    }
}

#[test]
fn modifiers_pass_during_a_session_and_post_nothing() {
    let (mut m, ui) = open_machine();
    for vk in [
        VK_SHIFT,
        VK_LSHIFT,
        VK_RSHIFT,
        VK_CONTROL,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_LWIN,
        VK_RWIN,
    ] {
        assert_eq!(m.step(alt(down(vk, 1100)), ui), Verdict::PASS, "{vk:#x}");
        assert_eq!(m.step(alt(up(vk, 1110)), ui), Verdict::PASS, "{vk:#x} up");
    }
    // Alt's own repeated press passes too, and the session goes on.
    assert_eq!(m.step(alt(down(VK_LMENU, 1120)), ui), Verdict::PASS);
    assert!(m.is_open());
}

#[test]
fn either_alt_commits_and_is_never_swallowed() {
    for alt_vk in [VK_MENU, VK_LMENU, VK_RMENU] {
        let (mut m, ui) = open_machine();
        let v = m.step(up(alt_vk, 1500), ui);
        assert!(!v.swallow, "{alt_vk:#x}");
        assert_eq!(post_of(v), Cmd::Commit);
    }
}

#[test]
fn alt_up_without_a_session_is_just_passed() {
    let mut m = Machine::new(0);
    assert_eq!(m.step(up(VK_LMENU, 10), NONE), Verdict::PASS);
}

// --- the UI does not answer ------------------------------------------------------------------------------------------

#[test]
fn a_session_the_ui_never_took_is_given_up_after_300_ms_and_the_key_passes() {
    let mut m = Machine::new(0);
    m.step(alt(down(VK_TAB, 1000)), NONE);
    // Exactly 300 ms is still in time.
    let v = m.step(alt(down(VK_TAB, 1300)), NONE);
    assert!(v.swallow);
    assert_eq!(post_of(v), Cmd::Next);
    // 301 ms: the key goes to Windows, whose switcher opens.
    let v = m.step(alt(down(VK_TAB, 1301)), NONE);
    assert_eq!(v, Verdict::PASS);
    assert!(!m.is_open());
    assert!(m.is_stale());
}

#[test]
fn while_stale_alt_tab_belongs_to_windows() {
    let mut m = Machine::new(0);
    m.step(alt(down(VK_TAB, 1000)), NONE);
    m.step(alt(down(VK_TAB, 1400)), NONE);
    for now in [1500, 9000, 70_000] {
        assert_eq!(m.step(alt(down(VK_TAB, now)), NONE), Verdict::PASS);
        assert!(!m.is_open());
    }
}

#[test]
fn a_late_ack_clears_stale_and_the_next_tab_is_ours_again() {
    let mut m = Machine::new(0);
    m.step(alt(down(VK_TAB, 1000)), NONE);
    m.step(alt(down(VK_TAB, 1400)), NONE);
    assert!(m.is_stale());
    // The UI wakes, ignores the old Open and acknowledges it.
    let v = m.step(alt(down(VK_TAB, 2000)), acked(1));
    assert!(!m.is_stale());
    assert!(v.swallow);
    assert_eq!(v.post.map(|p| p.session), Some(2));
    assert_eq!(post_of(v), Cmd::Open { reverse: false });
}

#[test]
fn an_ack_that_was_already_there_does_not_clear_stale() {
    let mut m = Machine::new(3);
    let before = acked(3);
    m.step(alt(down(VK_TAB, 1000)), before);
    m.step(alt(down(VK_TAB, 1400)), before);
    assert!(m.is_stale());
    assert_eq!(m.step(alt(down(VK_TAB, 1500)), before), Verdict::PASS);
    assert!(m.is_stale());
}

#[test]
fn the_give_up_key_can_be_alt_up_and_posts_no_commit() {
    let mut m = Machine::new(0);
    m.step(alt(down(VK_TAB, 1000)), NONE);
    let v = m.step(up(VK_LMENU, 1500), NONE);
    assert_eq!(v, Verdict::PASS);
    assert!(!m.is_open());
}

#[test]
fn an_answered_session_is_never_stale_however_long_it_lasts() {
    let (mut m, ui) = open_machine();
    let v = m.step(alt(down(VK_TAB, 1000 + 600_000)), ui);
    assert_eq!(post_of(v), Cmd::Next);
    assert!(m.is_open());
}

#[test]
fn the_clock_wrapping_does_not_make_a_session_stale() {
    let mut m = Machine::new(0);
    let start = u32::MAX - 100;
    m.step(alt(down(VK_TAB, start)), NONE);
    // 200 ms later the tick count has wrapped.
    let v = m.step(alt(down(VK_TAB, start.wrapping_add(200))), NONE);
    assert_eq!(post_of(v), Cmd::Next);
    // 301 ms: stale across the wrap, too.
    let v = m.step(alt(down(VK_TAB, start.wrapping_add(301))), NONE);
    assert_eq!(v, Verdict::PASS);
}

// --- the UI closed it ------------------------------------------------------------------------------------------------

#[test]
fn a_session_the_ui_closed_returns_to_idle_and_the_key_is_handled_as_idle() {
    let (mut m, _) = open_machine();
    let closed = UiState { acked: 1, ended: 1 };
    // Esc in the UI's own window ended it; Alt's release has nothing left to commit.
    assert_eq!(m.step(up(VK_LMENU, 1500), closed), Verdict::PASS);
    assert!(!m.is_open());
}

#[test]
fn after_ended_the_next_alt_tab_is_a_new_session() {
    let (mut m, _) = open_machine();
    let closed = UiState { acked: 1, ended: 1 };
    let v = m.step(alt(down(VK_TAB, 1600)), closed);
    assert!(v.swallow);
    assert_eq!(v.post.map(|p| p.session), Some(2));
    assert_eq!(post_of(v), Cmd::Open { reverse: false });
}

#[test]
fn after_ended_the_session_keys_pass() {
    let (mut m, _) = open_machine();
    let closed = UiState { acked: 1, ended: 1 };
    assert_eq!(m.step(alt(down(VK_ESCAPE, 1100)), closed), Verdict::PASS);
    assert!(!m.is_open());
}

#[test]
fn an_older_ended_number_does_not_close_the_current_session() {
    let mut m = Machine::new(4);
    m.step(alt(down(VK_TAB, 1000)), UiState { acked: 4, ended: 4 });
    let ui = UiState { acked: 5, ended: 4 };
    let v = m.step(alt(down(VK_TAB, 1100)), ui);
    assert_eq!(post_of(v), Cmd::Next);
}

#[test]
fn reset_forgets_an_open_session() {
    let (mut m, _) = open_machine();
    m.reset();
    assert!(!m.is_open());
    assert_eq!(m.step(alt(down(VK_ESCAPE, 1100)), NONE), Verdict::PASS);
}

// --- the mask key ----------------------------------------------------------------------------------------------------

/// The key as the hook gives it for the mask key it sent itself.
fn own(k: Key) -> Key {
    Key {
        injected: true,
        ..k
    }
}

#[test]
fn the_mask_key_is_asked_for_once_per_session_open() {
    let mut m = Machine::new(0);
    let mut masks = 0;
    let mut opens = 0;
    for round in 0..3u32 {
        let t = 1000 * (round + 1);
        // Alt+Tab opens the session; Tab again, Shift+Tab, a session key, Tab up and Alt up are not opens.
        let ui = acked(round + 1);
        let mut run = |k: Key, ui: UiState| {
            let v = m.step(k, ui);
            masks += u32::from(v.mask);
            opens += u32::from(matches!(
                v.post,
                Some(Post {
                    cmd: Cmd::Open { .. },
                    ..
                })
            ));
            v
        };
        let first = run(alt(down(VK_TAB, t)), NONE);
        assert!(first.mask && first.swallow, "the swallowed first Tab");
        for k in [
            alt(down(VK_TAB, t + 10)),
            alt(shift(down(VK_TAB, t + 20))),
            alt(down(VK_RIGHT, t + 30)),
            alt(up(VK_TAB, t + 40)),
            alt(down(0x41, t + 50)),
        ] {
            assert!(!run(k, ui).mask, "{k:?}");
        }
        assert!(!run(up(VK_LMENU, t + 60), ui).mask);
    }
    assert_eq!((opens, masks), (3, 3), "one mask key per session open");
}

#[test]
fn no_mask_key_when_no_session_opens() {
    let mut m = Machine::new(0);
    for k in [
        down(VK_TAB, 1), // no Alt
        Key {
            ctrl: true,
            ..alt(down(VK_TAB, 2))
        }, // Ctrl+Alt+Tab
        Key {
            win: true,
            ..alt(down(VK_TAB, 3))
        }, // Win+Alt+Tab
        alt(up(VK_TAB, 4)), // Tab up
        alt(down(0x41, 5)),
    ] {
        assert!(!m.step(k, NONE).mask, "{k:?}");
    }
    // A UI that did not answer: the session is given up, the next Tab is Windows' (and gets no mask key).
    assert!(m.step(alt(down(VK_TAB, 100)), NONE).mask);
    assert_eq!(
        m.step(alt(down(VK_TAB, 100 + STALE_MS + 1)), NONE),
        Verdict::PASS
    );
    assert_eq!(
        m.step(alt(down(VK_TAB, 100 + STALE_MS + 2)), NONE),
        Verdict::PASS
    );
}

#[test]
fn the_machine_ignores_the_keys_the_hook_sent_itself() {
    let mut m = Machine::new(0);
    // Idle: Alt+mask key changes nothing, and an injected Alt+Tab does not open a session.
    assert_eq!(
        m.step(own(alt(down(MASK_VK as u32, 1))), NONE),
        Verdict::PASS
    );
    assert_eq!(m.step(own(alt(down(VK_TAB, 2))), NONE), Verdict::PASS);
    assert!(!m.is_open());
    // Open: our keys neither swallow nor post, and a late one does not end a session that the UI never took.
    let (mut m, ui) = open_machine();
    for k in [
        own(alt(down(MASK_VK as u32, 1001))),
        own(alt(up(MASK_VK as u32, 1002))),
        own(alt(up(VK_LMENU, 1003))),
        own(alt(down(VK_ESCAPE, 1004))),
        own(alt(down(VK_TAB, 1005))),
    ] {
        assert_eq!(m.step(k, ui), Verdict::PASS, "{k:?}");
        assert!(m.is_open(), "{k:?}");
    }
    assert_eq!(m.session(), 1);
    // The real Alt release still commits.
    assert_eq!(post_of(m.step(up(VK_LMENU, 1100), ui)), Cmd::Commit);
}

// --- the message encoding --------------------------------------------------------------------------------------------

#[test]
fn every_post_survives_encode_and_decode() {
    for cmd in [
        Cmd::Open { reverse: false },
        Cmd::Open { reverse: true },
        Cmd::Next,
        Cmd::Prev,
        Cmd::Commit,
        Cmd::Key(VK_DELETE),
        Cmd::Key(VK_ESCAPE),
    ] {
        for (session, tick) in [(1, 0), (7, 123_456), (u32::MAX, u32::MAX)] {
            let post = Post { cmd, session, tick };
            let (w, l) = post.encode();
            assert_eq!(Post::decode(w, l), Some(post), "{post:?}");
        }
    }
}

#[test]
fn an_unknown_code_decodes_to_nothing() {
    assert_eq!(Post::decode(99usize << 32 | 1, 0), None);
    assert_eq!(Post::decode(0, 0), None);
}
