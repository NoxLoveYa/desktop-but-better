use std::collections::VecDeque;
use std::sync::mpsc::Receiver;

use super::super::model::{Detail, Probe, Timing};
use super::super::worker::{run, Backend, Bind};
use super::*;

const FAST: Timing = Timing {
    connect: Duration::from_millis(30),
    failed: Duration::from_millis(30),
    rebind_gap: Duration::from_millis(30),
};

/// The loop's system: scripted answers, and the jobs it sends itself at each call of `radio` and of `watch` (so that
/// every script entry is a batch of its own).
struct Fake {
    /// `None`: the test holds the only sender, and the loop ends when the queue is empty and the sender dropped.
    jobs: Option<Sender<Job>>,
    on_radio: VecDeque<Vec<Job>>,
    on_watch: VecDeque<Vec<Job>>,
    radios: VecDeque<RadioState>,
    binds: VecDeque<Bind>,
    switch_ok: bool,
    set_ok: bool,
    audio: bool,
    /// What the system answers to the permission request.
    access: Access,
    log: Vec<String>,
}

impl Fake {
    fn new(on_radio: Vec<Vec<Job>>) -> (Self, Receiver<Job>) {
        let (jobs, queue) = channel();
        let fake = Self {
            jobs: Some(jobs),
            on_radio: on_radio.into(),
            on_watch: VecDeque::new(),
            radios: VecDeque::new(),
            binds: VecDeque::new(),
            switch_ok: true,
            set_ok: true,
            audio: true,
            access: Access::Allowed,
            log: Vec::new(),
        };
        (fake, queue)
    }

    fn inject(&self, batch: Option<Vec<Job>>) {
        for job in batch.into_iter().flatten() {
            self.jobs.as_ref().unwrap().send(job).unwrap();
        }
    }

    fn count(&self, what: &str) -> usize {
        self.log.iter().filter(|l| *l == what).count()
    }
}

impl Backend for Fake {
    fn bind(&mut self) -> Bind {
        self.log.push("bind".into());
        self.binds
            .pop_front()
            .unwrap_or(Bind::Ready(Access::Allowed))
    }
    fn access(&mut self) -> Access {
        self.log.push("access".into());
        self.access
    }
    fn radio(&mut self) -> RadioState {
        self.log.push("radio".into());
        let batch = self.on_radio.pop_front();
        self.inject(batch);
        self.radios.pop_front().unwrap_or(RadioState::On)
    }
    fn set_radio(&mut self, on: bool) -> bool {
        self.log.push(format!("set_radio({on})"));
        self.set_ok
    }
    fn watch(&mut self, on: bool) {
        self.log.push(format!("watch({on})"));
        let batch = self.on_watch.pop_front();
        self.inject(batch);
    }
    fn details(&mut self, probes: &[Probe]) -> Vec<Detail> {
        self.log.push("details".into());
        probes
            .iter()
            .map(|p| Detail {
                id: p.id.clone(),
                audio: self.audio,
                gatt: None,
            })
            .collect()
    }
    fn battery_watch(&mut self, probes: &[Probe]) {
        self.log.push(format!("battery_watch({})", probes.len()));
    }
    fn switch(&mut self, probe: &Probe, connect: bool) -> bool {
        self.log.push(format!("switch({connect}) {}", probe.id));
        self.switch_ok
    }
}

/// Runs the loop on a fake as generation `generation` (`None`: the current one) until it stops; returns the fake and
/// the states that the loop announced (the shared state as read at each `notify`).
fn run_fake(
    mut fake: Fake,
    queue: &Receiver<Job>,
    timing: Timing,
    generation: Option<u64>,
) -> (Fake, Vec<State>) {
    let announced = std::cell::RefCell::new(Vec::new());
    let generation = generation.unwrap_or_else(|| GENERATION.load(Ordering::Acquire));
    run(generation, queue, &mut fake, timing, &|| {
        announced.borrow_mut().push(state())
    });
    (fake, announced.into_inner())
}

/// Resets the globals the loop writes (the tests run one at a time).
fn fresh() {
    stop();
}

fn added(id: &str, connected: bool) -> Job {
    Job::Added(info(id, "Buds", connected))
}

fn flip(id: &str, connected: bool) -> Job {
    Job::Updated(Info {
        id: id.into(),
        connected: Some(connected),
        ..Info::default()
    })
}

fn links(states: &[State]) -> Vec<Link> {
    states
        .iter()
        .filter_map(|s| s.devices.first().map(|d| d.link))
        .collect()
}

#[test]
fn a_burst_of_jobs_is_one_read() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let (mut fake, queue) = Fake::new(vec![]);
    let jobs = fake.jobs.take().unwrap();
    for _ in 0..5 {
        jobs.send(Job::Refresh).unwrap();
    }
    jobs.send(Job::Rebind).unwrap();
    // The queue has no sender left: the loop leaves when everything is read.
    drop(jobs);
    let (fake, announced) = run_fake(fake, &queue, FAST, None);
    assert_eq!(
        fake.log,
        ["bind", "radio", "watch(true)"],
        "one bind (the first job's, and the burst's), one read for all"
    );
    assert_eq!(announced.len(), 1);
}

#[test]
fn the_permission_is_asked_for_only_when_the_popover_opens() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let script = vec![vec![Job::Refresh], vec![Job::PopoverOpen], vec![Job::Stop]];
    let (mut fake, queue) = Fake::new(script);
    fake.binds.push_back(Bind::Ready(Access::Unknown));
    let (fake, announced) = run_fake(fake, &queue, FAST, None);
    let at = |what: &str| fake.log.iter().position(|l| l == what).unwrap();
    assert_eq!(fake.count("access"), 1);
    assert!(at("bind") < at("access"), "not at the bind");
    assert_eq!(announced.last().map(|s| s.access), Some(Access::Allowed));
    assert_eq!(announced[0].access, Access::Unknown, "until it is asked");
}

#[test]
fn a_bar_with_no_popover_never_asks_for_the_permission() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let (mut fake, queue) = Fake::new(vec![vec![Job::Refresh], vec![Job::Stop]]);
    fake.binds.push_back(Bind::Ready(Access::Unknown));
    let (fake, _) = run_fake(fake, &queue, FAST, None);
    assert_eq!(fake.count("access"), 0);
}

#[test]
fn an_unknown_answer_is_not_asked_again_until_the_popover_opens_anew() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let script = vec![
        vec![Job::PopoverOpen],
        vec![Job::Refresh],
        vec![Job::Refresh],
        vec![Job::PopoverClosed],
        vec![Job::PopoverOpen],
        vec![Job::Stop],
    ];
    let (mut fake, queue) = Fake::new(script);
    fake.binds.push_back(Bind::Ready(Access::Unknown));
    fake.access = Access::Unknown;
    let (fake, _) = run_fake(fake, &queue, FAST, None);
    assert_eq!(fake.count("access"), 2, "once per open");
}

#[test]
fn a_known_permission_is_not_asked_for_again() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let (fake, queue) = Fake::new(vec![vec![Job::PopoverOpen], vec![Job::Stop]]);
    let (fake, _) = run_fake(fake, &queue, FAST, None);
    assert_eq!(fake.count("access"), 0, "the bind already brought it");
}

#[test]
fn a_stopped_worker_publishes_and_announces_nothing() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let old = GENERATION.load(Ordering::Acquire);
    stop();
    let (fake, queue) = Fake::new(vec![vec![Job::Stop]]);
    let (fake, announced) = run_fake(fake, &queue, FAST, Some(old));
    assert_eq!(
        fake.log,
        ["bind", "radio", "watch(true)"],
        "it read once, found itself stopped and left"
    );
    assert!(announced.is_empty());
    assert_eq!(state(), State::default());
}

#[test]
fn a_stop_job_ends_the_loop() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let (fake, queue) = Fake::new(vec![vec![Job::Stop]]);
    let (fake, announced) = run_fake(fake, &queue, FAST, None);
    assert_eq!(fake.count("radio"), 1, "nothing is read after the stop");
    assert_eq!(announced.len(), 1);
}

#[test]
fn a_repeat_does_not_notify() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let script = vec![
        vec![Job::Refresh, Job::Refresh],
        vec![added("a", false), added("a", false)],
        vec![Job::Refresh],
        vec![Job::Stop],
    ];
    let (fake, queue) = Fake::new(script);
    let (_, announced) = run_fake(fake, &queue, FAST, None);
    let shown: Vec<_> = announced.iter().map(|s| s.devices.len()).collect();
    assert_eq!(
        shown,
        [0, 1],
        "the first state, then the device; the rest repeats"
    );
}

#[test]
fn connect_shows_connecting_then_connected() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let script = vec![
        vec![added("a", false), Job::PopoverOpen],
        vec![Job::Connect("a".into())],
        vec![flip("a", true)],
        vec![Job::Stop],
    ];
    let (fake, queue) = Fake::new(script);
    let (fake, announced) = run_fake(fake, &queue, FAST, None);
    assert_eq!(announced.len(), 4);
    assert!(announced[1].devices[0].audio && announced[1].detailed);
    assert_eq!(
        links(&announced),
        [Link::Idle, Link::Connecting, Link::Idle]
    );
    assert!(announced[3].devices[0].connected && announced[3].any_connected());
    assert_eq!(fake.count("switch(true) a"), 1);
    assert_eq!(
        fake.count("details"),
        2,
        "once at the open, once for the flip"
    );
}

#[test]
fn a_connect_that_comes_to_nothing_fails_at_the_deadline_and_then_clears() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let script = vec![
        vec![added("a", false), Job::PopoverOpen],
        vec![Job::Connect("a".into())],
        vec![],
        vec![],
        vec![Job::Stop],
    ];
    let (fake, queue) = Fake::new(script);
    let begun = Instant::now();
    let (_, announced) = run_fake(fake, &queue, FAST, None);
    assert_eq!(
        links(&announced),
        [Link::Idle, Link::Connecting, Link::Failed, Link::Idle]
    );
    assert!(
        begun.elapsed() >= Duration::from_millis(60),
        "30 ms to fail, 30 ms to clear"
    );
}

#[test]
fn a_refused_connect_fails_at_once() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let script = vec![
        vec![added("a", false), Job::PopoverOpen],
        vec![Job::Connect("a".into())],
        vec![],
        vec![Job::Stop],
    ];
    let (mut fake, queue) = Fake::new(script);
    fake.switch_ok = false;
    let (_, announced) = run_fake(fake, &queue, FAST, None);
    assert_eq!(links(&announced), [Link::Idle, Link::Failed, Link::Idle]);
}

#[test]
fn a_disconnect_shows_disconnecting_and_a_connect_of_a_connected_device_does_nothing() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let script = vec![
        vec![added("a", true), Job::PopoverOpen],
        vec![Job::Connect("a".into()), Job::Disconnect("a".into())],
        vec![flip("a", false)],
        vec![Job::Stop],
    ];
    let (fake, queue) = Fake::new(script);
    let (fake, announced) = run_fake(fake, &queue, FAST, None);
    assert_eq!(
        links(&announced),
        [Link::Idle, Link::Disconnecting, Link::Idle]
    );
    assert_eq!(fake.count("switch(false) a"), 1);
    assert_eq!(fake.count("switch(true) a"), 0);
}

#[test]
fn nothing_connects_while_the_popover_is_closed() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let script = vec![
        vec![added("a", false)],
        vec![Job::Connect("a".into())],
        vec![Job::Stop],
    ];
    let (fake, queue) = Fake::new(script);
    let (fake, _) = run_fake(fake, &queue, FAST, None);
    assert_eq!(fake.count("switch(true) a"), 0);
    assert_eq!(fake.count("details"), 0);
}

#[test]
fn the_radio_going_off_drops_the_connected_flags_and_stops_the_watcher() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let script = vec![
        vec![added("a", true)],
        vec![Job::Refresh],
        vec![flip("a", true)],
        vec![Job::Refresh],
        vec![Job::Stop],
    ];
    let (mut fake, queue) = Fake::new(script);
    fake.radios = [
        RadioState::On,
        RadioState::On,
        RadioState::Off,
        RadioState::Off,
        RadioState::On,
    ]
    .into();
    let (fake, announced) = run_fake(fake, &queue, FAST, None);
    let shown: Vec<_> = announced
        .iter()
        .map(|s| (s.radio, s.devices.len(), s.any_connected()))
        .collect();
    assert_eq!(
        shown,
        [
            (RadioState::On, 0, false),
            (RadioState::On, 1, true),
            (RadioState::Off, 0, false),
            (RadioState::On, 0, false),
        ],
        "the stale update while off changed nothing"
    );
    assert_eq!(
        fake.log,
        [
            "bind",
            "radio",
            "watch(true)",
            "radio",
            "radio",
            "watch(false)",
            "radio",
            "radio",
            "watch(true)"
        ]
    );
}

#[test]
fn a_bind_waits_out_its_gap() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let timing = Timing {
        rebind_gap: Duration::from_millis(150),
        ..FAST
    };
    let (fake, queue) = Fake::new(vec![vec![Job::Rebind], vec![], vec![Job::Stop]]);
    let begun = Instant::now();
    let (fake, _) = run_fake(fake, &queue, timing, None);
    assert!(begun.elapsed() >= Duration::from_millis(150));
    assert_eq!(
        fake.log,
        [
            "bind",
            "radio",
            "watch(true)",
            "radio",
            "bind",
            "radio",
            "watch(true)"
        ],
        "the second bind came after the gap, not at the event"
    );
}

#[test]
fn a_lost_watcher_shows_unknown_and_binds_again_on_the_next_radio_event() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let timing = Timing {
        rebind_gap: Duration::from_millis(150),
        ..FAST
    };
    let (mut fake, queue) = Fake::new(vec![vec![Job::WatcherLost], vec![Job::Stop]]);
    fake.on_watch = vec![vec![], vec![Job::Refresh], vec![]].into();
    let (fake, announced) = run_fake(fake, &queue, timing, None);
    let radios: Vec<_> = announced.iter().map(|s| s.radio).collect();
    assert_eq!(
        radios,
        [RadioState::On, RadioState::Unknown, RadioState::On]
    );
    assert!(
        announced[1].available,
        "the item stays, with the plain glyph"
    );
    assert_eq!(
        fake.log,
        [
            "bind",
            "radio",
            "watch(true)",
            "watch(false)",
            "bind",
            "radio",
            "watch(true)"
        ]
    );
}

#[test]
fn no_adapter_hides_the_item_and_a_radio_that_arrives_shows_it() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let timing = Timing {
        rebind_gap: Duration::from_millis(1),
        ..FAST
    };
    let (mut fake, queue) = Fake::new(vec![]);
    fake.binds = [Bind::Missing].into();
    let jobs = fake.jobs.clone().unwrap();
    // The arrival comes after the first publication, which a script cannot time: a thread sends it.
    let late = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        jobs.send(Job::Rebind).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        jobs.send(Job::Stop).unwrap();
    });
    let (fake, announced) = run_fake(fake, &queue, timing, None);
    late.join().unwrap();
    assert_eq!(fake.log[0], "bind");
    assert_eq!(fake.count("bind"), 2);
    assert!(
        announced.iter().all(|s| s.available),
        "the hidden state is the one nobody is told about"
    );
    assert_eq!(announced.last().map(|s| s.radio), Some(RadioState::On));
}

#[test]
fn a_failed_switch_counts_and_a_good_one_changes_nothing_by_itself() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let (mut fake, queue) = Fake::new(vec![vec![Job::SetRadio(true)], vec![Job::Stop]]);
    fake.set_ok = false;
    let (fake, announced) = run_fake(fake, &queue, FAST, None);
    assert_eq!(fake.count("set_radio(true)"), 1);
    assert_eq!(announced.len(), 2);
    assert_eq!(announced[1].set_failed, 1);

    fresh();
    let (fake, queue) = Fake::new(vec![vec![Job::SetRadio(false)], vec![Job::Stop]]);
    let (_, announced) = run_fake(fake, &queue, FAST, None);
    assert_eq!(
        announced.len(),
        1,
        "the radio is read as it was: nothing to tell"
    );
}

#[test]
fn the_battery_follows_the_popover() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let script = vec![
        vec![added("a", true), Job::PopoverOpen],
        vec![Job::Battery {
            id: "a".into(),
            level: Some(64),
        }],
        vec![Job::PopoverClosed],
        vec![Job::Stop],
    ];
    let (fake, queue) = Fake::new(script);
    let (fake, announced) = run_fake(fake, &queue, FAST, None);
    let shown: Vec<_> = announced
        .iter()
        .filter_map(|s| s.devices.first().map(|d| (s.detailed, d.battery)))
        .collect();
    assert_eq!(shown, [(true, None), (true, Some(64)), (false, None)]);
    assert_eq!(
        fake.count("details"),
        1,
        "a battery level does not read the details again"
    );
    assert_eq!(
        fake.log.iter().filter(|l| *l == "battery_watch(0)").count(),
        1
    );
}
