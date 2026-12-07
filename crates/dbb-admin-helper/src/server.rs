//! The helper's side of the pipe (docs/window-switching.md 2.8). One pipe instance, one client at a time:
//!
//! - the pipe is made with a DACL for the current user's SID only (read and write, no right to make another instance),
//!   refuses remote clients, and is the first instance of its name (a program that made the name first makes the helper
//!   fail instead of being served);
//! - a connecting client is checked ([`crate::policy::check_with`]: same session, the `dbb-shell.exe` registered at setup,
//!   compared by file identity); a
//!   refused one gets one [`Status::Rejected`] reply with the reason and is disconnected, and the helper waits for the next;
//! - once a client is accepted the helper lives and dies with it: it waits on the client's process handle and on the pipe,
//!   and returns when either ends ([`Exit`]). Nothing polls: the wait is one kernel wait on three handles.

use std::time::{Duration, Instant};

use windows::{
    core::{HSTRING, PCWSTR},
    Win32::{
        Foundation::{LocalFree, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, WAIT_OBJECT_0},
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
        },
        Storage::FileSystem::{
            FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX,
        },
        System::{
            Pipes::{
                ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe,
                GetNamedPipeClientProcessId, PIPE_READMODE_MESSAGE, PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_TYPE_MESSAGE, PIPE_WAIT,
            },
            Threading::WaitForSingleObject,
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        },
    },
};

use crate::{
    fsid,
    pipe::{self, Read},
    policy::{self, Client, Expected},
    protocol::{self, Command, DecodeError, Reply, Request, Status},
    winproc::{self, Handle},
};

/// Waits forever (`INFINITE`).
pub const FOREVER: u32 = u32::MAX;

/// How long a reply may take to be written before the client counts as stuck.
const WRITE_MS: u32 = 2000;

/// How long a refused client has to send its first message, so it can be told why.
const REJECT_READ_MS: u32 = 2000;

/// What a command does. The helper's real handler touches windows; the tests' does not.
pub trait Handler {
    fn handle(&mut self, command: Command) -> Reply;
}

/// How the helper is set up.
#[derive(Clone, Debug)]
pub struct Options {
    pub pipe_name: String,
    /// The user's SID text: the pipe's DACL grants this user only.
    pub sid: String,
    pub expected: Expected,
    /// How long to wait for the first accepted client (`FOREVER`: no limit), counted from the start of [`serve`]: one
    /// deadline that a refused client does not move, not a timer. A helper whose client never came ends instead of lingering.
    pub first_client_ms: u32,
}

/// Why [`serve`] returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    /// The accepted client's process ended.
    ClientEnded,
    /// The pipe broke (the client closed it).
    PipeBroken,
    /// No accepted client within `first_client_ms`.
    NoClient,
}

/// What the user's entry in the pipe's DACL grants: read and write data, read and write attributes (the client sets
/// message read mode), read control and synchronize. Not `GENERIC_WRITE`, which on a pipe includes
/// `FILE_CREATE_PIPE_INSTANCE`: the user may talk to the pipe, never make another instance of it.
const USER_PIPE_RIGHTS: &str = "0x120183";

/// The pipe's security descriptor: a protected DACL that allows only `sid`, [`USER_PIPE_RIGHTS`], and an explicit medium
/// mandatory label (the helper runs at high integrity, dbb-shell at medium: with the label said out loud the client's write
/// does not depend on the default label an elevated creator's object gets).
fn descriptor_text(sid: &str) -> String {
    format!("D:P(A;;{USER_PIPE_RIGHTS};;;{sid})S:(ML;;NW;;;ME)")
}

/// Creates the pipe. `Err` with a sentence when it cannot be made (the name is taken, the SID is not one).
fn create_pipe(opts: &Options) -> Result<Handle, String> {
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    let sddl = HSTRING::from(descriptor_text(&opts.sid));
    // SAFETY: `sddl` outlives the call; the descriptor it allocates is freed below.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &sddl,
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
    }
    .map_err(|e| format!("pipe security descriptor: {e}"))?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: false.into(),
    };
    let name = HSTRING::from(opts.pipe_name.as_str());
    // SAFETY: `name` and `attributes` outlive the call.
    let pipe = unsafe {
        CreateNamedPipeW(
            PCWSTR(name.as_ptr()),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            512,
            512,
            0,
            Some(&attributes),
        )
    };
    // SAFETY: allocated by the conversion call above and not used again.
    let _ = unsafe { LocalFree(Some(HLOCAL(descriptor.0))) };
    if pipe.is_invalid() {
        return Err(format!(
            "pipe {}: {}",
            opts.pipe_name,
            windows::core::Error::from_thread()
        ));
    }
    Ok(Handle(pipe))
}

/// Waits for a client to connect. `false` on the timeout or a failure.
fn wait_for_client(pipe: HANDLE, event: &Handle, timeout_ms: u32) -> bool {
    let mut ov = OVERLAPPED {
        hEvent: event.raw(),
        ..Default::default()
    };
    // SAFETY: `ov` outlives the I/O: every path below ends it before returning.
    match unsafe { ConnectNamedPipe(pipe, Some(&mut ov)) } {
        Ok(()) => return true,
        Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => return true,
        Err(e) if e.code() != windows::Win32::Foundation::ERROR_IO_PENDING.to_hresult() => {
            return false
        }
        Err(_) => {}
    }
    // SAFETY: a plain wait on our own event.
    if unsafe { WaitForSingleObject(event.raw(), timeout_ms) } == WAIT_OBJECT_0 {
        let mut n = 0u32;
        // SAFETY: `ov` belongs to the connect that signalled.
        return unsafe { GetOverlappedResult(pipe, &ov, &mut n, false) }.is_ok();
    }
    let mut n = 0u32;
    // SAFETY: cancel the connect and wait for the cancel, so `ov` is free.
    unsafe {
        let _ = CancelIoEx(pipe, Some(&ov));
        let _ = GetOverlappedResult(pipe, &ov, &mut n, true);
    }
    false
}

/// What the helper reads about the connected client, and the process handle to wait on.
fn read_client(pipe: HANDLE) -> (Client, Option<Handle>) {
    let mut pid = 0u32;
    // SAFETY: `pid` is a live local the call writes through.
    if unsafe { GetNamedPipeClientProcessId(pipe, &mut pid) }.is_err() {
        return (
            Client {
                session: None,
                image: None,
            },
            None,
        );
    }
    let process = winproc::open_for_wait(pid);
    let client = Client {
        session: winproc::session_of(pid),
        image: process.as_ref().and_then(winproc::image_of),
    };
    (client, process)
}

/// A refused client is told why once, then dropped.
fn reject(pipe: HANDLE, event: &Handle, reason: &policy::Reject) {
    let mut buf = [0u8; protocol::REQUEST_LEN];
    if let Read::Message(_) = pipe::read_message(pipe, event, &mut buf, REJECT_READ_MS, None) {
        let reply = Reply::new(Status::Rejected, reason.to_string());
        if pipe::write_message(pipe, event, &protocol::encode_reply(&reply), WRITE_MS) {
            // Disconnecting at once could drop the reply before the client reads it: wait for the client to close first.
            let _ = pipe::read_message(pipe, event, &mut buf, REJECT_READ_MS, None);
        }
    }
}

/// The reply to one message.
fn answer(message: &[u8], handler: &mut dyn Handler) -> Reply {
    match protocol::decode_request(message) {
        Ok(Request::Hello) => Reply::new(Status::Ok, "hello"),
        Ok(Request::Command(c)) => handler.handle(c),
        Err(DecodeError::Version(v)) => Reply::new(
            Status::Version,
            format!(
                "the client speaks protocol {v}, the helper {}",
                protocol::VERSION
            ),
        ),
        Err(e) => Reply::new(Status::Malformed, e.to_string()),
    }
}

/// Serves the accepted client until it or the pipe ends.
fn serve_client(
    pipe: HANDLE,
    event: &Handle,
    client: Option<&Handle>,
    handler: &mut dyn Handler,
) -> Exit {
    let mut buf = [0u8; protocol::REQUEST_LEN + 1];
    loop {
        let message =
            match pipe::read_message(pipe, event, &mut buf, FOREVER, client.map(Handle::raw)) {
                Read::Message(n) => &buf[..n],
                Read::Signalled => return Exit::ClientEnded,
                Read::Closed | Read::Timeout => return Exit::PipeBroken,
            };
        let reply = answer(message, handler);
        if !pipe::write_message(pipe, event, &protocol::encode_reply(&reply), WRITE_MS) {
            return Exit::PipeBroken;
        }
    }
}

/// What is left of `total_ms` after `elapsed`; `FOREVER` stays forever. Pure.
fn remaining_ms(total_ms: u32, elapsed: Duration) -> u32 {
    if total_ms == FOREVER {
        return FOREVER;
    }
    let left = Duration::from_millis(u64::from(total_ms)).saturating_sub(elapsed);
    // Rounded up: a millisecond left is a millisecond waited, never a wait of zero that says "no client" early.
    (left.as_nanos().div_ceil(1_000_000) as u32).min(FOREVER - 1)
}

/// Makes the pipe and serves until the accepted client ends, the pipe breaks or no client comes in time.
pub fn serve(opts: &Options, handler: &mut dyn Handler) -> Result<Exit, String> {
    let began = Instant::now();
    let pipe = create_pipe(opts)?;
    let event = pipe::event().ok_or("could not make an event")?;
    loop {
        // The deadline is for the first accepted client: a refused one leaves only what is left of it.
        let left = remaining_ms(opts.first_client_ms, began.elapsed());
        if left == 0 || !wait_for_client(pipe.raw(), &event, left) {
            return Ok(Exit::NoClient);
        }
        let (client, process) = read_client(pipe.raw());
        match policy::check_with(&client, &opts.expected, fsid::same_image) {
            Ok(()) => {
                let exit = serve_client(pipe.raw(), &event, process.as_ref(), handler);
                // SAFETY: a plain call on our own pipe; the client may already be gone.
                let _ = unsafe { DisconnectNamedPipe(pipe.raw()) };
                return Ok(exit);
            }
            Err(why) => {
                reject(pipe.raw(), &event, &why);
                // SAFETY: as above.
                let _ = unsafe { DisconnectNamedPipe(pipe.raw()) };
            }
        }
    }
}
#[cfg(test)]
mod tests;
