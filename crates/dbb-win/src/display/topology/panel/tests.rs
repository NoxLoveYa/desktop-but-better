use super::*;

fn holder() -> (Holder, Arc<Shared>) {
    let shared = Shared::new();
    let notify: Notify = Arc::new(|| {});
    (Holder::with_shared(Arc::clone(&shared), notify), shared)
}

#[test]
fn a_write_without_a_panel_empties_the_mailbox_so_the_slider_is_not_dead() {
    let (mut holder, shared) = holder();
    // The UI offered 30 and sent a `Job::Write`; the worker has no panel.
    assert!(shared.offer(30));
    assert!(!holder.run(Job::Write), "no event query runs");
    // The next offer asks for a job again, as it must.
    assert!(shared.offer(40));
}

#[test]
fn a_job_that_is_not_a_panel_job_leaves_the_mailbox_alone() {
    let (mut holder, shared) = holder();
    assert!(shared.offer(30));
    holder.run(Job::Validate);
    holder.run(Job::Watch(true));
    assert!(!shared.offer(40), "the value still waits");
}

#[test]
fn watching_without_a_panel_does_not_hold_the_worker() {
    let (mut holder, _) = holder();
    assert!(!holder.run(Job::Watch(true)));
    assert!(
        holder.watching,
        "remembered for the panel a later read opens"
    );
}
