//! Smoke tests of the pipe server against the real client, in one process, with a handler that touches no window. They need
//! no elevation and activate nothing.

use std::sync::{Arc, Mutex};

use super::*;
use crate::{
    client::{self, ConnectError},
    protocol::Status,
};

/// A handler that records the commands it was given.
#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<Command>>>);

impl Handler for Recorder {
    fn handle(&mut self, command: Command) -> Reply {
        self.0.lock().unwrap().push(command);
        Reply::new(Status::Ok, format!("{} seen", command.name()))
    }
}

fn this_exe() -> String {
    std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn options(tag: &str, client_image: String, first_client_ms: u32) -> Options {
    let sid = winproc::current_user_sid().expect("the user's SID");
    Options {
        pipe_name: format!(
            r"\\.\pipe\dbb-admin-helper-test-{}-{tag}",
            std::process::id()
        ),
        sid,
        expected: Expected {
            session: winproc::session_of(std::process::id()).unwrap(),
            client_image,
        },
        first_client_ms,
    }
}

/// Starts the server on a thread; the pipe exists when this returns (it is made before the thread's first wait, so the
/// first connect either finds it or retries briefly).
fn start(opts: &Options, rec: &Recorder) -> std::thread::JoinHandle<Result<Exit, String>> {
    let (opts, mut rec) = (opts.clone(), rec.clone());
    std::thread::spawn(move || serve(&opts, &mut rec))
}

fn connect_when_up(opts: &Options) -> Result<client::Connection, ConnectError> {
    for _ in 0..50 {
        match client::connect_with(&opts.pipe_name, &this_exe(), false) {
            Err(ConnectError::NoPipe) => std::thread::sleep(std::time::Duration::from_millis(20)),
            other => return other,
        }
    }
    Err(ConnectError::NoPipe)
}

#[test]
fn the_descriptor_allows_only_the_given_user() {
    assert_eq!(
        descriptor_text("S-1-5-21-1-2-3-1001"),
        "D:P(A;;0x120183;;;S-1-5-21-1-2-3-1001)S:(ML;;NW;;;ME)"
    );
}

#[test]
fn the_users_pipe_rights_never_include_making_a_pipe_instance() {
    // FILE_CREATE_PIPE_INSTANCE is the same bit as FILE_APPEND_DATA.
    let rights = u32::from_str_radix(USER_PIPE_RIGHTS.trim_start_matches("0x"), 16).unwrap();
    assert_eq!(rights & 0x4, 0, "no FILE_CREATE_PIPE_INSTANCE");
    // Read and write data, read and write attributes, read control, synchronize: what a client opens the pipe with.
    assert_eq!(rights, 0x1 | 0x2 | 0x80 | 0x100 | 0x2_0000 | 0x10_0000);
}

#[test]
fn a_registered_client_shakes_hands_and_its_commands_reach_the_handler() {
    let opts = options("ok", this_exe(), FOREVER);
    let rec = Recorder::default();
    let server = start(&opts, &rec);
    let mut c = connect_when_up(&opts).expect("connect");
    assert_eq!(c.server_pid, std::process::id());
    let activate = Command::Activate {
        hwnd: 0x1234,
        escalate: true,
        restored: true,
    };
    for command in [activate, Command::Minimize { hwnd: 0x1234 }] {
        let reply = c.call(&Request::Command(command), 2000).unwrap();
        assert_eq!(reply.status, Status::Ok);
        assert_eq!(reply.detail, format!("{} seen", command.name()));
    }
    assert_eq!(
        *rec.0.lock().unwrap(),
        [activate, Command::Minimize { hwnd: 0x1234 }]
    );
    // The client going away ends the helper: a broken pipe.
    drop(c);
    assert_eq!(server.join().unwrap(), Ok(Exit::PipeBroken));
}

#[test]
fn a_client_that_is_not_the_registered_program_is_refused_with_the_reason() {
    let opts = options("rejected", r"C:\somewhere\else\dbb-shell.exe".into(), 500);
    let rec = Recorder::default();
    let server = start(&opts, &rec);
    let err = connect_when_up(&opts).err().expect("refused");
    let ConnectError::Rejected(why) = err else {
        panic!("{err:?}");
    };
    assert!(why.contains("register it again"), "{why}");
    assert!(rec.0.lock().unwrap().is_empty());
    // A refused client does not end the helper; with no accepted client it ends at the first-client deadline.
    assert_eq!(server.join().unwrap(), Ok(Exit::NoClient));
}

#[test]
fn a_version_2_or_3_client_is_told_the_helper_speaks_4_and_its_command_never_reaches_the_handler() {
    let opts = options("v2", this_exe(), FOREVER);
    let rec = Recorder::default();
    let server = start(&opts, &rec);
    let mut c = connect_when_up(&opts).expect("connect");
    // A version 2 activation (28 bytes, join flags, a front window) and a version 3 one (20 bytes, the escalate flag): what
    // the shell sent before the bumps.
    for (version, len, flags) in [(2u32, 28usize, 3u8), (3, 20, 1)] {
        let mut old = vec![0u8; len];
        old[0..4].copy_from_slice(b"DBBA");
        old[4..8].copy_from_slice(&version.to_le_bytes());
        old[8] = 1;
        old[9] = flags;
        old[12..20].copy_from_slice(&0x1234i64.to_le_bytes());
        let reply = c.call_raw(&old, 2000).unwrap();
        assert_eq!(
            (reply.status, reply.version),
            (Status::Version, 4),
            "version {version}"
        );
    }
    assert!(rec.0.lock().unwrap().is_empty());
    drop(c);
    assert_eq!(server.join().unwrap(), Ok(Exit::PipeBroken));
}

#[test]
fn a_message_that_is_not_a_request_gets_malformed_and_a_newer_version_gets_version() {
    let opts = options("bad", this_exe(), FOREVER);
    let rec = Recorder::default();
    let server = start(&opts, &rec);
    let mut c = connect_when_up(&opts).expect("connect");
    // Raw messages through the same pipe: the client type only sends well-formed ones.
    assert_eq!(
        c.call_raw(&[1, 2, 3], 2000).unwrap().status,
        Status::Malformed
    );
    let mut newer = protocol::encode_request(&Request::Hello);
    newer[4..8].copy_from_slice(&(protocol::VERSION + 1).to_le_bytes());
    let reply = c.call_raw(&newer, 2000).unwrap();
    assert_eq!(
        (reply.status, reply.version),
        (Status::Version, protocol::VERSION)
    );
    // A zero handle: decoded as malformed, never reaches the handler.
    let zero = protocol::encode_request(&Request::Command(Command::Minimize { hwnd: 0 }));
    assert_eq!(c.call_raw(&zero, 2000).unwrap().status, Status::Malformed);
    assert!(rec.0.lock().unwrap().is_empty());
    drop(c);
    assert_eq!(server.join().unwrap(), Ok(Exit::PipeBroken));
}

#[test]
fn a_helper_nobody_connects_to_ends_at_the_deadline() {
    let opts = options("alone", this_exe(), 100);
    assert_eq!(serve(&opts, &mut Recorder::default()), Ok(Exit::NoClient));
}

#[test]
fn a_second_server_on_the_same_name_cannot_start() {
    let opts = options("twice", this_exe(), FOREVER);
    let rec = Recorder::default();
    let first = start(&opts, &rec);
    // Wait until the first one exists, then try to make the same pipe.
    let c = connect_when_up(&opts).expect("connect");
    let second = serve(&opts, &mut Recorder::default());
    assert!(second.is_err(), "{second:?}");
    drop(c);
    assert_eq!(first.join().unwrap(), Ok(Exit::PipeBroken));
}

#[test]
fn a_pipe_name_nobody_serves_is_no_pipe() {
    let name = format!(
        r"\\.\pipe\dbb-admin-helper-test-{}-none",
        std::process::id()
    );
    assert_eq!(
        client::connect(&name, &this_exe()).err(),
        Some(ConnectError::NoPipe)
    );
}

#[test]
fn a_refused_client_does_not_move_the_first_client_deadline() {
    // The deadline is 1000 ms from the start. A refused client at about 500 ms must not give a fresh 1000 ms.
    let opts = options("deadline", r"C:\somewhere\else\dbb-shell.exe".into(), 1000);
    let began = std::time::Instant::now();
    let server = start(&opts, &Recorder::default());
    std::thread::sleep(std::time::Duration::from_millis(500));
    let err = connect_when_up(&opts).err().expect("refused");
    assert!(matches!(err, ConnectError::Rejected(_)), "{err:?}");
    assert_eq!(server.join().unwrap(), Ok(Exit::NoClient));
    let took = began.elapsed();
    assert!(
        took < std::time::Duration::from_millis(1300),
        "ended after {took:?}, a restarted deadline would end at about 1500 ms"
    );
}

#[test]
fn what_is_left_of_the_deadline_counts_down_and_forever_stays() {
    use std::time::Duration;
    assert_eq!(remaining_ms(1000, Duration::ZERO), 1000);
    assert_eq!(remaining_ms(1000, Duration::from_millis(400)), 600);
    assert_eq!(remaining_ms(1000, Duration::from_millis(1000)), 0);
    assert_eq!(remaining_ms(1000, Duration::from_secs(9)), 0);
    assert_eq!(remaining_ms(0, Duration::ZERO), 0);
    assert_eq!(remaining_ms(1000, Duration::from_micros(400_500)), 600);
    assert_eq!(
        remaining_ms(FOREVER, Duration::from_secs(1_000_000)),
        FOREVER
    );
}

#[test]
fn a_server_without_administrator_rights_is_refused_by_connect() {
    if winproc::is_elevated() {
        return; // an elevated test program is not an unelevated stand-in: nothing to show
    }
    let opts = options("standin", this_exe(), 2000);
    let rec = Recorder::default();
    let server = start(&opts, &rec);
    let err = (0..50)
        .find_map(|_| match client::connect(&opts.pipe_name, &this_exe()) {
            Err(ConnectError::NoPipe) => {
                std::thread::sleep(std::time::Duration::from_millis(20));
                None
            }
            other => Some(other),
        })
        .expect("the pipe came up")
        .err()
        .expect("refused");
    assert!(matches!(err, ConnectError::NotElevated(_)), "{err:?}");
    // Nothing was sent: the handler never ran.
    assert!(rec.0.lock().unwrap().is_empty());
    assert!(server.join().unwrap().is_ok());
}
