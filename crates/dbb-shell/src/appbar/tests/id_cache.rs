use super::*;

#[test]
fn the_explorer_id_is_looked_up_once_while_its_window_stands() {
    let mut cache = IdCache::new();
    let mut lookups = 0;
    let explorer = id(0x30a2c, 0x8ef8);
    for _ in 0..5 {
        let got = cache.get(
            |_| true,
            || {
                lookups += 1;
                explorer
            },
        );
        assert_eq!(got, explorer);
    }
    assert_eq!(lookups, 1, "four of five calls come from the cache");
}

#[test]
fn a_dead_or_replaced_explorer_window_is_looked_up_again() {
    let old = id(0x30a2c, 0x8ef8);
    let new = id(0x77, 0x1234);
    let mut cache = IdCache::new();
    cache.get(|_| true, || old);
    // The cached window is gone (explorer restarted): the new lookup is kept.
    assert_eq!(cache.get(|_| false, || new), new);
    assert_eq!(
        cache.get(|e| Some(e) == new, || panic!("the new window stands")),
        new
    );
    // Explorer has no window now: nothing is cached, the next call looks again.
    assert_eq!(cache.get(|_| false, || None), None);
    assert_eq!(
        cache.get(|_| panic!("nothing is cached to check"), || old),
        old
    );
}

#[test]
fn taskbar_created_looks_explorer_up_again_even_when_the_cached_window_stands() {
    let mut cache = IdCache::new();
    cache.get(|_| true, || id(1, 2));
    assert_eq!(cache.refresh(|| id(3, 4)), id(3, 4));
    assert_eq!(cache.get(|_| true, || panic!("kept")), id(3, 4));
}
