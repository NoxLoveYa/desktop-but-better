use super::*;

#[test]
fn only_one_request_holds_the_claim_at_a_time() {
    // Its own name: a real request (the settings window, dbb-shell) running while the tests do must not matter.
    let name = HSTRING::from(format!(
        "Local\\desktop-but-better.test-request-{}",
        std::process::id()
    ));
    let first = claim_named(PCWSTR(name.as_ptr())).expect("the first claim");
    assert_eq!(
        claim_named(PCWSTR(name.as_ptr())).err(),
        Some(RequestError::Busy),
        "a second one while the first runs"
    );
    assert_eq!(
        claim_named(PCWSTR(name.as_ptr())).err(),
        Some(RequestError::Busy),
        "the refused one did not release the first"
    );
    drop(first);
    assert!(
        claim_named(PCWSTR(name.as_ptr())).is_ok(),
        "free again once the request ended"
    );
}

#[test]
fn the_errors_read_as_sentences_for_the_window() {
    assert_eq!(
        RequestError::Cancelled.to_string(),
        "The administrator prompt was cancelled."
    );
    assert_eq!(RequestError::Failed("x".into()).to_string(), "x");
    assert!(RequestError::Busy
        .to_string()
        .contains("already showing an administrator prompt"));
    let locked = RequestError::SetupBusy.to_string();
    assert!(
        locked.contains("locked by another program or another run")
            && !locked.contains("still running"),
        "{locked}"
    );
}

#[test]
fn the_exit_code_of_the_elevated_run_becomes_the_error() {
    assert_eq!(result_of_exit(exit::OK, true), Ok(()));
    // 11: the setup lock was not taken. Not the plain `Busy` of the unelevated claim: the update records the two apart.
    assert_eq!(
        result_of_exit(exit::BUSY, true),
        Err(RequestError::SetupBusy)
    );
    assert_eq!(
        result_of_exit(exit::BUSY, false),
        Err(RequestError::SetupBusy)
    );
    assert_eq!(
        result_of_exit(exit::BUSY + 100, true),
        Err(RequestError::Failed(message_for_exit(
            exit::BUSY + 100,
            true
        )))
    );
}
