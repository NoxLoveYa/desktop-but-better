use std::sync::mpsc;
use std::time::Duration;

use super::*;

fn recording() -> (Recycler, mpsc::Receiver<(isize, Vec<PathBuf>)>) {
    let (tx, rx) = mpsc::channel();
    let recycler = Recycler::start_with(Box::new(move |owner, paths| {
        let _ = tx.send((owner, paths.to_vec()));
    }))
    .expect("thread");
    (recycler, rx)
}

#[test]
fn a_request_runs_on_the_thread_with_its_owner_and_files_in_order() {
    let (recycler, rx) = recording();
    recycler.recycle(7, vec![PathBuf::from(r"C:\a.txt")]);
    recycler.recycle(
        7,
        vec![PathBuf::from(r"C:\b.txt"), PathBuf::from(r"C:\c.txt")],
    );
    let wait = Duration::from_secs(5);
    assert_eq!(
        rx.recv_timeout(wait).unwrap(),
        (7, vec![PathBuf::from(r"C:\a.txt")])
    );
    assert_eq!(rx.recv_timeout(wait).unwrap().1.len(), 2);
}

#[test]
fn an_empty_list_runs_nothing() {
    let (recycler, rx) = recording();
    recycler.recycle(1, Vec::new());
    recycler.recycle(2, vec![PathBuf::from(r"C:\a.txt")]);
    let first = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(first.0, 2, "the empty request never reached the action");
}

#[test]
fn the_thread_ends_with_the_recycler() {
    let (recycler, rx) = recording();
    drop(recycler);
    assert!(
        rx.recv_timeout(Duration::from_secs(5)).is_err(),
        "the channel closes once the thread ends"
    );
}
