//! dbb-shell's side of the pipe (docs/window-switching.md 2.8). [`connect`] opens the pipe without letting the server
//! impersonate us (`SECURITY_IDENTIFICATION`), checks that the program that serves it is the installed helper (a program
//! that made the pipe name first is not), and does the version handshake. [`Connection::call`] sends one request and waits for
//! its reply for a short time: it is meant for a worker thread, never the UI thread.

use windows::{
    core::{HSTRING, PCWSTR},
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, GENERIC_READ, GENERIC_WRITE},
        Storage::FileSystem::{
            CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE,
            OPEN_EXISTING, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
        },
        System::Pipes::{
            GetNamedPipeServerProcessId, SetNamedPipeHandleState, WaitNamedPipeW,
            PIPE_READMODE_MESSAGE,
        },
    },
};

use crate::{
    pipe::{self, Read},
    policy::same_path,
    protocol::{self, Reply, Request, Status},
    winproc::{self, Handle},
};

/// Why [`connect`] did not give a connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectError {
    /// No pipe of that name: the helper is not running (yet).
    NoPipe,
    /// The pipe could not be opened (busy, access denied, ...).
    Open(String),
    /// A program other than the installed helper serves the pipe.
    WrongServer(String),
    /// The helper speaks another protocol version (its own).
    Version(u32),
    /// The helper refused this program (the reason it gave).
    Rejected(String),
    /// The handshake did not complete.
    Handshake(String),
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnectError::NoPipe => f.write_str("the helper is not running"),
            ConnectError::Open(e) => write!(f, "the helper's pipe could not be opened: {e}"),
            ConnectError::WrongServer(e) => {
                write!(f, "the pipe is served by {e}, not the installed helper")
            }
            ConnectError::Version(v) => {
                write!(
                    f,
                    "the helper speaks protocol {v}, this program {}",
                    protocol::VERSION
                )
            }
            ConnectError::Rejected(why) => write!(f, "the helper refused this program: {why}"),
            ConnectError::Handshake(e) => write!(f, "handshake failed: {e}"),
        }
    }
}

/// Why [`Connection::call`] has no reply: the connection is unusable afterwards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallError {
    Timeout,
    Broken,
    /// Not a reply of this protocol.
    Malformed,
}

/// An open, handshaken connection to the helper.
pub struct Connection {
    pipe: Handle,
    event: Handle,
    /// The helper's process id, for `AllowSetForegroundWindow`.
    pub server_pid: u32,
}

fn open_pipe(name: &HSTRING) -> Result<Handle, ConnectError> {
    for attempt in 0..2 {
        // SAFETY: `name` outlives the call.
        let opened = unsafe {
            CreateFileW(
                PCWSTR(name.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED
                    | SECURITY_SQOS_PRESENT
                    | SECURITY_IDENTIFICATION
                    | FILE_ATTRIBUTE_NORMAL,
                None,
            )
        };
        match opened {
            Ok(h) => return Ok(Handle(h)),
            Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => {
                return Err(ConnectError::NoPipe)
            }
            Err(e) if attempt == 0 && e.code() == ERROR_PIPE_BUSY.to_hresult() => {
                // Another client holds the one instance: wait for it, once.
                // SAFETY: `name` outlives the call.
                let _ = unsafe { WaitNamedPipeW(PCWSTR(name.as_ptr()), 1000) };
            }
            Err(e) => return Err(ConnectError::Open(e.to_string())),
        }
    }
    Err(ConnectError::Open("the pipe stayed busy".into()))
}

/// Opens the helper's pipe `pipe_name`, checks that `server_image` (the installed helper's path) serves it, and shakes hands.
pub fn connect(pipe_name: &str, server_image: &str) -> Result<Connection, ConnectError> {
    let pipe = open_pipe(&HSTRING::from(pipe_name))?;
    let mode = PIPE_READMODE_MESSAGE;
    // SAFETY: `mode` is a live local.
    unsafe { SetNamedPipeHandleState(pipe.raw(), Some(&mode), None, None) }
        .map_err(|e| ConnectError::Open(e.to_string()))?;
    let mut server_pid = 0u32;
    // SAFETY: `server_pid` is a live local the call writes through.
    unsafe { GetNamedPipeServerProcessId(pipe.raw(), &mut server_pid) }
        .map_err(|e| ConnectError::Open(e.to_string()))?;
    let image = winproc::image_of_pid(server_pid).unwrap_or_default();
    if !same_path(&image, server_image) {
        return Err(ConnectError::WrongServer(format!(
            "pid {server_pid} ({image})"
        )));
    }
    let event = pipe::event().ok_or_else(|| ConnectError::Open("no event".into()))?;
    let mut c = Connection {
        pipe,
        event,
        server_pid,
    };
    let hello = c
        .call(&Request::Hello, 2000)
        .map_err(|e| ConnectError::Handshake(format!("{e:?}")))?;
    match hello.status {
        Status::Ok if hello.version == protocol::VERSION => Ok(c),
        Status::Rejected => Err(ConnectError::Rejected(hello.detail)),
        _ if hello.version != protocol::VERSION => Err(ConnectError::Version(hello.version)),
        other => Err(ConnectError::Handshake(format!(
            "{other:?}: {}",
            hello.detail
        ))),
    }
}

impl Connection {
    /// Sends `request` and waits up to `timeout_ms` for the reply. After an error the connection is not used again.
    pub fn call(&mut self, request: &Request, timeout_ms: u32) -> Result<Reply, CallError> {
        self.call_bytes(&protocol::encode_request(request), timeout_ms)
    }

    /// [`Connection::call`] with a message of the test's own making (a malformed one).
    #[cfg(test)]
    pub(crate) fn call_raw(&mut self, message: &[u8], timeout_ms: u32) -> Result<Reply, CallError> {
        self.call_bytes(message, timeout_ms)
    }

    fn call_bytes(&mut self, message: &[u8], timeout_ms: u32) -> Result<Reply, CallError> {
        if !pipe::write_message(self.pipe.raw(), &self.event, message, timeout_ms) {
            return Err(CallError::Broken);
        }
        let mut buf = [0u8; 10 + protocol::MAX_DETAIL + 1];
        match pipe::read_message(self.pipe.raw(), &self.event, &mut buf, timeout_ms, None) {
            Read::Message(n) => protocol::decode_reply(&buf[..n]).ok_or(CallError::Malformed),
            Read::Timeout | Read::Signalled => Err(CallError::Timeout),
            Read::Closed => Err(CallError::Broken),
        }
    }
}
