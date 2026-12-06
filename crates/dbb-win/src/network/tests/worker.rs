use super::super::state::{attempt_done, attempt_failed, resolve, Wake};
use super::super::worker::{run, Backend};
use super::*;

#[test]
fn a_signal_change_wakes_only_when_the_bars_change() {
    // Quality 50 is 2 bars; 60 is still 2.
    assert_eq!(resolve(Wake::Signal, Some(60), 2), Wake::No);
    assert_eq!(resolve(Wake::Signal, Some(80), 2), Wake::Link);
    assert_eq!(resolve(Wake::Signal, Some(10), 2), Wake::Link);
    assert_eq!(
        resolve(Wake::Signal, Some(60), u8::MAX),
        Wake::Link,
        "nothing shown yet"
    );
    assert_eq!(
        resolve(Wake::Signal, None, 2),
        Wake::Link,
        "no data: read to be safe"
    );
}

#[test]
fn a_completion_with_a_reason_code_is_a_failure() {
    assert_eq!(resolve(Wake::Done, Some(0), 0), Wake::Done);
    assert_eq!(resolve(Wake::Done, None, 0), Wake::Done);
    assert_eq!(resolve(Wake::Done, Some(0x0002_8001), 0), Wake::Failed);
    assert_eq!(resolve(Wake::Failed, None, 0), Wake::Failed);
    assert_eq!(resolve(Wake::Link, Some(5), 0), Wake::Link);
}

#[test]
fn an_attempt_only_follows_what_was_asked_for_here() {
    use Attempt::{Connecting, Failed, None as Idle};
    assert_eq!(
        (
            attempt_done(Connecting),
            attempt_done(Idle),
            attempt_done(Failed)
        ),
        (Idle, Idle, Failed)
    );
    assert_eq!(
        (
            attempt_failed(Connecting),
            attempt_failed(Idle),
            attempt_failed(Failed)
        ),
        (Failed, Idle, Failed)
    );
}

fn up(bars: u8) -> State {
    State {
        available: true,
        connectivity: Connectivity::Internet,
        kind: Some(Kind::WiFi),
        wifi_adapter: true,
        bars,
        ..State::default()
    }
}

fn listed(bars: u8) -> State {
    State {
        listed: true,
        networks: vec![wifi("a", 50)],
        ..up(bars)
    }
}

/// The loop's system: scripted answers, and the jobs it sends itself after each read (so every job is a batch of
/// its own).
struct Fake {
    jobs: Sender<Job>,
    /// Sent one per read.
    script: std::collections::VecDeque<Job>,
    reads: std::collections::VecDeque<Option<State>>,
    binds: std::collections::VecDeque<bool>,
    connect_ok: bool,
    log: Vec<&'static str>,
}

impl Backend for Fake {
    fn bind(&mut self) -> bool {
        self.log.push("bind");
        self.binds.pop_front().unwrap_or(true)
    }
    fn read(&mut self, _: bool) -> Option<State> {
        self.log.push("read");
        if let Some(job) = self.script.pop_front() {
            self.jobs.send(job).unwrap();
        }
        self.reads.pop_front().unwrap_or_else(|| Some(up(3)))
    }
    fn scan(&mut self) {
        self.log.push("scan");
    }
    fn connect(&mut self, _: &GUID, _: &str) -> bool {
        self.log.push("connect");
        self.connect_ok
    }
}

/// Runs the loop on a fake as generation `generation` (`None`: the current one); returns the fake and the states
/// that the loop announced (as the shared state read at each `notify`).
fn run_fake(
    script: Vec<Job>,
    reads: Vec<Option<State>>,
    binds: Vec<bool>,
    connect_ok: bool,
    generation: Option<u64>,
) -> (Fake, Vec<State>) {
    let (jobs, queue) = channel();
    let mut fake = Fake {
        jobs,
        script: script.into(),
        reads: reads.into(),
        binds: binds.into(),
        connect_ok,
        log: Vec::new(),
    };
    let announced = std::cell::RefCell::new(Vec::new());
    let generation = generation.unwrap_or_else(|| GENERATION.load(Ordering::Acquire));
    run(generation, &queue, &mut fake, &|| {
        announced.borrow_mut().push(state())
    });
    (fake, announced.into_inner())
}

/// Resets the globals the loop writes (the tests run one at a time).
fn fresh() {
    stop();
    set_wanted(false);
}

#[test]
fn a_burst_of_jobs_is_one_read() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let (jobs, queue) = channel();
    for _ in 0..5 {
        jobs.send(Job::Refresh).unwrap();
    }
    jobs.send(Job::Backup).unwrap();
    drop(jobs);
    let (keep, _) = channel();
    let mut fake = Fake {
        jobs: keep,
        script: Default::default(),
        reads: Default::default(),
        binds: Default::default(),
        connect_ok: true,
        log: Vec::new(),
    };
    run(
        GENERATION.load(Ordering::Acquire),
        &queue,
        &mut fake,
        &|| {},
    );
    assert_eq!(
        fake.log,
        ["bind", "read"],
        "one bind for the backup wake, one read for all"
    );
}

#[test]
fn a_failed_read_binds_again_once_and_a_failed_bind_keeps_the_worker_waiting() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    // The first read answers; the backup wake finds the list manager gone and the bind fails: hidden, still alive;
    // the next wake binds again and shows the item.
    let script = vec![Job::Backup, Job::Refresh, Job::Stop];
    let reads = vec![Some(up(3)), None, None, Some(up(2))];
    let (fake, announced) = run_fake(script, reads, vec![false, true], true, None);
    assert_eq!(fake.log, ["read", "bind", "read", "read", "bind", "read"]);
    let shown: Vec<_> = announced.iter().map(|s| (s.available, s.bars)).collect();
    assert_eq!(
        shown,
        [(true, 3), (false, 0), (true, 2)],
        "visible, hidden, visible again"
    );
    assert_eq!(announced[1], State::default());
}

#[test]
fn a_read_that_fails_gets_one_bind_and_one_new_read() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let (fake, announced) = run_fake(
        vec![Job::Stop],
        vec![None, Some(up(1))],
        vec![true],
        true,
        None,
    );
    assert_eq!(fake.log, ["read", "bind", "read"]);
    assert_eq!(announced.len(), 1);
    assert_eq!(announced[0].bars, 1);
}

#[test]
fn a_scan_request_scans_once_and_reads_the_list() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    set_wanted(true);
    let reads = vec![Some(up(3)), Some(listed(3)), Some(up(3))];
    let (fake, announced) = run_fake(
        vec![Job::Scan, Job::ScanDone, Job::Stop],
        reads,
        vec![],
        true,
        None,
    );
    assert_eq!(
        fake.log,
        ["read", "scan", "read", "read"],
        "one scan, and the close does not scan"
    );
    // The close drops the list without a wake: the read without it equals what was kept.
    assert_eq!(announced.len(), 2);
    assert!(announced[1].listed);
    set_wanted(false);
}

#[test]
fn a_connect_shows_connecting_then_the_result_and_the_close_drops_it() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    set_wanted(true);
    let connect = || Job::Connect {
        interface: GUID::zeroed(),
        profile: "p".into(),
    };
    let script = vec![
        Job::Scan,
        connect(),
        Job::Failed,
        connect(),
        Job::Done,
        connect(),
        Job::Failed,
        Job::Stop,
    ];
    let (_, announced) = run_fake(script, vec![Some(listed(3)); 8], vec![], true, None);
    let seen: Vec<_> = announced.iter().map(|s| s.attempt).collect();
    assert_eq!(
        seen,
        [
            Attempt::None,
            Attempt::Connecting,
            Attempt::Failed,
            Attempt::Connecting,
            Attempt::None,
            Attempt::Connecting,
            Attempt::Failed
        ]
    );
    set_wanted(false);
}

#[test]
fn a_refused_connect_fails_at_once() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    set_wanted(true);
    let connect = Job::Connect {
        interface: GUID::zeroed(),
        profile: "p".into(),
    };
    let (_, announced) = run_fake(
        vec![Job::Scan, connect, Job::Stop],
        vec![Some(listed(3)); 3],
        vec![],
        false,
        None,
    );
    assert_eq!(announced.last().map(|s| s.attempt), Some(Attempt::Failed));
    set_wanted(false);
}

#[test]
fn a_stopped_worker_publishes_and_announces_nothing() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let old = GENERATION.load(Ordering::Acquire);
    stop();
    let (fake, announced) = run_fake(
        vec![Job::Refresh],
        vec![Some(up(3))],
        vec![],
        true,
        Some(old),
    );
    assert_eq!(
        fake.log,
        ["read"],
        "it read once, found itself stopped and left"
    );
    assert!(announced.is_empty());
    assert_eq!(state(), State::default());
}

#[test]
fn the_list_flag_is_read_under_the_lock_so_a_late_publish_cannot_bring_the_list_back() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let generation = GENERATION.load(Ordering::Acquire);
    set_wanted(true);
    let shown = publish(
        generation,
        State {
            attempt: Attempt::Connecting,
            ..listed(2)
        },
    )
    .unwrap();
    assert!(shown.listed && shown.attempt == Attempt::Connecting);
    assert_eq!(SHOWN_BARS.load(Ordering::Acquire), 2);
    assert_eq!(state(), shown);
    // The popover closes: the shared copy loses the list and the attempt at once ...
    set_wanted(false);
    assert!(state().networks.is_empty() && !state().listed && state().attempt == Attempt::None);
    assert!(state().available, "the rest of the state stays");
    // ... and a read that began before it cannot write them back.
    let late = publish(
        generation,
        State {
            attempt: Attempt::Connecting,
            ..listed(2)
        },
    )
    .unwrap();
    assert!(late.networks.is_empty() && !late.listed && late.attempt == Attempt::None);
    assert_eq!(state(), late);
    // A worker of an older generation writes nothing.
    assert!(publish(generation.wrapping_sub(1), up(0)).is_none());
    assert_eq!(state(), late);
}
