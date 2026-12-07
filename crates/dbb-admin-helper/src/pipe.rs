//! Overlapped reads and writes on a message-mode pipe, shared by the helper's server and dbb-shell's client. Every call
//! ends when its I/O ended: a timeout or an extra handle cancels the request and waits for the cancel, so the buffer and the
//! `OVERLAPPED` are never used after the call returns. No polling: each call is one kernel wait.

use windows::Win32::{
    Foundation::{ERROR_IO_PENDING, HANDLE, WAIT_OBJECT_0},
    Storage::FileSystem::{ReadFile, WriteFile},
    System::{
        Threading::{CreateEventW, ResetEvent, WaitForMultipleObjects},
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
    },
};

use crate::winproc::Handle;

/// How a read ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Read {
    /// One message of this many bytes is in the buffer.
    Message(usize),
    /// The timeout ran out; the read was cancelled.
    Timeout,
    /// The extra handle was signalled; the read was cancelled.
    Signalled,
    /// The pipe is closed or broken, or the message did not fit the buffer.
    Closed,
}

/// A manual-reset event for one pipe's overlapped calls.
pub fn event() -> Option<Handle> {
    // SAFETY: a plain call; the handle is wrapped at once.
    unsafe { CreateEventW(None, true, false, None) }
        .ok()
        .map(Handle)
}

/// What the I/O call itself said: it ended, it is pending, or it failed.
enum Started {
    Done,
    Pending,
    Failed,
}

fn started(r: windows::core::Result<()>) -> Started {
    match r {
        Ok(()) => Started::Done,
        Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => Started::Pending,
        Err(_) => Started::Failed,
    }
}

/// Waits for the I/O of `ov` on `event` (and `extra`), up to `timeout_ms`. `Ok(n)` the bytes moved; `Err(reason)` otherwise,
/// with the I/O cancelled and finished.
fn finish(
    pipe: HANDLE,
    ov: &OVERLAPPED,
    event: HANDLE,
    extra: Option<HANDLE>,
    timeout_ms: u32,
) -> Result<usize, Read> {
    let mut handles = vec![event];
    handles.extend(extra);
    // SAFETY: both handles are valid for the call.
    let woke = unsafe { WaitForMultipleObjects(&handles, false, timeout_ms) };
    let mut n = 0u32;
    if woke == WAIT_OBJECT_0 {
        // SAFETY: `ov` belongs to the I/O that signalled; it has ended.
        return match unsafe { GetOverlappedResult(pipe, ov, &mut n, false) } {
            Ok(()) => Ok(n as usize),
            Err(_) => Err(Read::Closed),
        };
    }
    // The extra handle, the timeout or a failed wait: cancel and wait for the cancel (the buffer must not be used after).
    // SAFETY: as above; `bwait` is true so the I/O is over when this returns.
    unsafe {
        let _ = CancelIoEx(pipe, Some(ov));
        let _ = GetOverlappedResult(pipe, ov, &mut n, true);
    }
    Err(if woke.0 == WAIT_OBJECT_0.0 + 1 {
        Read::Signalled
    } else {
        Read::Timeout
    })
}

/// Reads one message into `buf`. `extra`: a handle whose signal ends the wait (the client process). `timeout_ms` may be
/// `INFINITE` (`u32::MAX`).
pub fn read_message(
    pipe: HANDLE,
    event: &Handle,
    buf: &mut [u8],
    timeout_ms: u32,
    extra: Option<HANDLE>,
) -> Read {
    let mut ov = OVERLAPPED {
        hEvent: event.raw(),
        ..Default::default()
    };
    // SAFETY: a plain call on our own event.
    let _ = unsafe { ResetEvent(event.raw()) };
    // SAFETY: `buf` and `ov` outlive the I/O: `finish` returns only after it ended or was cancelled and waited for.
    let r = unsafe { ReadFile(pipe, Some(buf), None, Some(&mut ov)) };
    match started(r) {
        Started::Failed => Read::Closed,
        Started::Done | Started::Pending => match finish(pipe, &ov, event.raw(), extra, timeout_ms)
        {
            Ok(n) => Read::Message(n),
            Err(why) => why,
        },
    }
}

/// Writes one message. `false` when it could not be written within `timeout_ms` (the pipe is broken or the reader stuck).
pub fn write_message(pipe: HANDLE, event: &Handle, data: &[u8], timeout_ms: u32) -> bool {
    let mut ov = OVERLAPPED {
        hEvent: event.raw(),
        ..Default::default()
    };
    // SAFETY: a plain call on our own event.
    let _ = unsafe { ResetEvent(event.raw()) };
    // SAFETY: `data` and `ov` outlive the I/O, as in `read_message`.
    let r = unsafe { WriteFile(pipe, Some(data), None, Some(&mut ov)) };
    match started(r) {
        Started::Failed => false,
        Started::Done | Started::Pending => {
            matches!(finish(pipe, &ov, event.raw(), None, timeout_ms), Ok(n) if n == data.len())
        }
    }
}
