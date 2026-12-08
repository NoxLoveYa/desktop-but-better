use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use super::mailbox::{Mailbox, Work};
use super::{Backend, FileHit, Index};

const WAIT: Duration = Duration::from_secs(10);

fn query_of(generation: u64, sql: &str) -> Work {
    Work::Query {
        generation,
        sql: sql.to_string(),
    }
}

#[test]
fn latest_request_replaces_the_waiting_one() {
    let m = Mailbox::default();
    m.post_query(1, "a".into());
    m.post_query(2, "b".into());
    m.post_query(3, "c".into());
    assert_eq!(m.wait(), query_of(3, "c"));
    assert!(!m.superseded());
}

#[test]
fn older_generation_than_the_latest_is_dropped() {
    let m = Mailbox::default();
    m.post_query(5, "five".into());
    m.post_query(3, "late".into());
    assert_eq!(m.wait(), query_of(5, "five"));
    // the generation seen last stays the floor after the query was taken
    m.post_query(4, "older".into());
    assert!(!m.superseded());
    m.post_query(5, "again".into());
    assert_eq!(m.wait(), query_of(5, "again"));
}

#[test]
fn release_cancels_the_waiting_query_and_keeps_the_floor() {
    let m = Mailbox::default();
    m.post_query(7, "x".into());
    m.post_release();
    assert_eq!(m.wait(), Work::Release);
    // generations never restart: a request older than one seen before the release is dropped, not run
    m.post_query(1, "old".into());
    assert!(!m.superseded(), "the old request was not queued");
    m.post_query(8, "new".into());
    assert_eq!(m.wait(), query_of(8, "new"));
}

#[test]
fn a_query_after_a_release_keeps_the_session() {
    let m = Mailbox::default();
    m.post_release();
    m.post_query(1, "y".into());
    assert_eq!(m.wait(), query_of(1, "y"));
}

#[test]
fn stop_comes_before_everything() {
    let m = Mailbox::default();
    m.post_query(1, "x".into());
    m.post_release();
    m.post_stop();
    assert_eq!(m.wait(), Work::Stop);
    assert!(m.superseded());
}

#[test]
fn a_running_query_is_superseded_by_a_newer_one_or_a_release() {
    let m = Mailbox::default();
    assert!(!m.superseded());
    m.post_query(2, "n".into());
    assert!(m.superseded());
    assert_eq!(m.wait(), query_of(2, "n"));
    m.post_release();
    assert!(m.superseded());
}

/// A backend the test steps through: every query announces itself, then waits for a go.
struct Gate {
    started: Sender<String>,
    go: Receiver<Result<Vec<FileHit>, String>>,
    /// "release" and "dropped", as they happen on the worker thread.
    events: Sender<&'static str>,
}

impl Backend for Gate {
    fn query(&mut self, sql: &str) -> Result<Vec<FileHit>, String> {
        self.started.send(sql.to_string()).unwrap();
        self.go.recv().unwrap()
    }
    fn release(&mut self) {
        let _ = self.events.send("release");
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        let _ = self.events.send("dropped");
    }
}

struct Rig {
    index: Index,
    started: Receiver<String>,
    go: Sender<Result<Vec<FileHit>, String>>,
    answers: Receiver<(u64, Result<Vec<FileHit>, String>)>,
    events: Receiver<&'static str>,
}

fn rig() -> Rig {
    rig_with(Box::new(super::spawn_thread))
}

fn rig_with(spawn: super::Spawn) -> Rig {
    let (started_tx, started) = channel();
    let (go, go_rx) = channel();
    let (answers_tx, answers) = channel();
    let (events_tx, events) = channel();
    let index = Index::with_backend(
        Box::new(move |generation, answer| answers_tx.send((generation, answer)).unwrap()),
        move || Gate {
            started: started_tx,
            go: go_rx,
            events: events_tx,
        },
        spawn,
    );
    Rig {
        index,
        started,
        go,
        answers,
        events,
    }
}

fn hit(name: &str) -> FileHit {
    FileHit {
        name: name.into(),
        ..FileHit::default()
    }
}

#[test]
fn the_latest_request_wins_and_a_superseded_answer_is_not_sent() {
    let r = rig();
    r.index.query(1, "one".into());
    assert_eq!(r.started.recv_timeout(WAIT).unwrap(), "one");
    // two more arrive while generation 1 runs: the second replaces the first
    r.index.query(2, "two".into());
    r.index.query(3, "three".into());
    r.go.send(Ok(vec![hit("old")])).unwrap();
    assert_eq!(r.started.recv_timeout(WAIT).unwrap(), "three");
    r.go.send(Ok(vec![hit("new")])).unwrap();
    let (generation, answer) = r.answers.recv_timeout(WAIT).unwrap();
    assert_eq!((generation, answer), (3, Ok(vec![hit("new")])));
    assert!(r.answers.try_recv().is_err());
}

#[test]
fn an_unsuperseded_answer_carries_its_generation() {
    let r = rig();
    r.index.query(9, "nine".into());
    r.started.recv_timeout(WAIT).unwrap();
    r.go.send(Err("service stopped".into())).unwrap();
    assert_eq!(
        r.answers.recv_timeout(WAIT).unwrap(),
        (9, Err("service stopped".to_string()))
    );
}

#[test]
fn release_reaches_the_backend_and_drop_ends_the_thread() {
    let r = rig();
    r.index.query(1, "q".into());
    r.started.recv_timeout(WAIT).unwrap();
    r.go.send(Ok(Vec::new())).unwrap();
    assert_eq!(r.answers.recv_timeout(WAIT).unwrap(), (1, Ok(Vec::new())));
    r.index.release();
    assert_eq!(r.events.recv_timeout(WAIT), Ok("release"));
    let Rig { index, events, .. } = r;
    drop(index);
    assert_eq!(events.recv_timeout(WAIT), Ok("dropped"));
}

#[test]
fn no_thread_starts_before_the_first_query() {
    let r = rig();
    r.index.release();
    assert!(r.started.recv_timeout(Duration::from_millis(100)).is_err());
    assert!(r.events.try_recv().is_err());
}

#[test]
fn a_spawn_failure_answers_err_and_the_next_query_tries_again() {
    let mut refused = false;
    let r = rig_with(Box::new(move |body| {
        if refused {
            return super::spawn_thread(body);
        }
        refused = true;
        Err(std::io::Error::other("no threads left"))
    }));
    r.index.query(1, "one".into());
    let (generation, answer) = r.answers.recv_timeout(WAIT).unwrap();
    assert_eq!(generation, 1);
    assert!(answer.unwrap_err().contains("no threads left"));
    assert!(r.started.try_recv().is_err(), "no worker ran the query");

    r.index.query(2, "two".into());
    assert_eq!(r.started.recv_timeout(WAIT).unwrap(), "two");
    r.go.send(Ok(vec![hit("found")])).unwrap();
    assert_eq!(
        r.answers.recv_timeout(WAIT).unwrap(),
        (2, Ok(vec![hit("found")]))
    );
}

/// Reads the real index (no window, no input): a cold and a warm query for one word. Run with
/// `cargo test -p dbb-win --lib search_index -- --ignored --nocapture`.
#[test]
#[ignore = "reads the Windows Search index of this PC"]
fn live_query_cold_and_warm() {
    let (tx, rx) = channel();
    let index = Index::start(move |generation, answer| tx.send((generation, answer)).unwrap());
    let sql: String = "SELECT TOP 6 System.ItemPathDisplay, System.ItemNameDisplay, System.ItemTypeText, System.DateModified, \
               System.Kind FROM SystemIndex WHERE SCOPE='file:' AND CONTAINS(System.FileName, '\"desktop*\"') \
               AND System.ItemType <> '.lnk' ORDER BY System.Search.Rank DESC"
        .into();
    let folders = sql.replace(
        "AND System.ItemType",
        "AND System.Kind = 'folder' AND System.ItemType",
    );
    for (generation, label, sql) in [
        (1, "cold", &sql),
        (2, "warm", &sql),
        (3, "folders", &folders),
    ] {
        let t = Instant::now();
        index.query(generation, sql.to_string());
        let (got, answer) = rx.recv_timeout(Duration::from_secs(30)).unwrap();
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(got, generation);
        match answer {
            Ok(hits) => {
                println!("{label}: {} hits in {ms:.1} ms", hits.len());
                for h in &hits {
                    println!(
                        "  {:?} | {:?} | {:?} | {} | folder {}",
                        h.path, h.name, h.type_text, h.modified, h.folder
                    );
                }
            }
            Err(why) => println!("{label}: error after {ms:.1} ms: {why}"),
        }
    }
    index.release();
}
