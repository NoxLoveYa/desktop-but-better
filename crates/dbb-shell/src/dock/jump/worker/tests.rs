use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use dbb_win::jumplist::{custom::Kind, read::Section as FileSection};

use super::*;
use crate::dock::jump::SectionKind;

/// A jump list source on paper: stamps and lists are set by the test, every read is counted.
#[derive(Default)]
struct Fake {
    stamps: RefCell<HashMap<String, Stamp>>,
    pinned: RefCell<Vec<Destination>>,
    pinned_fails: Cell<bool>,
    custom: RefCell<Option<CustomList>>,
    recent: RefCell<Vec<Destination>>,
    pinned_reads: Cell<u32>,
    document_reads: Cell<u32>,
    removed: RefCell<Vec<String>>,
}

impl Fake {
    fn set_stamp(&self, id: &str, automatic: Option<u64>, custom: Option<u64>) {
        self.stamps
            .borrow_mut()
            .insert(id.into(), Stamp { automatic, custom });
    }
}

struct Shared(Rc<Fake>);

impl Source for Shared {
    fn stamp(&self, app_id: &str) -> Stamp {
        self.0
            .stamps
            .borrow()
            .get(app_id)
            .copied()
            .unwrap_or_default()
    }

    fn pinned(&self, _: &str) -> Result<Vec<Destination>, Error> {
        self.0.pinned_reads.set(self.0.pinned_reads.get() + 1);
        if self.0.pinned_fails.get() {
            return Err(Error::File("bad DestList"));
        }
        Ok(self.0.pinned.borrow().clone())
    }

    fn custom(&self, _: &str) -> Result<CustomList, Error> {
        self.0
            .custom
            .borrow()
            .clone()
            .ok_or(Error::File("no custom file"))
    }

    fn documents(&self, _: &str, kind: Known, _: u32) -> Result<Vec<Destination>, Error> {
        self.0.document_reads.set(self.0.document_reads.get() + 1);
        match kind {
            Known::Recent => Ok(self.0.recent.borrow().clone()),
            Known::Frequent => Ok(Vec::new()),
        }
    }

    fn remove(&self, _: &str, parsing_name: &str) -> Result<bool, Error> {
        self.0.removed.borrow_mut().push(parsing_name.into());
        Ok(true)
    }
}

fn doc(label: &str) -> Destination {
    Destination {
        label: label.into(),
        parsing_name: format!(r"C:\{label}.txt"),
        ..Destination::default()
    }
}

fn request(ticket: u64, ids: &[&str]) -> JumpRequest {
    JumpRequest {
        ticket,
        ids: ids.iter().map(|s| s.to_string()).collect(),
        per_section: 8,
        tracking: true,
        aumid: None,
        image: None,
    }
}

fn engine(fake: &Rc<Fake>) -> Engine<Shared> {
    Engine::new(
        Shared(fake.clone()),
        Box::new(|_, _, _| None),
        SharedMemory::default(),
    )
}

fn labels(answer: &Answer, at: usize) -> Vec<&str> {
    answer.list.sections[at]
        .items
        .iter()
        .map(|i| i.label.as_str())
        .collect()
}

#[test]
fn no_candidate_with_a_file_gives_an_empty_answer() {
    let fake = Rc::new(Fake::default());
    let answer = engine(&fake).answer(&request(5, &["a", "b"]));
    assert_eq!(answer.ticket, 5);
    assert_eq!(answer.app_id, None);
    assert!(answer.list.is_empty());
    assert_eq!(fake.document_reads.get(), 0);
}

#[test]
fn the_first_candidate_with_a_file_wins() {
    let fake = Rc::new(Fake::default());
    fake.set_stamp("second", Some(1), None);
    fake.set_stamp("third", Some(1), None);
    *fake.recent.borrow_mut() = vec![doc("r")];
    let answer = engine(&fake).answer(&request(1, &["first", "second", "third"]));
    assert_eq!(answer.app_id.as_deref(), Some("second"));
    assert_eq!(labels(&answer, 0), ["r"]);
}

#[test]
fn the_same_write_times_answer_from_the_cache() {
    let fake = Rc::new(Fake::default());
    fake.set_stamp("a", Some(1), Some(2));
    *fake.custom.borrow_mut() = Some(CustomList {
        sections: Vec::new(),
        whole: true,
    });
    *fake.recent.borrow_mut() = vec![doc("r")];
    let engine = engine(&fake);
    let first = engine.answer(&request(1, &["a"]));
    let reads = (fake.pinned_reads.get(), fake.document_reads.get());
    assert_eq!(reads, (1, 1));
    let second = engine.answer(&request(2, &["a"]));
    assert_eq!((fake.pinned_reads.get(), fake.document_reads.get()), reads);
    assert_eq!(second.list, first.list);
    assert_eq!(second.ticket, 2);
}

#[test]
fn a_changed_write_time_reads_again() {
    let fake = Rc::new(Fake::default());
    fake.set_stamp("a", Some(1), None);
    *fake.recent.borrow_mut() = vec![doc("old")];
    let engine = engine(&fake);
    assert_eq!(labels(&engine.answer(&request(1, &["a"])), 0), ["old"]);
    *fake.recent.borrow_mut() = vec![doc("new")];
    fake.set_stamp("a", Some(2), None);
    let answer = engine.answer(&request(2, &["a"]));
    assert_eq!(labels(&answer, 0), ["new"]);
    assert_eq!(fake.document_reads.get(), 2);
}

#[test]
fn tracking_and_row_count_shape_the_answer_without_a_new_read() {
    let fake = Rc::new(Fake::default());
    fake.set_stamp("a", Some(1), None);
    *fake.recent.borrow_mut() = vec![doc("a"), doc("b"), doc("c")];
    let engine = engine(&fake);
    let mut req = request(1, &["a"]);
    req.per_section = 2;
    assert_eq!(labels(&engine.answer(&req), 0), ["a", "b"]);
    req.tracking = false;
    assert!(engine.answer(&req).list.is_empty());
    req.tracking = true;
    req.per_section = 8;
    assert_eq!(labels(&engine.answer(&req), 0), ["a", "b", "c"]);
    assert_eq!(fake.document_reads.get(), 1);
}

#[test]
fn a_failed_pinned_read_leaves_the_other_sections() {
    let fake = Rc::new(Fake::default());
    fake.set_stamp("a", Some(1), None);
    fake.pinned_fails.set(true);
    *fake.recent.borrow_mut() = vec![doc("r")];
    let answer = engine(&fake).answer(&request(1, &["a"]));
    assert_eq!(answer.list.sections.len(), 1);
    assert_eq!(
        answer.list.sections[0].kind,
        SectionKind::Known(Known::Recent)
    );
}

#[test]
fn a_missing_automatic_file_reads_no_documents() {
    let fake = Rc::new(Fake::default());
    fake.set_stamp("a", None, Some(3));
    *fake.custom.borrow_mut() = Some(CustomList {
        sections: vec![FileSection {
            kind: Kind::Tasks,
            title: String::new(),
            items: vec![Destination {
                label: "Task".into(),
                parsing_name: r"C:\app.exe".into(),
                ..Destination::default()
            }],
        }],
        whole: true,
    });
    let answer = engine(&fake).answer(&request(1, &["a"]));
    assert_eq!(fake.document_reads.get(), 0);
    assert_eq!(fake.pinned_reads.get(), 0);
    assert_eq!(answer.list.sections[0].kind, SectionKind::Tasks);
}

#[test]
fn the_pick_gets_the_app_and_the_tasks() {
    let fake = Rc::new(Fake::default());
    fake.set_stamp("a", None, Some(3));
    let task = |l: &str| Destination {
        label: l.into(),
        parsing_name: r"C:\app.exe".into(),
        args: Some(l.into()),
        ..Destination::default()
    };
    *fake.custom.borrow_mut() = Some(CustomList {
        sections: vec![FileSection {
            kind: Kind::Tasks,
            title: String::new(),
            items: vec![task("one"), task("two")],
        }],
        whole: true,
    });
    let pick: PickNewWindow = Box::new(|aumid, image, tasks| {
        assert_eq!((aumid, image), (Some("Pkg!App"), Some(r"C:\app.exe")));
        tasks.iter().position(|t| t.label == "two")
    });
    let engine = Engine::new(Shared(fake), pick, SharedMemory::default());
    let mut req = request(1, &["a"]);
    req.aumid = Some("Pkg!App".into());
    req.image = Some(r"C:\app.exe".into());
    assert_eq!(labels(&engine.answer(&req), 0), ["one"]);
}

#[test]
fn remove_calls_the_source_and_drops_the_cache_entry() {
    let fake = Rc::new(Fake::default());
    fake.set_stamp("a", Some(1), None);
    *fake.recent.borrow_mut() = vec![doc("r")];
    let engine = engine(&fake);
    engine.answer(&request(1, &["a"]));
    assert!(engine.remove("a", r"C:\r.txt"));
    assert_eq!(*fake.removed.borrow(), [r"C:\r.txt"]);
    engine.answer(&request(2, &["a"]));
    assert_eq!(fake.document_reads.get(), 2);
}

fn answer(ticket: u64) -> Answer {
    Answer {
        ticket,
        app_id: None,
        list: JumpList::default(),
    }
}

#[test]
fn the_mailbox_gives_the_answer_of_the_ticket_and_drops_older_ones() {
    let mut mailbox = Mailbox::default();
    for t in [1, 2, 3] {
        mailbox.push(answer(t));
    }
    assert_eq!(mailbox.take(2).map(|a| a.ticket), Some(2));
    assert!(mailbox.take(2).is_none());
    assert!(mailbox.take(1).is_none());
    assert_eq!(mailbox.take(3).map(|a| a.ticket), Some(3));
}

#[test]
fn an_answer_that_is_not_there_yet_keeps_newer_ones() {
    let mut mailbox = Mailbox::default();
    mailbox.push(answer(5));
    assert!(mailbox.take(4).is_none());
    assert_eq!(mailbox.take(5).map(|a| a.ticket), Some(5));
}

#[test]
fn the_mailbox_holds_four_answers() {
    let mut mailbox = Mailbox::default();
    for t in 1..=6 {
        mailbox.push(answer(t));
    }
    assert!(mailbox.answers.iter().map(|a| a.ticket).eq(3..=6));
}

fn nothing_asked(ticket: u64) -> JumpRequest {
    JumpRequest {
        ticket,
        ids: vec![],
        per_section: 8,
        tracking: false,
        aumid: None,
        image: None,
    }
}

#[test]
fn the_thread_ends_after_the_idle_time_and_a_later_request_is_refused() {
    let (told, heard) = std::sync::mpsc::channel();
    let worker = Worker::spawn(
        System,
        move |ticket| {
            let _ = told.send(ticket);
        },
        Box::new(|_, _, _| None),
        Duration::from_millis(40),
        SharedMemory::default(),
    )
    .expect("the thread starts");
    assert!(worker.is_running());
    assert!(worker.request(nothing_asked(1)));
    assert_eq!(heard.recv_timeout(Duration::from_secs(5)), Ok(1));
    assert!(worker.take(1).is_some(), "the answer is in the mailbox");
    for _ in 0..500 {
        if !worker.is_running() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!worker.is_running(), "ended by itself");
    assert!(!worker.request(nothing_asked(2)), "refused, not lost");
    assert!(!worker.remove("app", "item"));
}
