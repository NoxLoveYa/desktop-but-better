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
    assert_eq!(IconKey::new(&a, 84).unwrap().px(), 84);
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
    assert!(matches!(c.lookup(&k), Lookup::Request));
    assert!(matches!(c.lookup(&k), Lookup::Pending));
    assert!(c.finish(&k, Some(img(1))));
    assert!(matches!(c.lookup(&k), Lookup::Ready(_)));
    assert!(c.ready(&k).is_some());
    // A second result for a finished key is ignored.
    assert!(!c.finish(&k, Some(img(2))));
    assert_eq!(c.ready(&k).unwrap().rgba, vec![1; 4]);
}

#[test]
fn failures_stay_failed_until_retried() {
    let mut c = Cache::default();
    let k = key("gone.exe", 56);
    c.lookup(&k);
    assert!(c.finish(&k, None));
    assert!(matches!(c.lookup(&k), Lookup::Failed));
    assert_eq!(c.retry_failed(), 1);
    assert!(matches!(c.lookup(&k), Lookup::Request));
}

fn job(retried: bool) -> Job {
    Job {
        key: key("a.exe", 56),
        names: vec!["a.exe".into()],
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
    c.lookup(&k);
    c.forget_px(&[56]);
    assert!(!c.finish(&k, Some(img(1))));
    assert!(c.ready(&k).is_none());
}

#[test]
fn a_dpi_change_drops_the_old_sizes_only() {
    let mut c = Cache::default();
    let (old, new) = (key("a.exe", 56), key("a.exe", 84));
    c.lookup(&old);
    c.lookup(&new);
    c.finish(&old, Some(img(1)));
    c.finish(&new, Some(img(2)));
    c.forget_px(&[56]);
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
    c.cache.lookup(&a);
    c.cache.lookup(&b);
    c.cache.finish(&a, Some(img(1)));
    c.cache.finish(&b, Some(img(2)));
    c.forget_px(&[56]);
    assert!(c.image(&a).is_none() && c.image(&b).is_some());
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
