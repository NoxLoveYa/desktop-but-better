use super::*;

#[test]
fn steps_add_up_by_name_and_list_the_longest_first() {
    let t0 = Instant::now();
    let at = |ms: u64| t0 + Duration::from_millis(ms);
    let mut s = Steps::new(t0);
    s.step("a", at(10));
    s.step("b", at(310));
    s.step("a", at(330));
    assert_eq!(s.steps.len(), 2);
    assert_eq!(s.describe(), "b 300.0 ms, a 30.0 ms");
}

#[test]
fn too_many_names_are_folded_into_the_last() {
    let t0 = Instant::now();
    let names: [&'static str; MAX_STEPS + 1] =
        std::array::from_fn(|i| Box::leak(format!("s{i}").into_boxed_str()) as &'static str);
    let mut s = Steps::new(t0);
    for (i, n) in names.iter().enumerate() {
        s.step(n, t0 + Duration::from_millis(i as u64 + 1));
    }
    assert_eq!(s.steps.len(), MAX_STEPS);
    assert_eq!(s.steps[MAX_STEPS - 1].1, Duration::from_millis(2));
}

#[test]
fn a_step_outside_a_handler_is_ignored_and_a_fast_handler_logs_nothing() {
    step("nothing");
    end_steps(|| panic!("no handler is being timed"));
    begin_steps();
    step("quick");
    // Under the limit: the name is never built.
    end_steps(|| panic!("a fast handler is not named"));
    assert!(STEPS.with(|s| s.borrow().is_none()));
}
