use std::sync::atomic::AtomicUsize;
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;

use super::super::coalesce::MIN_GAP;
use super::*;
use crate::display::Job;

/// What the fake monitor saw and what it answers.
#[derive(Default)]
struct Script {
    /// `(current, max)` per physical monitor; `None`: the read fails.
    reads: Vec<Option<(u32, u32)>>,
    read_calls: AtomicUsize,
    writes_fail: bool,
    drops: AtomicUsize,
}

struct Fake {
    script: Arc<Script>,
    /// `(raw, when)` of every write.
    wrote: Sender<(u32, Instant)>,
}

impl Bus for Fake {
    fn open(&mut self) -> usize {
        self.script.reads.len()
    }
    fn read(&mut self, index: usize) -> Option<(u32, u32)> {
        self.script.read_calls.fetch_add(1, Ordering::SeqCst);
        self.script.reads[index]
    }
    fn write(&mut self, _: usize, raw: u32) -> bool {
        let _ = self.wrote.send((raw, Instant::now()));
        !self.script.writes_fail
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.script.drops.fetch_add(1, Ordering::SeqCst);
    }
}

struct Rig {
    jobs: Sender<Job>,
    shared: Arc<Shared>,
    script: Arc<Script>,
    wrote: Receiver<(u32, Instant)>,
    notified: Receiver<()>,
    thread: JoinHandle<()>,
}

const WAIT: Duration = Duration::from_secs(5);

fn rig(reads: Vec<Option<(u32, u32)>>, writes_fail: bool, open: bool, idle: Duration) -> Rig {
    let script = Arc::new(Script {
        reads,
        writes_fail,
        ..Script::default()
    });
    let shared = Arc::new(Shared::new(7));
    let (jobs, queue) = channel();
    let (wrote_tx, wrote) = channel();
    let (note_tx, notified) = channel();
    let bus = Fake {
        script: Arc::clone(&script),
        wrote: wrote_tx,
    };
    let thread = {
        let shared = Arc::clone(&shared);
        std::thread::spawn(move || {
            let notify = move || {
                let _ = note_tx.send(());
            };
            let cx = Context {
                generation: 7,
                shared: &shared,
                notify: &notify,
                open,
                idle,
            };
            let leave = &mut || queue.try_recv().ok();
            run(cx, bus, &queue, leave);
        })
    };
    Rig {
        jobs,
        shared,
        script,
        wrote,
        notified,
        thread,
    }
}

impl Rig {
    /// What `ddc::write` does: the mailbox, and a job when it was empty.
    fn want(&self, percent: u8) {
        if self.shared.mailbox().replace(percent).is_none() {
            self.jobs.send(Job::Write).unwrap();
        }
    }

    fn shown(&self) -> Brightness {
        self.shared.slot().brightness
    }

    fn end(self) -> Arc<Script> {
        let _ = self.jobs.send(Job::Stop);
        self.thread.join().unwrap();
        self.script
    }
}

fn probe(read: Option<(u32, u32)>) -> Brightness {
    let rig = rig(vec![read], false, true, IDLE);
    rig.jobs.send(Job::Read).unwrap();
    rig.notified.recv_timeout(WAIT).unwrap();
    let shown = rig.shown();
    rig.end();
    shown
}

#[test]
fn the_probe_reads_percent_and_clamps() {
    assert_eq!(probe(Some((80, 100))), Brightness::Level { percent: 80 });
    assert_eq!(probe(Some((128, 255))), Brightness::Level { percent: 50 });
    assert_eq!(probe(Some((7, 50))), Brightness::Level { percent: 14 });
    assert_eq!(probe(Some((130, 100))), Brightness::Level { percent: 100 });
}

#[test]
fn a_monitor_without_a_range_is_unsupported() {
    assert_eq!(probe(Some((0, 0))), Brightness::Unsupported);
}

#[test]
fn a_read_is_tried_twice_then_unsupported() {
    let rig = rig(vec![None], false, true, IDLE);
    rig.jobs.send(Job::Read).unwrap();
    rig.notified.recv_timeout(WAIT).unwrap();
    assert_eq!(rig.shown(), Brightness::Unsupported);
    let script = rig.end();
    assert_eq!(script.read_calls.load(Ordering::SeqCst), 2);
}

#[test]
fn a_read_that_answers_is_not_repeated() {
    let rig = rig(vec![Some((10, 100))], false, true, IDLE);
    rig.jobs.send(Job::Read).unwrap();
    rig.notified.recv_timeout(WAIT).unwrap();
    let script = rig.end();
    assert_eq!(script.read_calls.load(Ordering::SeqCst), 1);
}

#[test]
fn a_burst_of_writes_ends_on_the_last_value_with_the_gap_kept() {
    let rig = rig(vec![Some((10, 255))], false, true, IDLE);
    rig.jobs.send(Job::Read).unwrap();
    rig.notified.recv_timeout(WAIT).unwrap();
    for percent in [10, 20, 30, 40, 50, 60, 70] {
        rig.want(percent);
    }
    let last = to_raw(70, 255);
    let mut seen = Vec::new();
    while let Ok((raw, when)) = rig.wrote.recv_timeout(Duration::from_millis(400)) {
        seen.push((raw, when));
        if raw == last {
            break;
        }
    }
    assert_eq!(seen.last().map(|s| s.0), Some(last), "{seen:?}");
    assert!(seen.len() < 7, "a burst is coalesced: {seen:?}");
    for pair in seen.windows(2) {
        assert!(pair[1].1 - pair[0].1 >= MIN_GAP, "{seen:?}");
    }
    rig.end();
}

#[test]
fn three_failed_commands_in_a_row_are_not_responding() {
    let rig = rig(vec![Some((10, 100))], true, true, IDLE);
    rig.jobs.send(Job::Read).unwrap();
    rig.notified.recv_timeout(WAIT).unwrap();
    rig.want(20);
    // The command and its one retry.
    rig.wrote.recv_timeout(WAIT).unwrap();
    rig.wrote.recv_timeout(WAIT).unwrap();
    assert_eq!(rig.shown(), Brightness::Level { percent: 10 });
    rig.want(30);
    rig.wrote.recv_timeout(WAIT).unwrap();
    rig.notified.recv_timeout(WAIT).unwrap();
    assert_eq!(rig.shown(), Brightness::NotResponding);
    // No more writes until the next open.
    rig.want(40);
    assert!(rig.wrote.recv_timeout(Duration::from_millis(200)).is_err());
    // A new open reads again and starts the counting over.
    rig.jobs.send(Job::Read).unwrap();
    rig.notified.recv_timeout(WAIT).unwrap();
    assert_eq!(rig.shown(), Brightness::Level { percent: 10 });
    rig.end();
}

#[test]
fn several_physical_monitors_get_the_percent_in_their_own_range() {
    let rig = rig(vec![Some((10, 100)), Some((10, 255))], false, true, IDLE);
    rig.jobs.send(Job::Read).unwrap();
    rig.notified.recv_timeout(WAIT).unwrap();
    rig.want(50);
    let a = rig.wrote.recv_timeout(WAIT).unwrap().0;
    let b = rig.wrote.recv_timeout(WAIT).unwrap().0;
    assert_eq!((a, b), (50, 128));
    rig.end();
}

#[test]
fn a_write_before_the_probe_waits_for_it() {
    let rig = rig(vec![Some((10, 100))], false, true, IDLE);
    rig.want(60);
    rig.jobs.send(Job::Read).unwrap();
    assert_eq!(rig.wrote.recv_timeout(WAIT).unwrap().0, 60);
    rig.end();
}

#[test]
fn an_unsupported_monitor_takes_no_writes() {
    let rig = rig(vec![None], false, true, IDLE);
    rig.jobs.send(Job::Read).unwrap();
    rig.notified.recv_timeout(WAIT).unwrap();
    rig.want(60);
    assert!(rig.wrote.recv_timeout(Duration::from_millis(200)).is_err());
    rig.end();
}

#[test]
fn a_closed_popover_lets_the_worker_leave_after_the_idle_time_and_frees_the_handles() {
    let rig = rig(
        vec![Some((10, 100))],
        false,
        false,
        Duration::from_millis(30),
    );
    rig.jobs.send(Job::Read).unwrap();
    rig.thread.join().unwrap();
    assert_eq!(rig.script.drops.load(Ordering::SeqCst), 1);
}

#[test]
fn an_open_popover_keeps_the_worker_and_closing_it_starts_the_wait() {
    let rig = rig(
        vec![Some((10, 100))],
        false,
        true,
        Duration::from_millis(30),
    );
    rig.jobs.send(Job::Read).unwrap();
    rig.notified.recv_timeout(WAIT).unwrap();
    std::thread::sleep(Duration::from_millis(150));
    assert!(!rig.thread.is_finished());
    rig.jobs.send(Job::Watch(false)).unwrap();
    rig.thread.join().unwrap();
}

#[test]
fn stop_frees_the_handles() {
    let rig = rig(vec![Some((10, 100))], false, true, IDLE);
    rig.jobs.send(Job::Read).unwrap();
    rig.notified.recv_timeout(WAIT).unwrap();
    assert_eq!(rig.end().drops.load(Ordering::SeqCst), 1);
}

#[test]
fn a_worker_that_was_given_up_publishes_nothing() {
    let rig = rig(vec![Some((10, 100))], false, true, IDLE);
    rig.shared.generation.store(0, Ordering::Release);
    rig.jobs.send(Job::Read).unwrap();
    let Rig {
        shared,
        notified,
        thread,
        ..
    } = rig;
    thread.join().unwrap();
    assert_eq!(
        shared.slot().brightness,
        Brightness::Checking { cached: None }
    );
    assert!(notified.try_recv().is_err());
}

/// A worker that has probed one monitor (range 0 to 100) and shows 50, driven by hand: `send` runs on this thread.
fn probed<'a>(shared: &'a Shared, notify: &'a dyn Fn()) -> Worker<'a, Fake> {
    shared.slot().brightness = Brightness::Level { percent: 50 };
    let (wrote, _) = channel();
    Worker {
        cx: Context {
            generation: 7,
            shared,
            notify,
            open: true,
            idle: IDLE,
        },
        bus: Fake {
            script: Arc::new(Script::default()),
            wrote,
        },
        max: vec![100],
        opened: true,
        coalescer: Coalescer::default(),
        health: Health::default(),
        writes_off: false,
    }
}

#[test]
fn a_finished_write_is_the_level_when_nothing_newer_waits() {
    let shared = Shared::new(7);
    let told = AtomicUsize::new(0);
    let notify = || {
        told.fetch_add(1, Ordering::SeqCst);
    };
    let mut w = probed(&shared, &notify);
    w.send(30);
    assert_eq!(shared.slot().brightness, Brightness::Level { percent: 30 });
    assert_eq!(told.load(Ordering::SeqCst), 1);
}

#[test]
fn a_finished_write_with_a_newer_value_in_the_mailbox_is_not_published() {
    let shared = Shared::new(7);
    let told = AtomicUsize::new(0);
    let notify = || {
        told.fetch_add(1, Ordering::SeqCst);
    };
    let mut w = probed(&shared, &notify);
    // The drag is ahead: 40 waits while 30 goes out.
    *shared.mailbox() = Some(40);
    w.send(30);
    assert_eq!(
        shared.slot().brightness,
        Brightness::Level { percent: 50 },
        "the thumb does not go back to 30"
    );
    assert_eq!(told.load(Ordering::SeqCst), 0);
    // The newer value goes out next and is the level.
    w.take_mailbox();
    assert_eq!(w.coalescer.take(Instant::now() + MIN_GAP), Take::Send(40));
    w.send(40);
    assert_eq!(shared.slot().brightness, Brightness::Level { percent: 40 });
    assert_eq!(told.load(Ordering::SeqCst), 1);
}

#[test]
fn a_finished_write_with_a_newer_value_in_the_coalescer_is_not_published() {
    let shared = Shared::new(7);
    let notify = || {};
    let mut w = probed(&shared, &notify);
    w.coalescer.offer(40);
    w.send(30);
    assert_eq!(shared.slot().brightness, Brightness::Level { percent: 50 });
    // The write counted as a success all the same.
    assert!(w.coalescer.has_pending());
}

#[test]
fn stalled_after_two_seconds_in_one_call() {
    let shared = Shared::new(1);
    let t0 = Instant::now();
    assert!(!shared.stalled(t0));
    shared.slot().busy_since = Some(t0);
    assert!(!shared.stalled(t0 + STALL - Duration::from_millis(1)));
    assert!(shared.stalled(t0 + STALL));
}
