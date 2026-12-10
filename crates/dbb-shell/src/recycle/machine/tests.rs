use super::*;

fn bin(items: i64) -> BinState {
    BinState {
        items,
        bytes: items * 100,
    }
}

#[test]
fn the_start_asks_for_one_query_and_nothing_else() {
    let mut m = Machine::default();
    assert_eq!(
        m.ask(),
        Out {
            timer: Timer::Keep,
            query: true
        }
    );
    assert!(!m.is_full(), "empty until the first answer");
    assert_eq!(m.items(), 0);
}

#[test]
fn a_notification_only_arms_the_timer_and_the_timer_asks_once() {
    let mut m = Machine::default();
    m.ask();
    m.answered(Ok(bin(0)));
    let arm = Out {
        timer: Timer::Arm,
        query: false,
    };
    assert_eq!(m.notified(), arm);
    // A burst restarts the timer; no query yet.
    assert_eq!(m.notified(), arm);
    assert!(m.is_armed());
    assert_eq!(
        m.settled(),
        Out {
            timer: Timer::Cancel,
            query: true
        }
    );
    assert!(!m.is_armed());
    // A timer that fires with nothing armed does nothing (a stale `WM_TIMER`).
    assert_eq!(
        m.settled(),
        Out {
            timer: Timer::Keep,
            query: false
        }
    );
}

#[test]
fn an_answer_turns_the_icon_only_when_the_bin_goes_from_empty_to_full_or_back() {
    let mut m = Machine::default();
    m.ask();
    let a = m.answered(Ok(bin(0)));
    assert!(
        !a.icon_changed && a.state_changed,
        "the first answer: still the empty icon"
    );
    m.ask();
    let a = m.answered(Ok(bin(3)));
    assert!(a.icon_changed && a.state_changed);
    assert!(m.is_full());
    assert_eq!(m.items(), 3);
    m.ask();
    let a = m.answered(Ok(bin(5)));
    assert!(
        !a.icon_changed && a.state_changed,
        "more items, the same icon"
    );
    m.ask();
    let a = m.answered(Ok(bin(5)));
    assert!(!a.icon_changed && !a.state_changed);
    m.ask();
    let a = m.answered(Ok(bin(0)));
    assert!(a.icon_changed);
    assert!(!m.is_full());
}

#[test]
fn a_failed_query_keeps_the_last_state() {
    let mut m = Machine::default();
    m.ask();
    m.answered(Ok(bin(2)));
    m.ask();
    let a = m.answered(Err(()));
    assert!(!a.icon_changed && !a.state_changed);
    assert!(m.is_full());
    assert_eq!(m.items(), 2);
}

#[test]
fn a_change_during_a_query_asks_again_when_it_ends_and_never_twice_at_once() {
    let mut m = Machine::default();
    assert!(m.ask().query);
    // The settle timer fires and the extra trigger comes while the first query still runs.
    m.notified();
    assert_eq!(
        m.settled(),
        Out {
            timer: Timer::Cancel,
            query: false
        }
    );
    assert!(!m.ask().query);
    let a = m.answered(Ok(bin(1)));
    assert_eq!(
        a.out,
        Out {
            timer: Timer::Keep,
            query: true
        },
        "one more, for the change it missed"
    );
    // The second answer has nothing waiting behind it.
    assert_eq!(
        m.answered(Ok(bin(1))).out,
        Out {
            timer: Timer::Keep,
            query: false
        }
    );
    assert!(m.ask().query, "idle again: the next ask goes");
}

#[test]
fn an_error_with_a_change_waiting_still_asks_again_once() {
    let mut m = Machine::default();
    m.ask();
    m.ask();
    assert!(m.answered(Err(())).out.query);
    assert!(!m.answered(Err(())).out.query);
}
