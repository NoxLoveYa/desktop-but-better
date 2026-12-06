use super::*;

#[test]
fn with_the_setting_off_no_pair_is_ever_left() {
    for sent in 0..=3 {
        assert_eq!(keys_left(false, sent), 0);
    }
    assert!(mask_key(keys_left(false, 0)).is_none(), "no key to offer");
    assert!(!send_at_open(keys_left(false, 0)), "and none at open");
}

#[test]
fn a_session_gets_at_most_two_pairs() {
    assert_eq!(keys_left(true, 0), 2);
    assert_eq!(keys_left(true, 1), 1);
    assert_eq!(keys_left(true, 2), 0);
    assert_eq!(keys_left(true, 9), 0, "never wraps");
}

#[test]
fn the_open_and_the_commit_share_the_two_pairs() {
    // Open sends one, the commit may send the second, then nothing.
    let mut sent = 0;
    let mut sends = 0;
    for _place in ["open", "commit", "a third place"] {
        let left = keys_left(true, sent);
        if mask_key(left).is_some() {
            sent += 1;
            sends += 1;
        }
    }
    assert_eq!(sends, MAX_KEYS);
}

#[test]
fn the_offered_key_carries_the_pairs_left() {
    assert_eq!(mask_key(2).map(|k| k.left), Some(2));
    assert_eq!(mask_key(1).map(|k| k.left), Some(1));
    assert!(mask_key(0).is_none());
}

#[test]
fn a_session_that_sent_nothing_adds_nothing_to_its_line() {
    assert_eq!(Report::default().line(), None);
    assert_eq!(
        Report {
            after: Some(true),
            ..Report::default()
        }
        .line(),
        None,
        "an answer without a key is not reported"
    );
}

#[test]
fn the_line_counts_the_keys_and_says_whether_the_foreground_came() {
    let both = Report {
        hook: 1,
        ui: 1,
        after: Some(true),
    };
    assert_eq!(
        both.line().as_deref(),
        Some("mask keys over a fullscreen app: 2 (hook 1, ui 1), fg after mask: taken")
    );
    let refused = Report {
        hook: 1,
        ui: 2,
        after: Some(false),
    };
    assert!(
        refused
            .line()
            .unwrap()
            .contains("3 (hook 1, ui 2), fg after mask: refused"),
        "{:?}",
        refused.line()
    );
    let hook_only = Report {
        hook: 1,
        ..Report::default()
    };
    assert!(hook_only.line().unwrap().ends_with("fg after mask: -"));
}
