use super::*;

#[test]
fn the_state_is_off_without_a_registration_or_an_installed_copy() {
    for same in [None, Some(true), Some(false)] {
        assert_eq!(status_from(false, true, same), Status::Off, "{same:?}");
        assert_eq!(status_from(true, false, same), Status::Off, "{same:?}");
        assert_eq!(status_from(false, false, same), Status::Off, "{same:?}");
    }
}

#[test]
fn a_set_up_copy_that_matches_the_shipped_one_is_on() {
    assert_eq!(status_from(true, true, Some(true)), Status::On);
}

#[test]
fn a_set_up_copy_that_differs_from_the_shipped_one_is_out_of_date() {
    assert_eq!(status_from(true, true, Some(false)), Status::OutOfDate);
}

#[test]
fn an_unreadable_shipped_file_never_says_out_of_date() {
    assert_eq!(status_from(true, true, None), Status::On);
}

#[test]
fn every_exit_code_has_a_sentence_and_success_none() {
    assert_eq!(message_for_exit(exit::OK, true), "");
    for code in [
        exit::USAGE,
        exit::NOT_ELEVATED,
        exit::OTHER_USER,
        exit::NO_CLIENT,
        exit::COPY_FAILED,
        exit::TASK_FAILED,
        exit::REMOVE_FAILED,
        exit::UNSAFE_FOLDER,
        exit::SOURCE_CHANGED,
        exit::BUSY,
        99,
    ] {
        assert!(!message_for_exit(code, true).is_empty(), "{code}");
    }
    assert!(message_for_exit(99, true).contains("setup"));
    assert!(message_for_exit(99, false).contains("removal"));
}
