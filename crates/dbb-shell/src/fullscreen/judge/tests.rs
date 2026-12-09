use windows::Win32::UI::WindowsAndMessaging::WS_OVERLAPPEDWINDOW;

use super::*;

const A: Rect = Rect {
    left: 0,
    top: 0,
    right: 2560,
    bottom: 1440,
};
const HANDLE: isize = 1;
const GAME: isize = 0x7a;

/// The frame, style and extended style of the game of the owner's log: 2560x1440, no caption.
fn game_frame(bottom: i32) -> Candidate {
    Candidate {
        hwnd: GAME,
        frame: Rect { bottom, ..A },
        style: 0x1503_0000,
        ex_style: 0x20_0000,
    }
}

fn by(focus: Focus, front: Option<Candidate>, known: Option<isize>) -> Option<(Candidate, Source)> {
    judge_by(focus, || front, A, HANDLE, known)
}

#[test]
fn the_remembered_front_window_one_pixel_short_still_counts() {
    // The game's window as our panel in the foreground reads it (the owner's log): one pixel short at the bottom.
    let short = game_frame(1439);
    assert_eq!(
        by(Focus::Ours, Some(short), Some(GAME)),
        Some((short, Source::FrontNear))
    );
    // Whatever has the focus: another app, the desktop, a transient reading.
    for focus in [Focus::Keep, Focus::Clear] {
        assert_eq!(
            by(focus, Some(short), Some(GAME)).map(|(_, s)| s),
            Some(Source::FrontNear)
        );
    }
    // The slack is per edge and as wide as it says, not more.
    assert!(by(Focus::Ours, Some(game_frame(1440 - SLACK_PX)), Some(GAME)).is_some());
    assert_eq!(
        by(
            Focus::Ours,
            Some(game_frame(1440 - SLACK_PX - 1)),
            Some(GAME)
        ),
        None
    );
}

#[test]
fn an_exact_cover_is_not_a_slack_verdict() {
    let exact = game_frame(1440);
    assert_eq!(
        by(Focus::Ours, Some(exact), Some(GAME)),
        Some((exact, Source::Front))
    );
    assert_eq!(
        by(Focus::Ours, Some(exact), None).map(|(_, s)| s),
        Some(Source::Front)
    );
}

#[test]
fn an_unknown_window_one_pixel_short_is_not_fullscreen() {
    // A borderless window that leaves a pixel on purpose is not taken for a game: nothing remembered it.
    let short = game_frame(1439);
    assert_eq!(by(Focus::Ours, Some(short), None), None);
    // Remembered, but another window.
    assert_eq!(by(Focus::Ours, Some(short), Some(GAME + 1)), None);
    assert!(!judge(Focus::Ours, || Some(short), A, HANDLE));
}

#[test]
fn the_foreground_test_stays_strict_and_a_framed_window_never_gets_slack() {
    let short = game_frame(1439);
    // The remembered window as the foreground window: it must cover exactly (it is on the monitor and does not).
    assert_eq!(by(Focus::App(short), Some(short), Some(GAME)), None);
    // A caption (a maximised normal window) is not a game, remembered or not.
    let framed = Candidate {
        style: WS_OVERLAPPEDWINDOW.0,
        ..short
    };
    assert_eq!(by(Focus::Ours, Some(framed), Some(GAME)), None);
}

#[test]
fn the_verdict_line_says_when_the_slack_was_used() {
    let line = describe_verdict(by(Focus::Ours, Some(game_frame(1439)), Some(GAME)));
    assert!(line.contains("slack used"), "{line}");
    assert!(line.contains("frame 0,0,2560,1439"), "{line}");
    assert!(
        !describe_verdict(by(Focus::Ours, Some(game_frame(1440)), Some(GAME))).contains("slack")
    );
}
