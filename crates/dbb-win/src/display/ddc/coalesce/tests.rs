use super::*;

fn ms(base: Instant, n: u64) -> Instant {
    base + Duration::from_millis(n)
}

#[test]
fn idle_without_a_value() {
    let t0 = Instant::now();
    let mut c = Coalescer::default();
    assert_eq!(c.take(t0), Take::Idle);
    c.done(t0);
    assert_eq!(c.take(ms(t0, 500)), Take::Idle);
}

#[test]
fn first_command_goes_at_once() {
    let t0 = Instant::now();
    let mut c = Coalescer::default();
    c.offer(40);
    assert_eq!(c.take(t0), Take::Send(40));
    assert_eq!(c.take(t0), Take::Idle);
}

#[test]
fn a_burst_keeps_the_last_value() {
    let t0 = Instant::now();
    let mut c = Coalescer::default();
    for p in [10, 20, 30, 70, 55] {
        c.offer(p);
    }
    assert_eq!(c.take(t0), Take::Send(55));
    assert_eq!(c.take(t0), Take::Idle);
}

#[test]
fn the_gap_holds_from_the_end_of_a_command() {
    let t0 = Instant::now();
    let mut c = Coalescer::default();
    c.offer(10);
    assert_eq!(c.take(t0), Take::Send(10));
    // The command took 50 ms; the next must wait until 50 ms after its end.
    c.done(ms(t0, 50));
    c.offer(20);
    assert_eq!(c.take(ms(t0, 60)), Take::WaitUntil(ms(t0, 100)));
    c.offer(25);
    assert_eq!(c.take(ms(t0, 99)), Take::WaitUntil(ms(t0, 100)));
    assert_eq!(c.take(ms(t0, 100)), Take::Send(25));
}

#[test]
fn a_drag_sends_at_most_one_command_per_gap_and_ends_on_the_last_value() {
    let t0 = Instant::now();
    let mut c = Coalescer::default();
    let (mut now, mut sent) = (0u64, Vec::new());
    // A value every 5 ms for 300 ms (the clock ticks in 5 ms steps); each command takes 50 ms.
    let (mut next_offer, mut offered) = (0u64, 0u8);
    while now < 600 {
        while next_offer <= now && next_offer < 300 {
            offered = (next_offer / 5) as u8;
            c.offer(offered);
            next_offer += 5;
        }
        match c.take(ms(t0, now)) {
            Take::Send(p) => {
                sent.push((now, p));
                now += 50;
                c.done(ms(t0, now));
            }
            Take::WaitUntil(_) | Take::Idle => now += 5,
        }
    }
    assert_eq!(sent.last().map(|&(_, p)| p), Some(offered));
    for pair in sent.windows(2) {
        assert!(pair[1].0 - pair[0].0 >= 100, "{sent:?}");
    }
}

#[test]
fn clear_drops_the_waiting_value() {
    let t0 = Instant::now();
    let mut c = Coalescer::default();
    c.offer(80);
    c.clear();
    assert_eq!(c.take(t0), Take::Idle);
}
