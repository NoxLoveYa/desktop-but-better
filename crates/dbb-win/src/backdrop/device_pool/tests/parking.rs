use super::*;

#[test]
fn a_parked_value_is_taken_by_its_adapter_only_and_once() {
    let mut pool = Pool::new();
    let t0 = Instant::now();
    assert!(pool.park(A, 10, t0).is_none());
    assert_eq!(pool.take(B, |_| true), (None, vec![]));
    assert_eq!(pool.take(A, |_| true), (Some(10), vec![]));
    assert_eq!(pool.take(A, |_| true), (None, vec![]));
}

#[test]
fn a_value_that_is_not_usable_is_given_back_to_be_released_and_the_next_is_tried() {
    let mut pool = Pool::new();
    let t0 = Instant::now();
    pool.park(A, 1, t0);
    pool.park(A, 2, t0);
    let (found, rejected) = pool.take(A, |v| *v == 2);
    assert_eq!(found, Some(2));
    assert_eq!(rejected, vec![1], "the value tried first was refused");
    assert_eq!(pool.take(A, |_| true), (None, vec![]));
}

#[test]
fn only_so_many_values_are_parked() {
    let mut pool = Pool::new();
    let t0 = Instant::now();
    for i in 0..MAX_PARKED {
        assert!(pool.park(A, i, t0).is_none());
    }
    assert_eq!(pool.park(A, 99, t0), Some(99));
}

#[test]
fn a_value_is_released_when_its_time_is_up_and_not_before() {
    let mut pool = Pool::new();
    let t0 = Instant::now();
    pool.park(A, 1, t0);
    pool.park(A, 2, t0 + Duration::from_secs(30));
    assert!(pool
        .expire(t0 + KEEP - Duration::from_millis(1), KEEP)
        .is_empty());
    assert_eq!(pool.expire(t0 + KEEP, KEEP), vec![1]);
    assert_eq!(
        pool.expire(t0 + KEEP + Duration::from_secs(30), KEEP),
        vec![2]
    );
    assert!(pool.parked.is_empty());
    assert_eq!(pool.oldest(), None);
    pool.park(A, 3, t0 + Duration::from_secs(5));
    pool.park(A, 4, t0 + Duration::from_secs(2));
    assert_eq!(pool.oldest(), Some(t0 + Duration::from_secs(2)));
}

/// A device that counts its releases.
struct Fake {
    removed: bool,
    idle: bool,
    released: Arc<AtomicUsize>,
}

impl Fake {
    fn new(removed: bool, idle: bool, released: &Arc<AtomicUsize>) -> Self {
        Self {
            removed,
            idle,
            released: released.clone(),
        }
    }
}

impl Device for Fake {
    fn removed(&self) -> bool {
        self.removed
    }
    fn idle(&self) -> bool {
        self.idle
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.released.fetch_add(1, Ordering::SeqCst);
    }
}

const LONG: Duration = Duration::from_secs(3600);

#[test]
fn a_removed_or_unfinished_device_is_released_instead_of_handed_out() {
    static SHARED: Shared<Fake> = Shared::new();
    let released = Arc::new(AtomicUsize::new(0));
    let now = Instant::now();
    // Parked while removed: released at once, never pooled.
    park_into(&SHARED, LONG, A, Fake::new(true, true, &released), now);
    assert_eq!(released.load(Ordering::SeqCst), 1);
    assert!(lock(&SHARED.state).pool.parked.is_empty());
    // A stuck queue is refused by `take` and released; the idle one parked after it is handed out.
    park_into(&SHARED, LONG, A, Fake::new(false, false, &released), now);
    park_into(&SHARED, LONG, A, Fake::new(false, true, &released), now);
    park_into(&SHARED, LONG, A, Fake::new(true, true, &released), now);
    assert_eq!(
        released.load(Ordering::SeqCst),
        2,
        "the removed one was refused at the park"
    );
    let (got, rejected) = take_from(&SHARED, A);
    let got = got.expect("the idle live device is found");
    assert!(got.idle && !got.removed);
    assert_eq!(
        released.load(Ordering::SeqCst),
        2,
        "the stuck one is handed back, not released under the pool's lock"
    );
    assert_eq!(rejected.len(), 1);
    drop(rejected);
    assert_eq!(
        released.load(Ordering::SeqCst),
        3,
        "the stuck one was released by the caller"
    );
    assert!(take_from(&SHARED, A).0.is_none());
    drop(got);
}

#[test]
fn the_release_thread_empties_the_pool_ends_and_may_start_again() {
    static SHARED: Shared<Fake> = Shared::new();
    let released = Arc::new(AtomicUsize::new(0));
    let keep = Duration::from_millis(20);
    for round in 1..=2 {
        park_into(
            &SHARED,
            keep,
            A,
            Fake::new(false, true, &released),
            Instant::now(),
        );
        park_into(
            &SHARED,
            keep,
            B,
            Fake::new(false, true, &released),
            Instant::now(),
        );
        assert_eq!(released.load(Ordering::SeqCst), (round - 1) * 2);
        let deadline = Instant::now() + Duration::from_secs(10);
        while lock(&SHARED.state).reaper {
            assert!(Instant::now() < deadline, "the release thread did not end");
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            released.load(Ordering::SeqCst),
            round * 2,
            "both devices were released"
        );
        assert!(lock(&SHARED.state).pool.parked.is_empty());
    }
}
