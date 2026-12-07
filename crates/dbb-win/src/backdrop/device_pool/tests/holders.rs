use super::*;

/// A handle to a fake device `id`.
#[derive(Clone, Debug)]
struct Dev {
    id: u32,
    removed: bool,
}

impl Handle for Dev {
    fn same(&self, other: &Self) -> bool {
        self.id == other.id
    }
    fn removed(&self) -> bool {
        self.removed
    }
}

fn dev(id: u32) -> Dev {
    Dev { id, removed: false }
}

/// A holder that counts the removals it was told of.
#[derive(Clone, Default)]
struct Flag(Arc<AtomicUsize>);

impl Flag {
    fn told(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

impl Notify for Flag {
    fn device_removed(&self, _reason: i32) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn mirrors_of_one_adapter_share_one_device_and_the_last_to_let_go_parks_it() {
    let mut reg = Registry::new();
    let sink = Flag::default();
    assert!(reg.lend(A, &sink).is_none(), "nothing is made yet");
    let first = reg.adopt(A, &dev(1), sink.clone());
    let (second, second_id) = reg.lend(A, &sink).expect("the device is lent");
    let (third, third_id) = reg.lend(A, &sink).expect("again");
    assert_eq!((second.id, third.id), (1, 1));
    assert!(
        first != second_id && second_id != third_id,
        "one number each"
    );
    assert!(reg.lend(B, &sink).is_none(), "another adapter has its own");
    assert!(
        reg.give_back(&dev(1), first).is_none(),
        "two mirrors still hold it"
    );
    assert!(reg.give_back(&dev(1), third_id).is_none());
    assert!(
        reg.give_back(&dev(1), second_id).is_some(),
        "the last holder parks it"
    );
    assert!(
        reg.lend(A, &sink).is_none(),
        "a parked device is not lent by the registry"
    );
}

#[test]
fn a_removed_device_is_not_lent_again_and_a_stranger_is_released() {
    let mut reg = Registry::new();
    let sink = Flag::default();
    let gone = reg.adopt(
        A,
        &Dev {
            id: 1,
            removed: true,
        },
        sink.clone(),
    );
    assert!(reg.lend(A, &sink).is_none());
    // The mirror that made another device after the refusal shares that one.
    reg.adopt(A, &dev(2), sink.clone());
    assert_eq!(reg.lend(A, &sink).map(|(d, _)| d.id), Some(2));
    assert!(
        reg.give_back(&dev(1), gone).is_some(),
        "the removed device's only holder lets go"
    );
    assert!(
        reg.give_back(&dev(99), 7).is_some(),
        "a device that was never registered is the caller's to park"
    );
}

#[test]
fn a_holder_that_is_not_one_does_not_release_the_device() {
    let mut reg = Registry::new();
    let sink = Flag::default();
    let holder = reg.adopt(A, &dev(1), sink);
    assert!(
        reg.give_back(&dev(1), holder + 100).is_none(),
        "a stranger lets go"
    );
    assert!(reg.lend(A, &Flag::default()).is_some(), "still registered");
}

#[test]
fn a_removed_device_flags_every_holder_of_that_device_and_no_other() {
    let mut reg = Registry::new();
    let (a, b, c, other) = (
        Flag::default(),
        Flag::default(),
        Flag::default(),
        Flag::default(),
    );
    reg.adopt(A, &dev(1), a.clone());
    reg.lend(A, &b).expect("lent");
    reg.adopt(B, &dev(2), other.clone());
    let (_, c_id) = reg.lend(A, &c).expect("lent");
    for sink in reg.holders_of(|d| d.id == 1) {
        sink.device_removed(0);
    }
    assert_eq!((a.told(), b.told(), c.told()), (1, 1, 1));
    assert_eq!(other.told(), 0, "another device's holder is not told");
    // A holder that let go is not told of what happens after.
    reg.give_back(&dev(1), c_id);
    for sink in reg.holders_of(|d| d.id == 1) {
        sink.device_removed(0);
    }
    assert_eq!((a.told(), b.told(), c.told()), (2, 2, 1));
}

#[test]
fn a_removal_sets_the_flag_of_the_source_and_wakes_its_owner() {
    use crate::backdrop::source::{SourceCounters, Wake};
    let counters = Arc::new(SourceCounters::default());
    let woken = Arc::new(AtomicUsize::new(0));
    let w = woken.clone();
    let removal = Removal::new(
        counters.clone(),
        Wake::new(move || {
            w.fetch_add(1, Ordering::SeqCst);
        }),
    );
    assert!(!counters.is_closed());
    removal.device_removed(0x887A_0006_u32 as i32);
    assert!(counters.is_closed(), "handled like a closed capture");
    assert_eq!(
        counters.removed_reason.load(Ordering::Acquire),
        0x887A_0006_u32 as i32,
        "the owner learns why"
    );
    assert_eq!(woken.load(Ordering::SeqCst), 1);
    // A new session forgets it.
    counters.reset_closed();
    assert!(!counters.is_closed());
}

type Reg = Mutex<Registry<Dev, Flag>>;

/// What `n` starts that run together get from a registry where nobody holds a device: how many were told to make it,
/// and the ids of the devices lent.
fn start_together(
    reg: &'static Reg,
    made: &'static Condvar,
    n: usize,
    fail_first: bool,
) -> (usize, Vec<u32>) {
    let makers = Arc::new(AtomicUsize::new(0));
    let threads: Vec<_> = (0..n)
        .map(|_| {
            let makers = makers.clone();
            thread::spawn(move || {
                let sink = Flag::default();
                match lend_or_claim(reg, made, A, &sink, || None, || false, MAKE_WAIT) {
                    Claimed::Lent(d, _) => Some(d.id),
                    Claimed::Make { claimed } => {
                        assert!(claimed, "nobody waits out the cap here");
                        let k = makers.fetch_add(1, Ordering::SeqCst);
                        // Making a device takes the driver a while.
                        thread::sleep(Duration::from_millis(100));
                        if fail_first && k == 0 {
                            abandon_making(reg, made, A, claimed);
                            return None;
                        }
                        finish_making(reg, made, A, claimed, &dev(7), sink);
                        Some(7)
                    }
                    Claimed::Cancelled => panic!("never cancelled"),
                }
            })
        })
        .collect();
    let lent = threads
        .into_iter()
        .filter_map(|t| t.join().expect("a start"))
        .collect();
    (makers.load(Ordering::SeqCst), lent)
}

#[test]
fn starts_that_run_together_make_one_device_and_the_others_borrow_it() {
    static REG: Reg = Mutex::new(Registry::new());
    static MADE: Condvar = Condvar::new();
    let (makers, lent) = start_together(&REG, &MADE, 6, false);
    assert_eq!(makers, 1, "one start makes the device");
    assert_eq!(lent, vec![7; 6], "every start has it");
    assert_eq!(lock(&REG).lent[0].holders.len(), 6);
    assert!(lock(&REG).making.is_empty(), "the claim ended");
}

#[test]
fn a_make_that_fails_hands_the_duty_to_the_next_start() {
    static REG: Reg = Mutex::new(Registry::new());
    static MADE: Condvar = Condvar::new();
    let (makers, lent) = start_together(&REG, &MADE, 4, true);
    assert_eq!(makers, 2, "the second start made it after the first failed");
    assert_eq!(lent, vec![7; 3], "the others have the device of the second");
    assert!(lock(&REG).making.is_empty());
}

#[test]
fn a_device_from_the_pool_is_lent_to_the_start_and_then_shared() {
    let reg: Reg = Mutex::new(Registry::new());
    let made = Condvar::new();
    let sink = Flag::default();
    let mut asked = 0;
    let Claimed::Lent(first, _) = lend_or_claim(
        &reg,
        &made,
        A,
        &sink,
        || {
            asked += 1;
            Some(dev(5))
        },
        || false,
        MAKE_WAIT,
    ) else {
        panic!("the pool had one");
    };
    assert_eq!((first.id, asked), (5, 1));
    let Claimed::Lent(second, _) = lend_or_claim(
        &reg,
        &made,
        A,
        &sink,
        || panic!("held already"),
        || false,
        MAKE_WAIT,
    ) else {
        panic!("held");
    };
    assert_eq!(second.id, 5);
    assert_eq!(lock(&reg).lent[0].holders.len(), 2);
}

#[test]
fn a_removal_that_fired_before_the_device_was_registered_is_told_to_its_first_holder() {
    let reg: Reg = Mutex::new(Registry::new());
    let made = Condvar::new();
    // The watch heard the removal while the device was not registered yet: nobody was there to tell.
    let sink = Flag::default();
    finish_making(
        &reg,
        &made,
        A,
        true,
        &Dev {
            id: 1,
            removed: true,
        },
        sink.clone(),
    );
    assert_eq!(sink.told(), 1, "found removed at the registration");
    // A device that lives tells nobody.
    let sink = Flag::default();
    finish_making(&reg, &made, B, true, &dev(2), sink.clone());
    assert_eq!(sink.told(), 0);
}

#[test]
fn a_start_that_gives_up_does_not_end_the_claim_of_the_start_that_is_still_making() {
    let reg: Reg = Mutex::new(Registry::new());
    let made = Condvar::new();
    let sink = Flag::default();
    let start = |patience| lend_or_claim(&reg, &made, A, &sink, || None, || false, patience);
    assert!(matches!(start(MAKE_WAIT), Claimed::Make { claimed: true }));
    let began = Instant::now();
    assert!(matches!(
        start(Duration::from_millis(30)),
        Claimed::Make { claimed: false }
    ));
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "waited out the cap"
    );
    // Its own attempt fails: the first maker's claim stays.
    abandon_making(&reg, &made, A, false);
    assert!(lock(&reg).making.contains(&A));
    // Or succeeds: the device is shared, the claim stays until the first maker is done.
    finish_making(&reg, &made, A, false, &dev(8), sink.clone());
    assert!(lock(&reg).making.contains(&A));
    finish_making(&reg, &made, A, true, &dev(7), sink.clone());
    assert!(lock(&reg).making.is_empty(), "the claim's owner ends it");
    // A claim that fails ends too (the next start makes the device).
    assert!(matches!(
        lend_or_claim(&reg, &made, B, &sink, || None, || false, MAKE_WAIT),
        Claimed::Make { claimed: true }
    ));
    abandon_making(&reg, &made, B, true);
    assert!(lock(&reg).making.is_empty());
}

#[test]
fn a_start_that_waits_for_another_starts_device_ends_when_it_is_cancelled() {
    use std::sync::atomic::AtomicBool;
    let reg: Reg = Mutex::new(Registry::new());
    let made = Condvar::new();
    let sink = Flag::default();
    let cancel = AtomicBool::new(false);
    // Another start is making the device.
    assert!(matches!(
        lend_or_claim(&reg, &made, A, &sink, || None, || false, MAKE_WAIT),
        Claimed::Make { claimed: true }
    ));
    let began = Instant::now();
    let got = thread::scope(|scope| {
        let waiting = scope.spawn(|| {
            lend_or_claim(
                &reg,
                &made,
                A,
                &sink,
                || None,
                || cancel.load(Ordering::Acquire),
                MAKE_WAIT,
            )
        });
        thread::sleep(Duration::from_millis(50));
        cancel.store(true, Ordering::Release);
        waiting.join().expect("the waiting start")
    });
    assert!(matches!(got, Claimed::Cancelled));
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "the wait ended in {:?}, not at the cap",
        began.elapsed()
    );
    assert!(
        lock(&reg).making.contains(&A),
        "the maker's claim is not touched"
    );
}
