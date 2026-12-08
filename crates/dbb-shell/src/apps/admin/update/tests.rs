use std::time::Duration;

use dbb_admin_helper::registration::Registration;

use super::*;

const SID: &str = "S-1-5-21-1-2-3-1001";

/// The first verdict of the UI thread is what ends the wait; before it, a fullscreen app may be in front.
#[test]
fn the_wait_ends_at_a_verdict_of_no_fullscreen_app() {
    // The only test that touches the gate: the app is the one writer. Nothing has been reported yet.
    assert!(
        fullscreen_now(),
        "no verdict yet counts as a fullscreen app in front"
    );
    let waiter = std::thread::spawn(|| {
        wait_for_no_fullscreen();
        fullscreen_now()
    });
    std::thread::sleep(Duration::from_millis(50));
    assert!(!waiter.is_finished(), "still waiting: no verdict yet");
    fullscreen_changed(true);
    std::thread::sleep(Duration::from_millis(50));
    assert!(!waiter.is_finished(), "still waiting: it is in front");
    fullscreen_changed(true); // the same verdict again: nothing changes
    fullscreen_changed(false);
    assert!(
        !waiter.join().unwrap(),
        "woken, and no fullscreen app in front"
    );
    // With nothing in front the wait returns at once.
    wait_for_no_fullscreen();
}

#[test]
fn the_end_of_the_install_clears_skips_or_records() {
    use Reason::{NotInstalled, OtherProtocol, OutOfDate};
    let ok = Ok(());
    // Installed: clears, also when the protocol cause is fixed (the new helper is ready).
    assert_eq!(outcome(&ok, OutOfDate, HelperState::Ready), Outcome::Clear);
    assert_eq!(
        outcome(&ok, OtherProtocol, HelperState::Ready),
        Outcome::Clear
    );
    // Installed for another cause: a helper out of date is not this install's doing, nothing is recorded.
    assert_eq!(
        outcome(&ok, NotInstalled, HelperState::OutOfDate),
        Outcome::Clear
    );
    // The protocol cause still out of date after the reconnect: recorded, or it would prompt at every start.
    assert!(matches!(
        outcome(&ok, OtherProtocol, HelperState::OutOfDate),
        Outcome::Decline(_)
    ));
    // Cancelled, failed, setup lock held by another program or run: recorded, with the window's sentence.
    for e in [
        RequestError::Cancelled,
        RequestError::Failed("x".into()),
        RequestError::SetupBusy,
    ] {
        assert_eq!(
            outcome(&Err(e.clone()), OutOfDate, HelperState::Off),
            Outcome::Decline(e.to_string()),
            "{e:?}"
        );
    }
    // Another request's prompt: nothing started, nothing recorded.
    assert_eq!(
        outcome(&Err(RequestError::Busy), OutOfDate, HelperState::Off),
        Outcome::Skip
    );
}

fn found(registered_for: Option<&str>, installed: bool, same: Option<bool>) -> Found {
    Found {
        registration: registered_for.map(|client| Registration {
            client_image: client.into(),
            sid: SID.into(),
        }),
        installed,
        same,
    }
}

#[test]
fn what_was_found_becomes_the_facts() {
    let me = r"C:\dbb-test\a\dbb-shell.exe";
    let f = facts_from(&found(Some(me), true, Some(true)), Some(me), true, false);
    assert!(f.installed && f.protocol_current && !f.fullscreen);
    assert_eq!((f.bytes_equal, f.client_matches), (Some(true), Some(true)));
    assert_eq!((f.shipped, f.declined), (None, None), "hashed later");

    // Registered for another dbb-shell.exe, and the copy differs.
    let other = facts_from(
        &found(Some(r"C:\dbb-test\b\dbb-shell.exe"), true, Some(false)),
        Some(me),
        false,
        true,
    );
    assert_eq!(
        (other.bytes_equal, other.client_matches),
        (Some(false), Some(false))
    );
    assert!(!other.protocol_current && other.fullscreen);
}

#[test]
fn without_a_registration_or_a_copy_it_is_not_installed_and_the_client_is_unknown() {
    let f = facts_from(
        &found(None, true, Some(true)),
        Some("C:\\x\\dbb-shell.exe"),
        true,
        false,
    );
    assert!(!f.installed, "a copy without a registration is not set up");
    assert_eq!(f.client_matches, None);
    // A registration whose copy is gone.
    let gone = facts_from(
        &found(Some("C:\\x\\dbb-shell.exe"), false, None),
        None,
        true,
        false,
    );
    assert!(!gone.installed);
    assert_eq!((gone.bytes_equal, gone.client_matches), (None, None));
}
