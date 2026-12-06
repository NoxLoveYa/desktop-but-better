use super::*;

#[test]
fn a_raise_that_worked_is_done() {
    for way in [Way::Plain, Way::Attached, Way::AttachedTarget, Way::Raised] {
        assert_eq!(after_first_raise(way, true, true), Next::Done, "{way:?}");
    }
}

#[test]
fn the_order_is_plain_attach_retry_then_the_z_order() {
    // Way::Failed is what the plain call and the attach path (the target's thread, never a fullscreen app's) leave.
    // A caller with the retry (dock click, switcher): the retry comes before the z-order raise.
    assert_eq!(after_first_raise(Way::Failed, true, true), Next::Retry);
    // A caller without it (menu rows, media popover): the z-order raise comes at once.
    assert_eq!(after_first_raise(Way::Failed, false, true), Next::ZOrder);
}

#[test]
fn the_z_order_raise_needs_the_input_to_be_the_one_that_entitles_us() {
    // The user typed elsewhere meanwhile: Windows' own flash is left to say it.
    assert_eq!(after_first_raise(Way::Failed, false, false), Next::Done);
}

#[test]
fn a_minimised_window_is_restored_without_activation_before_it_is_raised() {
    assert!(plan(true, 0).restore);
    assert!(
        !plan(false, 0).restore,
        "a window on the screen is not restored"
    );
}

#[test]
fn a_normal_window_stays_normal_and_a_topmost_one_stays_topmost() {
    assert_eq!(plan(false, 0).insert, Insert::Top);
    assert_eq!(plan(false, WS_EX_TOPMOST.0 | 0x80).insert, Insert::Topmost);
    assert_eq!(
        plan(true, 0x80).insert,
        Insert::Top,
        "other extended styles change nothing"
    );
}

#[test]
fn the_log_names_the_fallback_and_what_it_did() {
    let s = describe(&[Done {
        plan: plan(true, 0),
        restored: Some(true),
        placed: true,
    }]);
    assert_eq!(
        s,
        "z-order raise without activation (Top, restored without activation: queued): queued"
    );
    let topmost = describe(&[Done {
        plan: plan(false, WS_EX_TOPMOST.0),
        restored: None,
        placed: false,
    }]);
    assert_eq!(
        topmost,
        "z-order raise without activation (Topmost): refused"
    );
}
