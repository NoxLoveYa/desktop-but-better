use super::*;

const H1: Hash = [1; 32];
const H2: Hash = [2; 32];

/// A helper that is installed, current and in use: nothing to do.
fn current() -> Facts {
    Facts {
        installed: true,
        bytes_equal: Some(true),
        client_matches: Some(true),
        protocol_current: true,
        shipped: Some(H1),
        declined: None,
        fullscreen: false,
    }
}

#[test]
fn a_current_helper_needs_nothing() {
    assert_eq!(decide(&current()), Decision::Nothing);
    assert_eq!(reason(&current()), None);
}

#[test]
fn each_of_the_four_causes_asks_for_the_prompt() {
    let cases = [
        (
            Facts {
                installed: false,
                bytes_equal: None,
                client_matches: None,
                ..current()
            },
            Reason::NotInstalled,
        ),
        (
            Facts {
                bytes_equal: Some(false),
                ..current()
            },
            Reason::OutOfDate,
        ),
        (
            Facts {
                client_matches: Some(false),
                ..current()
            },
            Reason::OtherClient,
        ),
        (
            // The installed copy cannot be compared, so nothing says it is the shipped file.
            Facts {
                protocol_current: false,
                bytes_equal: None,
                ..current()
            },
            Reason::OtherProtocol,
        ),
    ];
    for (facts, why) in cases {
        assert_eq!(decide(&facts), Decision::Prompt(why), "{why:?}");
    }
}

#[test]
fn another_protocol_from_the_shipped_file_itself_is_no_reason_to_reinstall() {
    // The installed copy equals the file next to the shell and still speaks another protocol: the same bytes again would
    // change nothing, and asking would repeat at every start.
    let f = Facts {
        protocol_current: false,
        ..current()
    };
    assert_eq!(reason(&f), None);
    assert_eq!(decide(&f), Decision::Nothing);
    assert!(shipped_is_stale(&f), "the log says the shipped file is old");
    // A fullscreen app or an earlier refusal changes nothing about that.
    let game = Facts {
        fullscreen: true,
        declined: Some(H1),
        ..f
    };
    assert_eq!(decide(&game), Decision::Nothing);
    // A copy that differs is reinstalled, and a registration for another client too: both can fix the protocol.
    for other in [
        Facts {
            bytes_equal: Some(false),
            ..f
        },
        Facts {
            client_matches: Some(false),
            ..f
        },
    ] {
        assert!(matches!(decide(&other), Decision::Prompt(_)));
        assert!(!shipped_is_stale(&other));
    }
    assert!(!shipped_is_stale(&current()));
}

#[test]
fn a_file_that_cannot_be_compared_is_not_a_reason() {
    // One file unreadable: nothing says the copy is old (the settings window reads it the same way).
    let f = Facts {
        bytes_equal: None,
        ..current()
    };
    assert_eq!(decide(&f), Decision::Nothing);
}

#[test]
fn the_first_cause_names_the_reason() {
    let f = Facts {
        bytes_equal: Some(false),
        client_matches: Some(false),
        protocol_current: false,
        ..current()
    };
    assert_eq!(reason(&f), Some(Reason::OutOfDate));
}

#[test]
fn a_fullscreen_app_in_front_waits_instead_of_prompting() {
    let f = Facts {
        bytes_equal: Some(false),
        fullscreen: true,
        ..current()
    };
    assert_eq!(decide(&f), Decision::Wait(Reason::OutOfDate));
    // When it leaves, the same facts prompt.
    let left = Facts {
        fullscreen: false,
        ..f
    };
    assert_eq!(decide(&left), Decision::Prompt(Reason::OutOfDate));
}

#[test]
fn fullscreen_alone_is_not_a_reason() {
    let f = Facts {
        fullscreen: true,
        ..current()
    };
    assert_eq!(decide(&f), Decision::Nothing);
}

#[test]
fn a_turned_down_helper_file_is_not_asked_again() {
    let f = Facts {
        bytes_equal: Some(false),
        declined: Some(H1),
        ..current()
    };
    assert_eq!(decide(&f), Decision::Declined(Reason::OutOfDate));
    // Skipping wins over waiting: nothing will prompt, so there is nothing to wait for.
    let game = Facts {
        fullscreen: true,
        ..f
    };
    assert_eq!(decide(&game), Decision::Declined(Reason::OutOfDate));
}

#[test]
fn a_new_helper_file_is_asked_again_once() {
    // Turned down at version 1, now the shipped file is version 2.
    let f = Facts {
        bytes_equal: Some(false),
        shipped: Some(H2),
        declined: Some(H1),
        ..current()
    };
    assert_eq!(decide(&f), Decision::Prompt(Reason::OutOfDate));
    // And once that one is turned down too, it stops.
    let again = Facts {
        declined: Some(H2),
        ..f
    };
    assert_eq!(decide(&again), Decision::Declined(Reason::OutOfDate));
}

#[test]
fn without_a_shipped_helper_file_there_is_nothing_to_install() {
    let f = Facts {
        installed: false,
        shipped: None,
        ..current()
    };
    assert_eq!(decide(&f), Decision::Nothing);
}
