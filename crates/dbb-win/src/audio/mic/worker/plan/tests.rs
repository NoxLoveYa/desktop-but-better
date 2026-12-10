use std::cell::Cell;

use super::*;

fn ids(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

fn process(pid: u32, image: &str) -> Process {
    Process {
        pid,
        image: Some(image.into()),
        aumid: None,
    }
}

#[test]
fn an_unchanged_listing_touches_nothing() {
    let have = ids(&["a", "b"]);
    assert_eq!(plan(&have, &have), Plan::default());
    assert_eq!(plan::<String>(&[], &[]), Plan::default());
}

#[test]
fn a_new_session_is_the_only_one_added() {
    let p = plan(&ids(&["a", "b"]), &ids(&["a", "c", "b"]));
    assert_eq!(
        p,
        Plan {
            drop: vec![],
            add: vec![1]
        }
    );
}

#[test]
fn a_disconnected_session_is_the_only_one_dropped() {
    let p = plan(&ids(&["a", "b", "c"]), &ids(&["a", "c"]));
    assert_eq!(
        p,
        Plan {
            drop: vec![1],
            add: vec![]
        }
    );
}

#[test]
fn one_session_out_and_another_in_is_one_drop_and_one_add() {
    let p = plan(&ids(&["a", "b"]), &ids(&["b", "c"]));
    assert_eq!(
        p,
        Plan {
            drop: vec![0],
            add: vec![1]
        }
    );
}

#[test]
fn the_first_listing_adds_everything() {
    let p = plan(&[], &ids(&["a", "b"]));
    assert_eq!(
        p,
        Plan {
            drop: vec![],
            add: vec![0, 1]
        }
    );
}

#[test]
fn a_process_is_looked_up_once_per_creation_time() {
    let calls = Cell::new(0);
    let lookup = |pid| {
        calls.set(calls.get() + 1);
        process(pid, r"C:\Apps\Discord.exe")
    };
    let mut cache = ProcessCache::default();
    let first = cache.get(10, Some(100), lookup);
    let again = cache.get(10, Some(100), lookup);
    assert_eq!(first, again);
    assert_eq!(calls.get(), 1, "the second ask came from the cache");
}

#[test]
fn a_reused_pid_is_looked_up_again() {
    let calls = Cell::new(0);
    let lookup = |pid| {
        calls.set(calls.get() + 1);
        process(pid, &format!("run{}.exe", calls.get()))
    };
    let mut cache = ProcessCache::default();
    let old = cache.get(10, Some(100), lookup);
    let young = cache.get(10, Some(200), lookup);
    assert_eq!(calls.get(), 2);
    assert_ne!(old.image, young.image, "the younger process is a new one");
    cache.get(10, Some(200), lookup);
    assert_eq!(calls.get(), 2, "and it is kept now");
}

#[test]
fn a_process_without_a_creation_time_is_never_kept() {
    let calls = Cell::new(0);
    let lookup = |pid| {
        calls.set(calls.get() + 1);
        process(pid, "x.exe")
    };
    let mut cache = ProcessCache::default();
    cache.get(10, None, lookup);
    cache.get(10, None, lookup);
    assert_eq!(calls.get(), 2);
}

#[test]
fn the_cache_starts_over_at_its_limit() {
    let mut cache = ProcessCache::default();
    for pid in 0..ProcessCache::MAX as u32 {
        cache.get(pid, Some(1), |p| process(p, "x.exe"));
    }
    assert_eq!(cache.0.len(), ProcessCache::MAX);
    cache.get(1000, Some(1), |p| process(p, "x.exe"));
    assert_eq!(cache.0.len(), 1);
}

#[test]
fn a_disconnect_lets_go_of_the_watch_of_that_key_only() {
    assert_eq!(forget(&ids(&["a", "b", "c"]), &"b".to_string()), vec![1]);
    assert_eq!(forget(&ids(&["a"]), &"z".to_string()), Vec::<usize>::new());
}

#[test]
fn a_new_session_under_the_key_of_a_disconnected_one_is_watched_afresh() {
    // `k` disconnected and a new session came under the same key: with the dead watch kept, the plan would see no
    // difference and the new session would never be watched.
    let have = ids(&["a", "k"]);
    let now = ids(&["a", "k"]);
    assert_eq!(plan(&have, &now), Plan::default(), "the bug: no difference");
    let dropped = forget(&have, &"k".to_string());
    let kept: Vec<String> = have
        .iter()
        .enumerate()
        .filter(|(i, _)| !dropped.contains(i))
        .map(|(_, k)| k.clone())
        .collect();
    assert_eq!(
        plan(&kept, &now),
        Plan {
            drop: vec![],
            add: vec![1]
        }
    );
}

#[test]
fn a_session_with_an_unreadable_id_is_skipped_and_the_others_are_kept() {
    let listing = vec![
        (Some("a".to_string()), 1),
        (None, 2),
        (Some("c".to_string()), 3),
    ];
    let mut skipped = Vec::new();
    let kept = keyed(listing, |item| skipped.push(*item));
    assert_eq!(kept, vec![("a".to_string(), 1), ("c".to_string(), 3)]);
    assert_eq!(skipped, vec![2]);
}
