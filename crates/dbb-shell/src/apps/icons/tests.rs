use std::time::{Duration, Instant};

use super::render::{icon_fallback_allowed, thumb_flags};
use super::worker::{settle, Deferred, Settled};
use super::*;

fn key(path: &str, px: u32) -> IconKey {
    IconKey::new(&Target::from_path(path), px).unwrap()
}

fn img(v: u8) -> IconImage {
    IconImage {
        w: 1,
        h: 1,
        rgba: vec![v; 4],
    }
}

#[test]
fn keys_ignore_case_and_arguments_but_not_size() {
    let a = Target {
        path: Some(r"C:\Apps\X.exe".into()),
        args: Some("--a".into()),
        ..Target::default()
    };
    let b = Target::from_path(r"c:\apps\x.EXE");
    assert_eq!(IconKey::new(&a, 56), IconKey::new(&b, 56));
    assert_ne!(IconKey::new(&a, 56), IconKey::new(&a, 84));
}

#[test]
fn the_aumid_names_the_icon_when_both_are_set() {
    let both = Target {
        aumid: Some("A!B".into()),
        path: Some("x.exe".into()),
        args: None,
    };
    assert_eq!(
        IconKey::new(&both, 56),
        IconKey::new(&Target::from_aumid("a!b"), 56)
    );
    assert!(IconKey::new(&Target::default(), 56).is_none());
}

#[test]
fn a_key_is_requested_once() {
    let mut c = Cache::default();
    let k = key("a.exe", 56);
    assert!(matches!(c.lookup(&k, Asker::Other), Lookup::Request));
    assert!(matches!(c.lookup(&k, Asker::Other), Lookup::Pending));
    assert!(c.finish(&k, Some(img(1))));
    assert!(matches!(c.lookup(&k, Asker::Other), Lookup::Ready(_)));
    assert!(c.ready(&k).is_some());
    // A second result for a finished key is ignored.
    assert!(!c.finish(&k, Some(img(2))));
    assert_eq!(c.ready(&k).unwrap().rgba, vec![1; 4]);
}

#[test]
fn failures_stay_failed() {
    let mut c = Cache::default();
    let k = key("gone.exe", 56);
    c.lookup(&k, Asker::Other);
    assert!(c.finish(&k, None));
    assert!(matches!(c.lookup(&k, Asker::Other), Lookup::Failed));
    assert!(
        matches!(c.lookup(&k, Asker::Other), Lookup::Failed),
        "never asked again"
    );
}

#[test]
fn get_key_returns_the_cached_pixels_of_a_key_of_any_kind() {
    let mut c = IconCache::new(Notify { hwnd: 0, msg: 0 });
    let keys = [
        key("a.exe", 32),
        IconKey::for_type("docx", 32).unwrap(),
        IconKey::resource(r"c:\w\imageres.dll", -55, 32),
        IconKey::thumb(Path::new(r"c:\w\a.png"), 32, SystemTime::UNIX_EPOCH),
    ];
    for (i, k) in keys.iter().enumerate() {
        // Seen before (as the shared cache has them once a dock or a popover asked): the worker is never involved.
        assert!(matches!(c.cache.lookup(k, Asker::Other), Lookup::Request));
        assert!(c.cache.finish(k, Some(img(i as u8 + 1))));
        assert_eq!(c.get_key(k).unwrap().rgba, vec![i as u8 + 1; 4]);
    }
    // Another size of the same type is another key.
    assert!(c
        .cache
        .ready(&IconKey::for_type("docx", 64).unwrap())
        .is_none());
}

fn job(retried: bool) -> Job {
    Job {
        key: key("a.exe", 56),
        names: vec!["a.exe".into()],
        placeholder: false,
        retried,
    }
}

#[test]
fn a_failed_render_is_asked_for_once_more_and_then_it_is_final() {
    // The first failure is put off, not reported; the second is final; a success is never asked twice.
    let Settled::Retry(j) = settle(job(false), None) else {
        panic!("first failure: retry")
    };
    assert!(j.retried);
    let Settled::Done(d) = settle(j, None) else {
        panic!("second failure: final")
    };
    assert!(d.image.is_none());
    let Settled::Done(d) = settle(job(false), Some(img(7))) else {
        panic!("success: done")
    };
    assert_eq!(d.image, Some(img(7)));
    let Settled::Done(d) = settle(job(true), Some(img(8))) else {
        panic!("retry success: done")
    };
    assert_eq!(d.image, Some(img(8)));
}

#[test]
fn a_retry_waits_for_its_time_and_holds_nobody_up() {
    let t0 = Instant::now();
    let at = |ms: u64| t0 + Duration::from_millis(ms);
    let mut q: Deferred<&str> = Deferred::default();
    assert_eq!(
        (q.wait(at(0)), q.pop_due(at(0))),
        (None, None),
        "nothing waits: the worker parks on the channel"
    );
    q.push(at(500), "a");
    q.push(at(700), "b");
    // The worker would wait for a new job at most until the first retry is due.
    assert_eq!(q.wait(at(100)), Some(Duration::from_millis(400)));
    assert_eq!(q.pop_due(at(499)), None);
    assert_eq!(q.pop_due(at(500)), Some("a"));
    assert_eq!(q.wait(at(600)), Some(Duration::from_millis(100)));
    // Late is not negative; due items come out in order.
    assert_eq!(q.wait(at(900)), Some(Duration::ZERO));
    q.push(at(600), "c");
    assert_eq!(
        (q.pop_due(at(900)), q.pop_due(at(900)), q.pop_due(at(900))),
        (Some("c"), Some("b"), None)
    );
}

#[test]
fn a_result_for_a_dropped_key_is_ignored() {
    let mut c = Cache::default();
    let k = key("a.exe", 56);
    c.lookup(&k, Asker::Dock);
    c.forget_px(Asker::Dock, &[56]);
    assert!(!c.finish(&k, Some(img(1))));
    assert!(c.ready(&k).is_none());
}

#[test]
fn a_dpi_change_drops_the_old_sizes_only() {
    let mut c = Cache::default();
    let (old, new) = (key("a.exe", 56), key("a.exe", 84));
    c.lookup(&old, Asker::Dock);
    c.lookup(&new, Asker::Dock);
    c.finish(&old, Some(img(1)));
    c.finish(&new, Some(img(2)));
    c.forget_px(Asker::Dock, &[56]);
    assert!(c.ready(&old).is_none());
    assert!(c.ready(&new).is_some());
}

#[test]
fn every_user_of_the_ui_thread_gets_the_one_cache() {
    let (a, b) = (shared(), shared());
    assert!(Rc::ptr_eq(&a, &b));
}

#[test]
fn forgetting_a_size_leaves_the_others() {
    let mut c = IconCache::new(Notify { hwnd: 0, msg: 0 });
    let (a, b) = (key("a.exe", 56), key("a.exe", 32));
    c.cache.lookup(&a, Asker::Dock);
    c.cache.lookup(&b, Asker::Dock);
    c.cache.finish(&a, Some(img(1)));
    c.cache.finish(&b, Some(img(2)));
    c.forget_px(Asker::Dock, &[56]);
    assert!(c.cache.ready(&a).is_none() && c.cache.ready(&b).is_some());
}

#[test]
fn a_size_another_user_asked_for_stays_when_the_dock_forgets_it() {
    let mut c = Cache::default();
    let (shared, dock_only) = (key("a.exe", 56), key("b.exe", 56));
    c.lookup(&shared, Asker::Dock);
    c.lookup(&shared, Asker::Other);
    c.lookup(&dock_only, Asker::Dock);
    c.finish(&shared, Some(img(1)));
    c.finish(&dock_only, Some(img(2)));
    c.forget_px(Asker::Dock, &[56]);
    assert!(c.ready(&shared).is_some(), "a popover still draws it");
    assert!(c.ready(&dock_only).is_none(), "only the dock asked");
    // The dock no longer asks: when it asks again it is asked once more.
    assert!(matches!(c.lookup(&dock_only, Asker::Dock), Lookup::Request));
    // Another forget by the dock leaves what only the others ask for.
    c.forget_px(Asker::Dock, &[56]);
    assert!(c.ready(&shared).is_some());
}

#[test]
fn a_size_holds_a_limited_number_of_entries_and_drops_the_oldest_asked() {
    let mut c = Cache::default();
    let keys: Vec<IconKey> = (0..PER_SIZE_CAP + 1)
        .map(|i| key(&format!("{i}.exe"), 56))
        .collect();
    let other_size = key("x.exe", 32);
    c.lookup(&other_size, Asker::Other);
    c.finish(&other_size, Some(img(9)));
    for k in &keys[..PER_SIZE_CAP] {
        c.lookup(k, Asker::Other);
        c.finish(k, Some(img(1)));
    }
    // Key 0 is asked again: key 1 is now the one asked for longest ago.
    assert!(matches!(c.lookup(&keys[0], Asker::Other), Lookup::Ready(_)));
    assert!(matches!(
        c.lookup(&keys[PER_SIZE_CAP], Asker::Other),
        Lookup::Request
    ));
    assert!(c.ready(&keys[0]).is_some());
    assert!(c.ready(&keys[1]).is_none(), "the oldest asked went");
    assert!(c.ready(&keys[2]).is_some());
    assert!(c.ready(&other_size).is_some(), "the cap is per size");
    assert_eq!(c.map.keys().filter(|k| k.px == 56).count(), PER_SIZE_CAP);
}

#[test]
fn a_pending_entry_is_never_the_one_that_goes() {
    let mut c = Cache::default();
    let keys: Vec<IconKey> = (0..PER_SIZE_CAP + 1)
        .map(|i| key(&format!("{i}.exe"), 56))
        .collect();
    // Every request is still on its way: nothing finished can go, so the map grows past the cap rather than lose one.
    for k in &keys {
        assert!(matches!(c.lookup(k, Asker::Other), Lookup::Request));
    }
    assert_eq!(c.map.len(), PER_SIZE_CAP + 1);
    assert!(
        c.finish(&keys[0], Some(img(1))),
        "the result of the first still lands"
    );
}

#[test]
fn premultiplied_input_is_only_swizzled() {
    // BGRA: half-transparent red, premultiplied (r = 100 <= a = 128).
    let mut p = [0, 0, 100, 128];
    bgra_to_premultiplied_rgba(&mut p);
    assert_eq!(p, [100, 0, 0, 128]);
}

#[test]
fn straight_input_is_premultiplied() {
    // A colour channel above alpha cannot be premultiplied data. The second pixel is the proof.
    let mut p = [0, 0, 200, 128, 0, 0, 255, 255];
    bgra_to_premultiplied_rgba(&mut p);
    assert_eq!(p, [100, 0, 0, 128, 255, 0, 0, 255]);
}

#[test]
fn a_bitmap_without_alpha_becomes_opaque() {
    let mut p = [10, 20, 30, 0, 40, 50, 60, 0];
    bgra_to_premultiplied_rgba(&mut p);
    assert_eq!(p, [30, 20, 10, 255, 60, 50, 40, 255]);
}

#[test]
fn a_fully_transparent_bitmap_stays_transparent() {
    let mut p = [0u8; 8];
    bgra_to_premultiplied_rgba(&mut p);
    assert_eq!(p, [0u8; 8]);
}

fn at(secs: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
}

#[test]
fn the_write_time_is_part_of_the_thumb_key() {
    let p = Path::new(r"C:\Users\X\Downloads\Photo.PNG");
    let same = Path::new(r"c:\users\x\downloads\photo.png");
    assert_eq!(
        IconKey::thumb(p, 64, at(10)),
        IconKey::thumb(same, 64, at(10))
    );
    assert_ne!(
        IconKey::thumb(p, 64, at(10)),
        IconKey::thumb(p, 64, at(11)),
        "rewritten file"
    );
    assert_ne!(
        IconKey::thumb(p, 64, at(10)),
        IconKey::thumb(p, 96, at(10)),
        "size"
    );
}

#[test]
fn keys_of_different_kinds_never_equal() {
    let path = r"c:\a\b.dll";
    let icon = key(path, 56);
    let thumb = IconKey::thumb(Path::new(path), 56, at(0));
    let res0 = IconKey::resource(path, 0, 56);
    assert_ne!(icon, thumb);
    assert_ne!(icon, res0);
    assert_ne!(thumb, res0);
    assert_ne!(
        res0,
        IconKey::resource(path, -55, 56),
        "the index is part of the key"
    );
    assert_eq!(res0, IconKey::resource(r"C:\A\B.DLL", 0, 56));
    assert!(thumb.type_ext().is_none() && res0.type_ext().is_none());
}

#[test]
fn a_placeholder_thumbnail_asks_the_cache_only() {
    use windows::Win32::UI::Shell::{SIIGBF_INCACHEONLY, SIIGBF_THUMBNAILONLY};
    assert_eq!(thumb_flags(false), SIIGBF_THUMBNAILONLY);
    assert_eq!(thumb_flags(true), SIIGBF_THUMBNAILONLY | SIIGBF_INCACHEONLY);
}

#[test]
fn a_placeholder_never_falls_back_to_an_icon_read_from_inside_the_file() {
    assert!(icon_fallback_allowed(false));
    assert!(!icon_fallback_allowed(true));
}

#[test]
fn a_default_icon_location_makes_a_resource_key() {
    let loc =
        dbb_win::recycle_bin::parse_location(r"C:\Windows\System32\imageres.dll,-55").unwrap();
    assert_eq!(
        (loc.path.as_str(), loc.index),
        (r"C:\Windows\System32\imageres.dll", -55)
    );
    assert_eq!(
        IconKey::resource(&loc.path, loc.index, 32),
        IconKey::resource(r"c:\windows\system32\imageres.dll", -55, 32)
    );
}
