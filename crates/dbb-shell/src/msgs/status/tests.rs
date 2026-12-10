use super::*;

#[test]
fn the_three_messages_are_in_the_msgs_block_and_listed() {
    let ids = [
        ("WM_APP_KEYBOARD", WM_APP_KEYBOARD, 0x1B),
        ("WM_APP_BLUETOOTH", WM_APP_BLUETOOTH, 0x1C),
        ("WM_APP_STATS", WM_APP_STATS, 0x1D),
    ];
    for (name, id, offset) in ids {
        assert_eq!(id, WM_APP + offset, "{name}");
        assert!(
            crate::msgs::APP_MESSAGES
                .iter()
                .any(|&(n, v)| n == name && v == id),
            "{name} is in APP_MESSAGES"
        );
    }
}

/// A post that fails clears the one-in-flight flag; one that is set stays set and posts nothing; the handler's `take_*`
/// clears it. No app window exists in a test, so no post can succeed.
fn flag_rules(post: fn(), take: fn(), flag: &AtomicBool) {
    post();
    assert!(!flag.load(Ordering::Acquire), "a message never sent");
    flag.store(true, Ordering::Release);
    post();
    assert!(
        flag.load(Ordering::Acquire),
        "a queued one is not posted again"
    );
    take();
    assert!(!flag.load(Ordering::Acquire), "the handler clears it first");
}

#[test]
fn each_message_has_one_in_flight_and_the_handler_takes_it_first() {
    flag_rules(post_keyboard, take_keyboard, &KEYBOARD_PENDING);
    flag_rules(post_bluetooth, take_bluetooth, &BLUETOOTH_PENDING);
    flag_rules(post_stats, take_stats, &STATS_PENDING);
}
