//! Helpers of the launcher's tests: a temporary folder for the settings and history files, and fakes for everything
//! that leaves the process (workers, launches, the power call), so no test starts, opens or shuts down anything.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use dbb_config::Settings;
use dbb_launcher::intent::{ProcRef, Target};
use dbb_win::process::ProcInfo;
use dbb_win::session::{PowerAction, PowerError};

use super::act::{EndDone, PowerDone, RunDone, Runner};
use super::commands::run::RunError;
use super::commands::Ended;
use super::sources::{FileIndex, Guard, Mailbox, Os};
use super::windows::WinEnv;
use super::{Launcher, Parts};
use crate::apps::launch::{Line, Target as LaunchTarget};
use crate::apps::{AppId, Hwnd};

/// A folder under the system's temp folder, removed when dropped.
pub(super) struct TempDir(PathBuf);

impl TempDir {
    pub(super) fn new(what: &str) -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "dbb-launcher-test-{what}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("the test's temp folder");
        Self(dir)
    }

    pub(super) fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One call the fake runner took.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Call {
    Launch(LaunchTarget),
    Elevated(LaunchTarget),
    Reveal(String),
    Copy(String),
    Power(PowerAction),
    /// A typed line handed over to run.
    RunLine {
        line: String,
        admin: bool,
    },
    /// A prepared line (a URL, the `taskkill`) and what the log calls it.
    Execute(Line, &'static str),
    Close(i64),
    End(Vec<ProcRef>),
}

/// A runner that records its calls and answers a power call at once with `power_answer`, a run with `run_answer`
/// and an end with `end_refused` and `end_list`.
#[derive(Clone)]
pub(super) struct FakeRunner {
    pub calls: Rc<RefCell<Vec<Call>>>,
    /// The `app` flag of each launch, in order.
    pub launched_as_app: Rc<RefCell<Vec<bool>>>,
    pub power_answer: Rc<RefCell<Result<(), PowerError>>>,
    pub run_answer: Rc<RefCell<Result<(), RunError>>>,
    pub end_refused: Rc<RefCell<Vec<ProcRef>>>,
    pub end_list: Rc<RefCell<Vec<ProcInfo>>>,
    /// The System32 folder the runner reports.
    pub system_dir: Rc<RefCell<Option<String>>>,
}

impl FakeRunner {
    pub(super) fn new() -> Self {
        Self {
            calls: Rc::default(),
            launched_as_app: Rc::default(),
            power_answer: Rc::new(RefCell::new(Ok(()))),
            run_answer: Rc::new(RefCell::new(Ok(()))),
            end_refused: Rc::default(),
            end_list: Rc::default(),
            system_dir: Rc::new(RefCell::new(Some(r"C:\Windows\System32".into()))),
        }
    }

    pub(super) fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
    }
}

impl Runner for FakeRunner {
    fn launch(&self, target: LaunchTarget, app: bool) {
        self.launched_as_app.borrow_mut().push(app);
        self.calls.borrow_mut().push(Call::Launch(target));
    }

    fn launch_elevated(&self, target: LaunchTarget) {
        self.calls.borrow_mut().push(Call::Elevated(target));
    }

    fn reveal(&self, path: String) {
        self.calls.borrow_mut().push(Call::Reveal(path));
    }

    fn copy(&self, text: String) {
        self.calls.borrow_mut().push(Call::Copy(text));
    }

    fn power(&self, action: PowerAction, done: PowerDone) {
        self.calls.borrow_mut().push(Call::Power(action));
        done(self.power_answer.borrow().clone());
    }

    fn run_line(&self, line: String, admin: bool, done: RunDone) {
        self.calls.borrow_mut().push(Call::RunLine { line, admin });
        done(self.run_answer.borrow().clone());
    }

    fn execute(&self, line: Line, what: &'static str) {
        self.calls.borrow_mut().push(Call::Execute(line, what));
    }

    fn system_dir(&self) -> Option<String> {
        self.system_dir.borrow().clone()
    }

    fn close_window(&self, hwnd: i64) {
        self.calls.borrow_mut().push(Call::Close(hwnd));
    }

    fn end_processes(&self, procs: Vec<ProcRef>, done: EndDone) {
        self.calls.borrow_mut().push(Call::End(procs));
        done(Ended {
            refused: self.end_refused.borrow().clone(),
            list: self.end_list.borrow().clone(),
        });
    }
}

/// A files worker that records its queries and releases.
#[derive(Clone, Default)]
pub(super) struct FakeIndex {
    pub queries: Rc<RefCell<Vec<(u64, String)>>>,
    pub releases: Rc<Cell<usize>>,
}

impl FileIndex for FakeIndex {
    fn query(&self, generation: u64, sql: String) {
        self.queries.borrow_mut().push((generation, sql));
    }

    fn release(&self) {
        self.releases.set(self.releases.get() + 1);
    }
}

/// A worker that says when it is stopped.
struct FakeGuard(&'static str, mpsc::Sender<&'static str>);

impl Drop for FakeGuard {
    fn drop(&mut self) {
        let _ = self.1.send(self.0);
    }
}

/// An [`Os`] that starts nothing: it logs what it was asked and answers its facts from cells.
pub(super) struct FakeOs {
    pub log: Rc<RefCell<Vec<String>>>,
    pub tracking: Rc<Cell<bool>>,
    pub today: Rc<Cell<u32>>,
    /// The Windows Update worker cannot be started.
    pub refuse_updates: Rc<Cell<bool>>,
    /// The run words worker cannot be started.
    pub refuse_words: Rc<Cell<bool>>,
    pub tick: Rc<Cell<u32>>,
    pub index: FakeIndex,
    pub stops: mpsc::Sender<&'static str>,
}

impl Os for FakeOs {
    fn start_apps(&self, _: Arc<Mailbox>, epoch: u64) -> Guard {
        self.log.borrow_mut().push(format!("apps {epoch}"));
        Box::new(FakeGuard("apps", self.stops.clone()))
    }

    fn start_cpl(&self, _: Arc<Mailbox>, epoch: u64) -> Guard {
        self.log.borrow_mut().push(format!("cpl {epoch}"));
        Box::new(FakeGuard("cpl", self.stops.clone()))
    }

    fn start_index(&self, _: Arc<Mailbox>) -> Box<dyn FileIndex> {
        self.log.borrow_mut().push("index".into());
        Box::new(self.index.clone())
    }

    fn read_settings(&self, _: Arc<Mailbox>, epoch: u64) {
        self.log.borrow_mut().push(format!("settings {epoch}"));
    }

    fn read_recent(&self, _: Arc<Mailbox>, token: u64) {
        self.log.borrow_mut().push(format!("recent {token}"));
    }

    fn read_places(&self, _: Arc<Mailbox>, epoch: u64) {
        self.log.borrow_mut().push(format!("places {epoch}"));
    }

    fn ask_updates(&self, _: Arc<Mailbox>, epoch: u64) -> bool {
        self.log.borrow_mut().push(format!("updates {epoch}"));
        !self.refuse_updates.get()
    }

    fn read_user(&self, _: Arc<Mailbox>) {
        self.log.borrow_mut().push("user".into());
    }

    fn read_procs(&self, _: Arc<Mailbox>, token: u64) {
        self.log.borrow_mut().push(format!("procs {token}"));
    }

    fn read_run_words(&self, _: Arc<Mailbox>, token: u64) -> bool {
        self.log.borrow_mut().push(format!("words {token}"));
        !self.refuse_words.get()
    }

    fn tick(&self) -> u32 {
        self.tick.get()
    }

    fn recent_tracking(&self) -> bool {
        self.tracking.get()
    }

    fn decimal(&self) -> char {
        ','
    }

    fn today(&self) -> u32 {
        self.today.get()
    }

    fn user_fallback(&self) -> String {
        "fallback".into()
    }
}

/// A launcher over the fakes, its files in a temp folder, and the handles to look at what it did.
pub(super) struct Harness {
    pub launcher: Launcher,
    pub dir: TempDir,
    pub log: Rc<RefCell<Vec<String>>>,
    pub runner: FakeRunner,
    pub index: FakeIndex,
    pub tracking: Rc<Cell<bool>>,
    pub refuse_updates: Rc<Cell<bool>>,
    pub refuse_words: Rc<Cell<bool>>,
    pub tick: Rc<Cell<u32>>,
    pub now: Rc<Cell<Instant>>,
    pub stopped: mpsc::Receiver<&'static str>,
    pub posts: Arc<AtomicUsize>,
    start: Instant,
}

impl Harness {
    pub(super) fn new(settings: &Settings) -> Self {
        let dir = TempDir::new("launcher");
        let (stops, stopped) = mpsc::channel();
        let log = Rc::new(RefCell::new(Vec::new()));
        let tracking = Rc::new(Cell::new(true));
        let refuse_updates = Rc::new(Cell::new(false));
        let refuse_words = Rc::new(Cell::new(false));
        let tick = Rc::new(Cell::new(1_000));
        let index = FakeIndex::default();
        let runner = FakeRunner::new();
        let start = Instant::now();
        let now = Rc::new(Cell::new(start));
        let posts = Arc::new(AtomicUsize::new(0));
        let os = FakeOs {
            log: Rc::clone(&log),
            tracking: Rc::clone(&tracking),
            today: Rc::new(Cell::new(20_000)),
            refuse_updates: Rc::clone(&refuse_updates),
            refuse_words: Rc::clone(&refuse_words),
            tick: Rc::clone(&tick),
            index: index.clone(),
            stops,
        };
        let (clock, counted) = (Rc::clone(&now), Arc::clone(&posts));
        let parts = Parts {
            os: Box::new(os),
            runner: Box::new(runner.clone()),
            post: Box::new(move || {
                counted.fetch_add(1, Ordering::SeqCst);
                true
            }),
            clock: Box::new(move || clock.get()),
            settings_file: Some(dir.path("settings.json")),
            history_file: Some(dir.path("launcher-history.json")),
        };
        Self {
            launcher: Launcher::with_parts(settings, parts),
            dir,
            log,
            runner,
            index,
            tracking,
            refuse_updates,
            refuse_words,
            tick,
            now,
            stopped,
            posts,
            start,
        }
    }

    /// Moves the fake clock `secs` seconds on from the start.
    pub(super) fn at(&self, secs: u64) -> Instant {
        let t = self.start + Duration::from_secs(secs);
        self.now.set(t);
        t
    }

    /// The log lines since the last call.
    pub(super) fn take_log(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.borrow_mut())
    }

    pub(super) fn settings_path(&self) -> PathBuf {
        self.dir.path("settings.json")
    }

    pub(super) fn history_path(&self) -> PathBuf {
        self.dir.path("launcher-history.json")
    }
}

/// Settings with the launcher on and every launcher option on.
pub(super) fn enabled() -> Settings {
    let mut s = Settings::default();
    s.launcher.enabled = true;
    s
}

/// The answers of a [`WinEnv`] fixed by the test: names by app, the elevated windows, the processes of a window.
#[derive(Default)]
pub(super) struct FakeWinEnv {
    pub names: HashMap<AppId, String>,
    pub elevated: HashSet<Hwnd>,
    pub pids: HashMap<Hwnd, Vec<u32>>,
}

impl WinEnv for FakeWinEnv {
    fn app_name(&mut self, id: &AppId, _: Hwnd) -> String {
        self.names.get(id).cloned().unwrap_or_else(|| id.key())
    }

    fn icon(&mut self, id: &AppId, _: Hwnd) -> Option<Target> {
        Some(Target::Path(id.key()))
    }

    fn elevated(&mut self, hwnd: Hwnd) -> bool {
        self.elevated.contains(&hwnd)
    }

    fn pids(&mut self, hwnd: Hwnd) -> Vec<u32> {
        self.pids.get(&hwnd).cloned().unwrap_or_default()
    }
}
