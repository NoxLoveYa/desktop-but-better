use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::mpsc;
use std::time::Duration;

use super::*;

/// A mailbox whose posts are counted; `up` says whether the window still exists.
fn mailbox() -> (Arc<Mailbox>, Arc<AtomicUsize>, Arc<AtomicBool>) {
    let posts = Arc::new(AtomicUsize::new(0));
    let up = Arc::new(AtomicBool::new(true));
    let (p, u) = (Arc::clone(&posts), Arc::clone(&up));
    let mail = Mailbox::new(move || {
        p.fetch_add(1, Ordering::SeqCst);
        u.load(Ordering::SeqCst)
    });
    (mail, posts, up)
}

fn user(name: &str) -> Msg {
    Msg::User(name.into())
}

fn files(generation: u64) -> Msg {
    Msg::Files {
        generation,
        answer: Ok(Vec::new()),
    }
}

fn names(msgs: Vec<Msg>) -> Vec<String> {
    msgs.into_iter()
        .map(|m| match m {
            Msg::User(n) => n,
            Msg::Files { generation, .. } => format!("files {generation}"),
            other => format!("{other:?}"),
        })
        .collect()
}

#[test]
fn one_post_per_burst_and_the_drain_allows_the_next() {
    let (mail, posts, _) = mailbox();
    mail.push(user("a"));
    mail.push(user("b"));
    mail.push(user("c"));
    assert_eq!(posts.load(Ordering::SeqCst), 1);
    assert_eq!(names(mail.drain()), ["a", "b", "c"]);
    mail.push(user("d"));
    assert_eq!(posts.load(Ordering::SeqCst), 2);
    assert_eq!(names(mail.drain()), ["d"]);
    assert!(mail.drain().is_empty());
}

#[test]
fn a_post_to_a_window_that_is_gone_is_tried_again_at_the_next_push() {
    let (mail, posts, up) = mailbox();
    up.store(false, Ordering::SeqCst);
    mail.push(user("a"));
    mail.push(user("b"));
    assert_eq!(posts.load(Ordering::SeqCst), 2);
    up.store(true, Ordering::SeqCst);
    mail.push(user("c"));
    mail.push(user("d"));
    assert_eq!(posts.load(Ordering::SeqCst), 3);
    assert_eq!(names(mail.drain()), ["a", "b", "c", "d"]);
}

#[test]
fn of_two_file_answers_only_the_newer_generation_stays() {
    let (mail, _, _) = mailbox();
    mail.push(files(3));
    mail.push(user("x"));
    mail.push(files(5));
    mail.push(files(4));
    assert_eq!(names(mail.drain()), ["x", "files 5"]);
}

#[test]
fn a_worker_may_push_from_its_own_thread() {
    let (mail, posts, _) = mailbox();
    let from_worker = Arc::clone(&mail);
    std::thread::spawn(move || from_worker.push(user("w")))
        .join()
        .unwrap();
    assert_eq!(posts.load(Ordering::SeqCst), 1);
    assert_eq!(names(mail.drain()), ["w"]);
}

fn update_answers(msgs: Vec<Msg>) -> Vec<(u64, Result<bool, String>)> {
    msgs.into_iter()
        .map(|m| match m {
            Msg::Updates { epoch, answer } => (epoch, answer),
            other => panic!("{other:?}"),
        })
        .collect()
}

#[test]
fn the_update_worker_owes_exactly_one_answer() {
    let (mail, _, _) = mailbox();
    system::UpdatesReply::new(Arc::clone(&mail), 4).send(Ok(true));
    assert_eq!(update_answers(mail.drain()), [(4, Ok(true))]);
    // Gone without an answer: the failure takes its place.
    drop(system::UpdatesReply::new(Arc::clone(&mail), 5));
    let answers = update_answers(mail.drain());
    assert_eq!(answers.len(), 1);
    assert_eq!((answers[0].0, answers[0].1.is_err()), (5, true));
}

#[test]
fn a_panicking_update_worker_still_answers() {
    let (mail, _, _) = mailbox();
    let from_worker = Arc::clone(&mail);
    let joined = std::thread::spawn(move || {
        let _reply = system::UpdatesReply::new(from_worker, 8);
        panic!("the call blew up");
    })
    .join();
    assert!(joined.is_err());
    let answers = update_answers(mail.drain());
    assert_eq!(answers.len(), 1);
    assert_eq!((answers[0].0, answers[0].1.is_err()), (8, true));
}

/// A guard that says when it is dropped.
struct Stop(mpsc::Sender<()>);

impl Drop for Stop {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

#[test]
fn a_retired_guard_is_dropped_off_the_calling_thread() {
    let (tx, rx) = mpsc::channel();
    let caller = std::thread::current().id();
    struct Where(mpsc::Sender<std::thread::ThreadId>);
    impl Drop for Where {
        fn drop(&mut self) {
            let _ = self.0.send(std::thread::current().id());
        }
    }
    retire(Box::new(Where(tx)));
    let dropped_on = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_ne!(dropped_on, caller);
    let (tx, rx) = mpsc::channel();
    retire(Box::new(Stop(tx)));
    assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
}

/// The system reads of the real `Os` (read only: no window, no thread, nothing launched).
/// Run: `cargo test -p dbb-shell launcher::sources::tests::live -- --ignored --nocapture`.
#[test]
#[ignore = "reads the user's locale and the clock"]
fn live_the_locale_and_the_day() {
    let os = system::System;
    let decimal = os.decimal();
    let today = os.today();
    println!(
        "decimal separator {decimal:?}, day {today}, fallback name length {}",
        os.user_fallback().len()
    );
    assert!(!decimal.is_control() && decimal != '\0');
    assert!(today > 20_000, "a day after 2024");
}
