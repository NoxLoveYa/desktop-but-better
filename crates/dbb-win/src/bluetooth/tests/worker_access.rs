//! What the worker does with the permission to switch the radio: asked for when the popover opens, not at the bind.

use super::super::worker::Bind;
use super::worker::{fresh, run_fake, Fake, FAST};
use super::*;

#[test]
fn the_permission_is_asked_for_only_when_the_popover_opens() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let script = vec![vec![Job::Refresh], vec![Job::PopoverOpen], vec![Job::Stop]];
    let (mut fake, queue) = Fake::new(script);
    fake.binds.push_back(Bind::Ready(Access::Unknown));
    let (fake, announced) = run_fake(fake, &queue, FAST, None);
    let at = |what: &str| fake.log.iter().position(|l| l == what).unwrap();
    assert_eq!(fake.count("access"), 1);
    assert!(at("bind") < at("access"), "not at the bind");
    assert_eq!(announced.last().map(|s| s.access), Some(Access::Allowed));
    assert_eq!(announced[0].access, Access::Unknown, "until it is asked");
}

#[test]
fn a_bar_with_no_popover_never_asks_for_the_permission() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let (mut fake, queue) = Fake::new(vec![vec![Job::Refresh], vec![Job::Stop]]);
    fake.binds.push_back(Bind::Ready(Access::Unknown));
    let (fake, _) = run_fake(fake, &queue, FAST, None);
    assert_eq!(fake.count("access"), 0);
}

#[test]
fn an_unknown_answer_is_not_asked_again_until_the_popover_opens_anew() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let script = vec![
        vec![Job::PopoverOpen],
        vec![Job::Refresh],
        vec![Job::Refresh],
        vec![Job::PopoverClosed],
        vec![Job::PopoverOpen],
        vec![Job::Stop],
    ];
    let (mut fake, queue) = Fake::new(script);
    fake.binds.push_back(Bind::Ready(Access::Unknown));
    fake.access = Access::Unknown;
    let (fake, _) = run_fake(fake, &queue, FAST, None);
    assert_eq!(fake.count("access"), 2, "once per open");
}

#[test]
fn a_known_permission_is_not_asked_for_again() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let (fake, queue) = Fake::new(vec![vec![Job::PopoverOpen], vec![Job::Stop]]);
    let (fake, _) = run_fake(fake, &queue, FAST, None);
    assert_eq!(fake.count("access"), 0, "the bind already brought it");
}
