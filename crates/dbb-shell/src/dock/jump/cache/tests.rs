use super::*;

fn stamp(automatic: u64, custom: u64) -> Stamp {
    Stamp {
        automatic: Some(automatic),
        custom: Some(custom),
    }
}

#[test]
fn same_write_times_hit() {
    let mut cache = Cache::default();
    cache.put("App.Id", stamp(1, 2), Arc::new(7));
    assert_eq!(cache.get("App.Id", stamp(1, 2)).as_deref(), Some(&7));
}

#[test]
fn another_write_time_misses_and_drops_the_entry() {
    let mut cache = Cache::default();
    cache.put("App.Id", stamp(1, 2), Arc::new(7));
    assert!(cache.get("App.Id", stamp(1, 3)).is_none());
    assert_eq!(cache.len(), 0);
    assert!(cache.get("App.Id", stamp(1, 2)).is_none());
}

#[test]
fn a_file_that_appears_or_goes_is_a_change() {
    let mut cache = Cache::default();
    let only_auto = Stamp {
        automatic: Some(1),
        custom: None,
    };
    cache.put("App.Id", only_auto, Arc::new(1));
    assert!(cache.get("App.Id", stamp(1, 2)).is_none());
}

#[test]
fn the_id_ignores_case() {
    let mut cache = Cache::default();
    cache.put("App.Id", stamp(1, 1), Arc::new(1));
    assert!(cache.get("APP.ID", stamp(1, 1)).is_some());
    cache.put("app.id", stamp(2, 2), Arc::new(2));
    assert_eq!(cache.len(), 1);
}

#[test]
fn put_replaces_the_entry_of_the_id() {
    let mut cache = Cache::default();
    cache.put("a", stamp(1, 1), Arc::new(1));
    cache.put("a", stamp(2, 2), Arc::new(2));
    assert_eq!(cache.len(), 1);
    assert_eq!(cache.get("a", stamp(2, 2)).as_deref(), Some(&2));
}

#[test]
fn remove_drops_the_entry() {
    let mut cache = Cache::default();
    cache.put("a", stamp(1, 1), Arc::new(1));
    cache.remove("A");
    assert!(cache.get("a", stamp(1, 1)).is_none());
}

#[test]
fn at_most_32_ids_least_recently_used_first() {
    let mut cache = Cache::default();
    for i in 0..CAPACITY {
        cache.put(&format!("id{i}"), stamp(1, 1), Arc::new(i));
    }
    assert_eq!(cache.len(), CAPACITY);
    // id0 is the oldest, but a hit makes it the newest; id1 is now the one that goes.
    assert!(cache.get("id0", stamp(1, 1)).is_some());
    cache.put("extra", stamp(1, 1), Arc::new(99));
    assert_eq!(cache.len(), CAPACITY);
    assert!(cache.get("id1", stamp(1, 1)).is_none());
    assert!(cache.get("id0", stamp(1, 1)).is_some());
    assert!(cache.get("extra", stamp(1, 1)).is_some());
    assert!(cache.get("id2", stamp(1, 1)).is_some());
}
