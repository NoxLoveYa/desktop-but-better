use super::*;

/// A new empty folder under the temp dir, removed with the guard.
struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("dbb-stack-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self, name: &str) {
        std::fs::write(self.0.join(name), b"x").unwrap();
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn request(folder: PathBuf, items: usize) -> Request {
    Request {
        ticket: 1,
        folder,
        sort: Sort::Name,
        items,
        cancel: Arc::new(AtomicBool::new(false)),
    }
}

#[test]
fn a_listing_has_the_newest_items_and_the_folders_total_under_the_same_exclusions() {
    let t = Temp::new("total");
    for name in ["b.txt", "a.txt", "c.txt", "desktop.ini", "x.crdownload"] {
        t.file(name);
    }
    std::fs::create_dir(t.0.join("sub")).unwrap();
    let listing = list(&request(t.0.clone(), 2)).unwrap().unwrap();
    let names: Vec<_> = listing.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["a.txt", "b.txt"], "the first two by name");
    assert_eq!(
        listing.total,
        Some(4),
        "a, b, c and the sub-folder: 2 more than the grid shows"
    );
}

#[test]
fn a_folder_that_is_not_there_is_unavailable_not_an_error_of_the_worker() {
    let gone = std::env::temp_dir().join(format!("dbb-stack-gone-{}", std::process::id()));
    assert_eq!(list(&request(gone, 20)), Some(Err(())));
}

#[test]
fn a_cancelled_listing_answers_nothing() {
    let t = Temp::new("cancel");
    t.file("a.txt");
    let req = request(t.0.clone(), 20);
    req.cancel.store(true, Ordering::Relaxed);
    assert_eq!(list(&req), None);
}

#[test]
fn the_thread_ends_after_the_idle_time_and_hands_a_later_request_back() {
    let t = Temp::new("idle");
    t.file("a.txt");
    let (told, heard) = std::sync::mpsc::channel();
    let worker = Worker::spawn(
        move || {
            let _ = told.send(());
        },
        Duration::from_millis(40),
    )
    .expect("the thread starts");
    assert!(worker.send(request(t.0.clone(), 20)).is_ok());
    assert_eq!(heard.recv_timeout(Duration::from_secs(5)), Ok(()));
    assert_eq!(worker.take().len(), 1);
    for _ in 0..500 {
        if !worker.is_running() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!worker.is_running(), "ended by itself");
    let back = worker.send(request(t.0.clone(), 5)).unwrap_err();
    assert_eq!(
        back.items, 5,
        "the request comes back to be sent to a new thread"
    );
}
