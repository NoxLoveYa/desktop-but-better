use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use windows::core::Error;
use windows::Win32::Foundation::E_FAIL;

use super::mailbox::Mailbox;
use super::state::{Flow, State};
use super::{fold, Cmd, Folded, Msg};
use crate::apps::tab_title::plan::COALESCE;
use crate::apps::tab_title::uia::{Notify, WatchSession};
use crate::apps::Hwnd;

// --- folding a drained batch ---------------------------------------------------------------------------------------

#[test]
fn only_the_last_command_of_a_batch_acts() {
    let f = fold([Msg::Watch(1), Msg::Watch(2), Msg::Stop, Msg::Watch(3)], 0);
    assert_eq!(f.command, Some(Cmd::Watch(3)));
    let f = fold([Msg::Watch(1), Msg::Stop], 0);
    assert_eq!(f.command, Some(Cmd::Stop));
    let f = fold([Msg::Stop, Msg::Quit], 0);
    assert_eq!(f.command, Some(Cmd::Quit));
}

#[test]
fn signals_only_arm_and_only_those_of_the_current_watch_without_a_command() {
    assert_eq!(fold([], 4), Folded::default());
    // Stale and current mixed, in either order: the current one arms.
    assert!(fold([Msg::Signal(3), Msg::Signal(4)], 4).arm);
    assert!(fold([Msg::Signal(4), Msg::Signal(3)], 4).arm);
    assert!(!fold([Msg::Signal(3)], 4).arm);
    // A command in the batch voids the signals around it: they belong to the watch it replaces.
    assert!(!fold([Msg::Signal(4), Msg::Stop], 4).arm);
    assert!(!fold([Msg::Watch(7), Msg::Signal(4)], 4).arm);
}

// --- the wake-up message -------------------------------------------------------------------------------------------

#[test]
fn one_wake_up_is_posted_per_batch_and_a_take_arms_the_next() {
    let mail = Mailbox::new();
    let posts = AtomicUsize::new(0);
    let post = || {
        posts.fetch_add(1, Ordering::SeqCst);
        true
    };
    mail.publish(1, "a".into(), post);
    mail.publish(1, "b".into(), post);
    assert_eq!(posts.load(Ordering::SeqCst), 1);
    assert_eq!(
        mail.take(),
        vec![(1, "a".to_string()), (1, "b".to_string())]
    );
    mail.publish(1, "c".into(), post);
    assert_eq!(posts.load(Ordering::SeqCst), 2);
}

#[test]
fn a_failed_post_is_retried_by_the_next_title() {
    let mail = Mailbox::new();
    let posts = AtomicUsize::new(0);
    mail.publish(1, "a".into(), || {
        posts.fetch_add(1, Ordering::SeqCst);
        false
    });
    // The flag stays clear: the next title posts again, and this time it works.
    mail.publish(1, "b".into(), || {
        posts.fetch_add(1, Ordering::SeqCst);
        true
    });
    assert_eq!(posts.load(Ordering::SeqCst), 2);
    // Now one is on its way: no third post.
    mail.publish(1, "c".into(), || {
        posts.fetch_add(1, Ordering::SeqCst);
        true
    });
    assert_eq!(posts.load(Ordering::SeqCst), 2);
    assert_eq!(mail.take().len(), 3);
}

// --- the state machine -----------------------------------------------------------------------------------------------

type Log = Rc<RefCell<Vec<String>>>;

/// A session that records its calls and answers from a shared title.
struct Fake {
    log: Log,
    title: Rc<RefCell<Option<String>>>,
    /// The notify closure of every subscription, in order.
    notifies: Rc<RefCell<Vec<Notify>>>,
    subscribe_fails: bool,
}

impl WatchSession for Fake {
    fn subscribe(&mut self, hwnd: Hwnd, notify: &Notify) -> windows::core::Result<()> {
        self.log.borrow_mut().push(format!("subscribe {hwnd}"));
        self.notifies.borrow_mut().push(notify.clone());
        if self.subscribe_fails {
            Err(Error::from(E_FAIL))
        } else {
            Ok(())
        }
    }

    fn unsubscribe(&mut self) {
        self.log.borrow_mut().push("unsubscribe".into());
    }

    fn read_title(&mut self, hwnd: Hwnd) -> Option<String> {
        self.log.borrow_mut().push(format!("read {hwnd}"));
        self.title.borrow().clone()
    }
}

struct Rig {
    st: State<Fake>,
    log: Log,
    title: Rc<RefCell<Option<String>>>,
    published: Rc<RefCell<Vec<(Hwnd, String)>>>,
    notifies: Rc<RefCell<Vec<Notify>>>,
    rx: mpsc::Receiver<Msg>,
}

fn rig(available: bool, subscribe_fails: bool) -> Rig {
    let log: Log = Rc::default();
    let title = Rc::new(RefCell::new(Some("Page".to_string())));
    let published: Rc<RefCell<Vec<(Hwnd, String)>>> = Rc::default();
    let notifies: Rc<RefCell<Vec<Notify>>> = Rc::default();
    let (tx, rx) = mpsc::channel();
    let (l, t, n) = (log.clone(), title.clone(), notifies.clone());
    let open = move || {
        l.borrow_mut().push("open".into());
        available.then(|| Fake {
            log: l.clone(),
            title: t.clone(),
            notifies: n.clone(),
            subscribe_fails,
        })
    };
    let p = published.clone();
    let st = State::new(
        Box::new(open),
        Box::new(move |h, t| p.borrow_mut().push((h, t))),
        tx,
    );
    Rig {
        st,
        log,
        title,
        published,
        notifies,
        rx,
    }
}

fn signal(r: &mut Rig, n: u64, now: Instant) {
    let f = fold([Msg::Signal(n)], r.st.number());
    assert_eq!(r.st.apply(f, now), Flow::Continue);
}

#[test]
fn a_watch_opens_subscribes_reads_once_and_publishes_the_title() {
    let mut r = rig(true, false);
    r.st.start(5);
    assert_eq!(*r.log.borrow(), ["open", "subscribe 5", "read 5"]);
    assert_eq!(*r.published.borrow(), [(5, "Page".to_string())]);
}

#[test]
fn a_stale_signal_is_ignored_and_the_current_one_arms_the_read() {
    let mut r = rig(true, false);
    let t0 = Instant::now();
    r.st.start(5);
    assert_eq!(r.st.number(), 1);
    signal(&mut r, 0, t0);
    assert_eq!(r.st.wait(t0), None);
    signal(&mut r, 1, t0);
    assert!(r.st.wait(t0).is_some());
    // Nothing watched: even a current-numbered signal arms nothing.
    r.st.stop();
    signal(&mut r, 1, t0);
    assert_eq!(r.st.wait(t0), None);
}

#[test]
fn the_handlers_signal_carries_the_number_of_its_watch() {
    let mut r = rig(true, false);
    r.st.start(5);
    r.st.start(6);
    assert!(r.rx.try_recv().is_err());
    let notifies = r.notifies.borrow();
    notifies[0]();
    notifies[1]();
    assert!(matches!(r.rx.try_recv(), Ok(Msg::Signal(1))));
    assert!(matches!(r.rx.try_recv(), Ok(Msg::Signal(2))));
}

#[test]
fn stop_resets_the_coalescer_and_unsubscribes() {
    let mut r = rig(true, false);
    let t0 = Instant::now();
    r.st.start(5);
    signal(&mut r, 1, t0);
    assert!(r.st.wait(t0).is_some());
    let f = fold([Msg::Stop], r.st.number());
    r.st.apply(f, t0);
    assert_eq!(r.st.wait(t0), None);
    assert_eq!(
        r.log.borrow().last().map(String::as_str),
        Some("unsubscribe")
    );
    // The pending read did not survive: a new watch starts with nothing waiting, and a signal waits the window.
    r.st.start(5);
    assert_eq!(r.st.wait(t0), None);
    let f = fold([Msg::Signal(2)], r.st.number());
    let now = Instant::now();
    r.st.apply(f, now);
    assert!(r.st.wait(now).is_some_and(|w| w >= COALESCE));
}

#[test]
fn a_watch_while_watching_unsubscribes_and_subscribes_again() {
    let mut r = rig(true, false);
    r.st.start(5);
    r.log.borrow_mut().clear();
    let f = fold([Msg::Watch(6)], r.st.number());
    r.st.apply(f, Instant::now());
    assert_eq!(
        *r.log.borrow(),
        ["unsubscribe", "open", "subscribe 6", "read 6"]
    );
    assert_eq!(r.st.number(), 2);
    // The old watch's late signal is stale now.
    let t0 = Instant::now();
    signal(&mut r, 1, t0);
    assert_eq!(r.st.wait(t0), None);
}

#[test]
fn stop_then_start_on_the_same_window_reads_and_publishes_again() {
    let mut r = rig(true, false);
    r.st.start(5);
    r.st.stop();
    r.st.start(5);
    // The title did not change, but the UI side forgot it at the stop: it is published again.
    assert_eq!(
        *r.published.borrow(),
        [(5, "Page".to_string()), (5, "Page".to_string())]
    );
    assert_eq!(r.st.number(), 2);
}

#[test]
fn an_unchanged_title_is_not_published_twice_and_a_changed_one_is() {
    let mut r = rig(true, false);
    let t0 = Instant::now();
    r.st.start(5);
    signal(&mut r, 1, t0);
    r.st.tick(t0 + Duration::from_secs(1));
    assert_eq!(r.published.borrow().len(), 1);
    *r.title.borrow_mut() = Some("Other".into());
    signal(&mut r, 1, t0 + Duration::from_secs(2));
    r.st.tick(t0 + Duration::from_secs(3));
    assert_eq!(r.published.borrow().last(), Some(&(5, "Other".to_string())));
    // A window without a document publishes the empty title once.
    *r.title.borrow_mut() = None;
    signal(&mut r, 1, t0 + Duration::from_secs(4));
    r.st.tick(t0 + Duration::from_secs(5));
    assert_eq!(r.published.borrow().last(), Some(&(5, String::new())));
}

#[test]
fn a_failed_subscription_still_reads_once() {
    let mut r = rig(true, true);
    r.st.start(5);
    assert_eq!(*r.published.borrow(), [(5, "Page".to_string())]);
}

#[test]
fn without_ui_automation_the_empty_title_is_published_and_nothing_is_watched() {
    let mut r = rig(false, false);
    let t0 = Instant::now();
    r.st.start(5);
    assert_eq!(*r.published.borrow(), [(5, String::new())]);
    signal(&mut r, 1, t0);
    assert_eq!(r.st.wait(t0), None);
}

#[test]
fn quit_ends_the_loop_and_dropping_the_state_unsubscribes() {
    let mut r = rig(true, false);
    r.st.start(5);
    let log = r.log.clone();
    let f = fold([Msg::Quit], r.st.number());
    assert_eq!(r.st.apply(f, Instant::now()), Flow::Quit);
    drop(r.st);
    assert_eq!(log.borrow().last().map(String::as_str), Some("unsubscribe"));
}
