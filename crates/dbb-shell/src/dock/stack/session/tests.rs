use super::*;

fn session() -> Session {
    Session::new(
        0,
        PathBuf::from(r"C:\Users\x\Downloads"),
        "Downloads".into(),
        7,
    )
}

#[test]
fn a_session_starts_asked_and_watches_nothing_until_the_popover_is_up() {
    let mut s = session();
    assert!(!s.watches());
    // The app has not opened it yet: late, not gone.
    assert_eq!(s.observe(false, false), Observed::Same);
    assert!(!s.watches());
    assert_eq!(s.observe(true, true), Observed::Opened);
    assert!(
        s.watches(),
        "the folder is watched while the popover is open"
    );
    assert_eq!(
        s.observe(true, false),
        Observed::Same,
        "nothing changes while it stays up"
    );
}

#[test]
fn an_open_popover_that_is_gone_ends_the_session_and_the_watch() {
    let mut s = session();
    s.observe(true, true);
    assert_eq!(s.observe(false, false), Observed::Closed);
}

#[test]
fn a_popover_that_never_came_ends_the_session_so_the_dock_is_not_held_for_good() {
    let mut s = session();
    assert_eq!(
        s.observe(false, true),
        Observed::Closed,
        "the app tried and it is not there"
    );
}

#[test]
fn a_popover_open_before_the_attempt_is_reported_counts_as_opened_not_failed() {
    let mut s = session();
    assert_eq!(s.observe(true, true), Observed::Opened);
}

#[test]
fn a_listing_goes_to_the_popover_however_far_it_got() {
    let mut s = session();
    // Before the popover exists it opens with the listing.
    assert_eq!(s.deliver(7, false), Delivery::Resubmit);
    // Open, but this session has not looked yet.
    assert_eq!(s.deliver(7, true), Delivery::Update);
    s.observe(true, true);
    assert_eq!(s.deliver(7, true), Delivery::Update);
    // Closed meanwhile: nobody waits.
    assert_eq!(s.deliver(7, false), Delivery::Drop);
}

#[test]
fn only_the_latest_listing_counts() {
    let mut s = session();
    s.observe(true, true);
    s.relist(8);
    assert_eq!(s.ticket(), 8);
    assert_eq!(
        s.deliver(7, true),
        Delivery::Drop,
        "the older answer is stale"
    );
    assert_eq!(s.deliver(8, true), Delivery::Update);
    assert_eq!(
        s.deliver(9, true),
        Delivery::Drop,
        "a ticket from another session"
    );
}
