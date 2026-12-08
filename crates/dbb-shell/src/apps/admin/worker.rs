//! The worker thread of the admin helper: it starts the helper's task, owns the pipe connection and makes the calls, so the UI
//! thread only queues a job and never waits (R5). It sleeps in `Receiver::recv` (no CPU at rest). The one bounded wait is the
//! start: the task needs a moment before its pipe exists, so the connect is retried for [`CONNECT_MS`], once per start.

use std::{
    os::windows::process::CommandExt,
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
        Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

use dbb_admin_helper::{
    client::{self, CallError, ConnectError, Connection},
    names,
    protocol::{Command as Cmd, Reply, Request},
    setup, winproc,
};

use super::{
    route::{may_start, should_rerun_task},
    state, HelperState,
};
use crate::apps::{
    focus::{entitled_since, latest_activation},
    hook::last_input_tick,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// How long one call may wait for the helper's answer before the connection counts as broken.
const CALL_MS: u32 = 1500;

/// How long a start waits for the helper's pipe to appear.
const CONNECT_MS: u64 = 6000;

/// The pause between two connect attempts while the helper starts.
const CONNECT_STEP_MS: u64 = 150;

/// What the UI thread asks of the worker.
enum Msg {
    /// Start the helper and connect. `force`: not a click (the setting, a display or session change).
    Start {
        force: bool,
    },
    /// Drop the connection (the helper ends with it) and go off.
    Stop,
    Job(Job),
}

/// One request to the helper, made in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    /// Bring `hwnd` to the front (the helper restores it first when it is minimised); `escalate`: the steps beyond the
    /// restore may run.
    Activate {
        hwnd: i64,
        escalate: bool,
        /// The shell already queued the restore: the helper makes none.
        restored: bool,
        /// The tick the user's other input is measured from; `escalate` is checked against it again at the call.
        anchor: u32,
        /// The activation's number (`Some` when entitled): checked at the call, a newer activation drops the job.
        number: Option<u64>,
    },
    Minimize {
        hwnd: i64,
    },
}

static ENABLED: AtomicBool = AtomicBool::new(false);
static WORKER: OnceLock<Mutex<Sender<Msg>>> = OnceLock::new();

/// A sender to the worker, which starts at the first call.
fn sender() -> Option<Sender<Msg>> {
    let tx = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("dbb-admin-helper".into())
            .spawn(move || run(rx));
        if let Err(e) = spawned {
            log::error!("admin helper thread: {e}");
        }
        Mutex::new(tx)
    });
    tx.lock().ok().map(|t| t.clone())
}

fn send(m: Msg) -> bool {
    sender().is_some_and(|tx| tx.send(m).is_ok())
}

/// `apps.admin_windows` is on or off (the app start, a change of the key): on starts the helper and connects, off drops the
/// connection, which ends the helper. Returns at once.
pub fn sync(enabled: bool) {
    ENABLED.store(enabled, Ordering::Release);
    if enabled {
        // Already connected (a settings write that changed another key of the section): nothing to restart.
        if state::state() != HelperState::Ready {
            state::set(HelperState::Starting);
        }
        send(Msg::Start { force: true });
    } else {
        state::set(HelperState::Off);
        if WORKER.get().is_some() {
            send(Msg::Stop);
        }
    }
}

/// Whether `apps.admin_windows` is on now.
pub(super) fn enabled() -> bool {
    ENABLED.load(Ordering::Acquire)
}

/// The helper was installed again (the automatic update): the old connection goes (its helper was ended by the install)
/// and the new helper is started and connected at once, the way a setting change does it.
pub(super) fn reconnect() {
    if enabled() {
        state::set(HelperState::Starting);
        send(Msg::Stop);
        send(Msg::Start { force: true });
    }
}

/// A display or session change: a helper that is gone is started again.
pub fn environment_changed() {
    if ENABLED.load(Ordering::Acquire) && state::state() == HelperState::Failed {
        state::set(HelperState::Starting);
        send(Msg::Start { force: true });
    }
}

/// A click on an elevated window found the helper not running: start it again, at most once per cooldown.
pub fn restart_on_demand() {
    if ENABLED.load(Ordering::Acquire) && state::state() == HelperState::Failed {
        state::set(HelperState::Starting);
        send(Msg::Start { force: false });
    }
}

/// Queues a job; `false` when the worker is not there (the caller then takes the normal path).
pub fn post(job: Job) -> bool {
    send(Msg::Job(job))
}

fn run(rx: Receiver<Msg>) {
    let mut conn: Option<Connection> = None;
    let mut failed_at: Option<Instant> = None;
    while let Ok(msg) = rx.recv() {
        match msg {
            // Off by now: a `Start` queued before a `sync(false)` (the automatic update's reconnect) starts nothing, and
            // the state does not stay `Starting` (the reconnect set it).
            Msg::Start { .. } if !enabled() => state::set(HelperState::Off),
            Msg::Start { force } => {
                let since = failed_at.map(|t| t.elapsed().as_millis() as u64);
                if let Some(c) = &conn {
                    state::set_ready(c.server_pid);
                } else if may_start(force, since) {
                    conn = start();
                    failed_at = conn.is_none().then(Instant::now);
                } else {
                    state::set(HelperState::Failed);
                }
            }
            Msg::Stop => conn = None,
            Msg::Job(job) => {
                if let Some(c) = conn.as_mut() {
                    if let Err(e) = perform(c, job) {
                        log::warn!("admin helper: {job:?}: {e:?}; the connection is dropped");
                        conn = None;
                        failed_at = Some(Instant::now());
                        state::set(HelperState::Failed);
                    }
                } else {
                    log::info!("admin helper: {job:?} dropped: not connected");
                }
            }
        }
    }
}

/// Runs the helper's task (`schtasks /Run`), from the system folder; whether it was started.
fn run_task() -> bool {
    let Some(dir) = setup::system_dir() else {
        return false;
    };
    Command::new(dir.join("schtasks.exe"))
        .args(["/Run", "/TN", names::TASK_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|s| s.success())
}

/// The pipe and the installed helper's path, from the user's SID and the system's Program Files folder.
fn endpoints() -> Option<(String, String)> {
    let pipe = names::pipe_name(&winproc::current_user_sid()?)?;
    let exe = setup::installed_exe()?;
    Some((pipe, exe.to_string_lossy().into_owned()))
}

/// Starts the helper's task and connects, waiting up to [`CONNECT_MS`] for its pipe. The state follows the result.
fn start() -> Option<Connection> {
    state::set(HelperState::Starting);
    let Some((pipe, exe)) = endpoints() else {
        log::warn!("admin helper: the pipe name or the installed path could not be made");
        state::set(HelperState::Failed);
        return None;
    };
    let began = Instant::now();
    let mut task_started: Option<Instant> = None;
    let mut rerun = false;
    loop {
        match client::connect(&pipe, &exe) {
            Ok(c) => {
                log::info!("admin helper: connected (pid {})", c.server_pid);
                state::set_ready(c.server_pid);
                return Some(c);
            }
            Err(e @ (ConnectError::NoPipe | ConnectError::Open(_)))
                if began.elapsed() < Duration::from_millis(CONNECT_MS) =>
            {
                match task_started {
                    None => {
                        task_started = Some(Instant::now());
                        if !run_task() {
                            log::warn!("admin helper: the task \"{}\" could not be started: set it up again in the settings", names::TASK_NAME);
                            state::set(HelperState::Failed);
                            return None;
                        }
                    }
                    // The pipe is still missing a second after the run: the run may have been lost, so run it once more.
                    Some(at)
                        if e == ConnectError::NoPipe
                            && should_rerun_task(at.elapsed().as_millis() as u64, rerun) =>
                    {
                        rerun = true;
                        log::info!(
                            "admin helper: no pipe after {} ms: running the task again",
                            at.elapsed().as_millis()
                        );
                        let _ = run_task();
                    }
                    Some(_) => {}
                }
                std::thread::sleep(Duration::from_millis(CONNECT_STEP_MS));
            }
            Err(e) => {
                log::warn!("admin helper: {e}");
                state::set(state::after_connect_error(&e));
                return None;
            }
        }
    }
}

/// One line for a reply.
fn describe(name: &str, hwnd: i64, reply: &Reply) -> String {
    format!(
        "admin helper: {name} {hwnd:#x}: {:?}: {}",
        reply.status, reply.detail
    )
}

fn call(c: &mut Connection, command: Cmd) -> Result<Reply, CallError> {
    let reply = c.call(&Request::Command(command), CALL_MS)?;
    log::info!("{}", describe(command.name(), command.hwnd(), &reply));
    Ok(reply)
}

/// Whether the helper may go beyond the restore: it was allowed at the click, and the user gave no other input since
/// (`anchor` is the click's tick, `last_input` the system's last input now). The job waited for the worker and the pipe, so
/// the helper must not act on an old click. Pure.
pub(super) fn escalation(escalate: bool, anchor: u32, last_input: Option<u32>) -> bool {
    escalate && entitled_since(anchor, last_input)
}

/// Whether a newer activation has started since the job's (`latest` is the newest number now): the job waited for the
/// worker and the pipe, and the helper must not pull its window up behind the newer one. A job without a number (not
/// entitled) is never stale: it only shows the window without activation. Pure.
pub(super) fn stale(number: Option<u64>, latest: u64) -> bool {
    number.is_some_and(|mine| mine != latest)
}

/// Makes the calls of a job in order. `Err`: the connection is no good any more.
fn perform(c: &mut Connection, job: Job) -> Result<(), CallError> {
    match job {
        Job::Activate {
            hwnd,
            escalate,
            restored,
            anchor,
            number,
        } => {
            if stale(number, latest_activation()) {
                log::debug!(
                    "admin helper: a newer activation has started: activate {hwnd:#x} dropped"
                );
                return Ok(());
            }
            let now = escalation(escalate, anchor, last_input_tick());
            if escalate && !now {
                log::debug!("admin helper: other input since the click: activate {hwnd:#x} without the steps beyond the restore");
            }
            call(
                c,
                Cmd::Activate {
                    hwnd,
                    escalate: now,
                    restored,
                },
            )?;
        }
        Job::Minimize { hwnd } => {
            call(c, Cmd::Minimize { hwnd })?;
        }
    }
    Ok(())
}
