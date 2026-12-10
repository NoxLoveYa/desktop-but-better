use super::*;

fn own(path: &str) -> Stack {
    Stack {
        known: None,
        path: Some(path.into()),
        sort: StackSort::Modified,
        name: None,
    }
}

#[test]
fn the_settings_sort_becomes_the_listers_sort() {
    assert_eq!(sort_of(StackSort::Added), Sort::Added);
    assert_eq!(sort_of(StackSort::Modified), Sort::Modified);
    assert_eq!(sort_of(StackSort::Name), Sort::Name);
}

#[test]
fn a_failed_listing_is_the_unavailable_popover_and_a_good_one_is_listed() {
    assert_eq!(contents_of(Err(())), Contents::Unavailable);
    let l = Listing {
        entries: Vec::new(),
        total: Some(0),
    };
    assert_eq!(contents_of(Ok(l.clone())), Contents::Listed(l));
}

#[test]
fn a_click_holds_until_the_popover_that_never_came_or_that_closed_is_seen() {
    let mut s = Stacks::default();
    s.click(0, &own(r"Z:\no\such\folder"), "Folder", 20);
    assert_eq!(s.session.as_ref().map(|x| x.index), Some(0));
    assert_eq!(s.sort, Some((Sort::Modified, 20)));
    assert_eq!(s.wait_handle(), None, "no watch before the popover is up");
    // The app has not opened it yet.
    assert_eq!(s.observe(false), Observed::Same);
    assert!(s.session.is_some());
    // The app tried and no popover is open (the tests have none): the session ends, nothing stays held.
    assert_eq!(s.observe(true), Observed::Closed);
    assert!(s.session.is_none() && s.sort.is_none() && s.cancel.is_none());
    assert_eq!(s.wait_handle(), None);
    // Nothing is left to observe.
    assert_eq!(s.observe(true), Observed::Same);
}

#[test]
fn a_second_click_replaces_the_first_session_and_cancels_its_listing() {
    let mut s = Stacks::default();
    s.click(0, &own(r"Z:\one"), "One", 20);
    let first = s.cancel.clone().expect("a listing in flight");
    s.click(1, &own(r"Z:\two"), "Two", 5);
    assert!(
        first.load(Ordering::Relaxed),
        "the first listing is cancelled"
    );
    assert_eq!(s.session.as_ref().map(|x| x.index), Some(1));
    assert_eq!(s.sort, Some((Sort::Modified, 5)));
    assert!(s.ticket >= 3, "every listing has its own ticket");
}

#[test]
fn a_change_of_the_folder_without_a_watch_lists_nothing_and_an_unresolvable_folder_is_unavailable()
{
    let mut s = Stacks::default();
    s.click(0, &own(r"Z:\gone"), "Gone", 20);
    let before = s.ticket;
    s.on_timer();
    assert_eq!(s.ticket, before, "no watch, no listing");
    // An entry with neither a known folder nor a path has no folder: no listing is asked for.
    let none = Stack {
        known: None,
        path: None,
        sort: StackSort::Added,
        name: None,
    };
    let mut s = Stacks::default();
    s.click(2, &none, "Nothing", 20);
    assert!(s.cancel.is_none() && s.worker.is_none());
    assert_eq!(s.session.as_ref().map(|x| x.index), Some(2));
}

#[test]
fn the_kept_lists_are_bounded() {
    let mut s = Stacks::default();
    for i in 0..(KEPT_LISTS + 4) {
        s.remember(PathBuf::from(format!(r"C:\f{i}")), Listing::default());
    }
    assert!(s.last.len() <= KEPT_LISTS);
    // The folder that is kept is replaced, not added.
    let again = PathBuf::from(format!(r"C:\f{}", KEPT_LISTS + 3));
    let before = s.last.len();
    s.remember(
        again.clone(),
        Listing {
            entries: Vec::new(),
            total: Some(9),
        },
    );
    assert_eq!(s.last.len(), before);
    assert_eq!(s.last[&again].total, Some(9));
}

#[test]
fn a_request_after_the_idle_exit_starts_a_new_thread_and_is_served() {
    use std::cell::Cell;
    use std::time::Duration;

    let request = |ticket| Request {
        ticket,
        folder: PathBuf::from(r"Z:\no\such\folder"),
        sort: Sort::Modified,
        items: 5,
        cancel: Arc::new(AtomicBool::new(false)),
    };
    let starts = Cell::new(0);
    let mut start = || {
        starts.set(starts.get() + 1);
        Worker::spawn(|| {}, Duration::from_millis(30))
    };
    let mut s = Stacks::default();
    s.send_with(request(1), &mut start);
    assert_eq!(starts.get(), 1);
    for _ in 0..500 {
        if s.worker.as_ref().is_some_and(|w| !w.is_running()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        s.worker.as_ref().is_some_and(|w| !w.is_running()),
        "ended by itself"
    );
    s.send_with(request(2), &mut start);
    assert_eq!(starts.get(), 2, "the next request starts a thread");
    let mut served = Vec::new();
    for _ in 0..500 {
        served = s.worker.as_ref().map(Worker::take).unwrap_or_default();
        if !served.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(served.iter().map(|a| a.ticket).collect::<Vec<_>>(), [2]);
}
