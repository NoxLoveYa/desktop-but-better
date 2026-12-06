//! The jobs of the media worker: what its event handlers, its async completions and the UI's calls send it, and how a
//! burst of them is merged before the worker acts.

use std::sync::mpsc::Sender;

use windows::{
    core::{Ref, RuntimeType},
    Foundation::TypedEventHandler,
    Graphics::Imaging::{BitmapDecoder, SoftwareBitmap},
    Media::Control::{
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionMediaProperties as Properties,
    },
    Storage::Streams::{
        DataReader, DataWriter, IRandomAccessStreamWithContentType as Stream,
        InMemoryRandomAccessStream,
    },
    Win32::Foundation::E_POINTER,
};

use windows_future::{AsyncOperationCompletedHandler, IAsyncOperation};

use super::cover::Plan;
use super::state::Command;

pub(super) type Res<T> = windows::core::Result<T>;

/// Which decoded size a pixel job is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Size {
    Small,
    Big,
}

/// The identity of a cover read in flight: stale results (a newer read began) are dropped by `seq`.
#[derive(Clone, Copy, Debug)]
pub(super) struct Read {
    pub id: u64,
    pub seq: u64,
}

pub(super) enum Job {
    Stop,
    // Events of the manager and the sessions: they carry no data, the worker reads.
    Sessions,
    Current,
    Props(u64),
    Playback(u64),
    /// `arrived`: FILETIME ticks when the event came.
    Timeline {
        id: u64,
        arrived: i64,
    },
    // The UI's calls.
    Command {
        id: u64,
        command: Command,
    },
    TimelineWanted(bool),
    Shown(Option<u64>),
    CoverPx {
        small: Option<u32>,
        big: Option<u32>,
    },
    /// The explorer restarted or the session unlocked: ask again when there is no manager, read everything again when
    /// there is.
    Refresh,
    // Completions of async calls.
    /// The answer of the manager request number `seq` (an older number is stale).
    Manager {
        seq: u64,
        manager: Res<Manager>,
    },
    PropsReady {
        read: Read,
        props: Res<Properties>,
    },
    CoverStream {
        read: Read,
        stream: Res<Stream>,
    },
    CoverBytes {
        read: Read,
        reader: DataReader,
        loaded: Res<u32>,
    },
    /// The bytes are in `mem` (`writer` still owns it until it is detached).
    CoverCopied {
        read: Read,
        hash: u64,
        mem: InMemoryRandomAccessStream,
        writer: DataWriter,
        stored: Res<u32>,
    },
    CoverDecoder {
        read: Read,
        hash: u64,
        decoder: Res<BitmapDecoder>,
    },
    CoverPixels {
        read: Read,
        hash: u64,
        size: Size,
        plan: Plan,
        bitmap: Res<SoftwareBitmap>,
    },
    /// A command came back: `ok` false is an error or a refusal.
    CommandDone {
        id: u64,
        what: &'static str,
        ok: bool,
    },
}

// SAFETY: a job carries WinRT objects from one thread to another. Every thread that touches them (the worker and the
// WinRT thread pool that runs the handlers) is in the multithreaded apartment, where an interface pointer is valid on
// every thread; the GSMTC and imaging classes are agile besides.
unsafe impl Send for Job {}

/// A WinRT object a completion handler holds until it hands it over in a [`Job`] (same argument as for `Job`).
pub(super) struct Mta<T>(T);

impl<T: Clone> Mta<T> {
    pub(super) fn new(value: T) -> Self {
        Self(value)
    }

    /// A method, so that a closure captures the whole wrapper and not the field.
    pub(super) fn get(&self) -> T {
        self.0.clone()
    }
}

// SAFETY: see `Job`.
unsafe impl<T> Send for Mta<T> {}

/// Sends `make(result)` to the worker when `op` completes. The handler runs on a WinRT thread-pool thread and only
/// reads the finished result (no wait), so the worker never blocks on another process.
pub(super) fn on_complete<T: RuntimeType + 'static>(
    op: &IAsyncOperation<T>,
    jobs: &Sender<Job>,
    make: impl Fn(Res<T>) -> Job + Send + 'static,
) -> Res<()> {
    let jobs = jobs.clone();
    op.SetCompleted(&AsyncOperationCompletedHandler::new(
        move |op: Ref<IAsyncOperation<T>>, _| {
            let result = match op.as_ref() {
                Some(op) => op.GetResults(),
                None => Err(E_POINTER.into()),
            };
            let _ = jobs.send(make(result));
            Ok(())
        },
    ))
}

/// A handler for a session event: it sends `make()` and returns, nothing else.
pub(super) fn on_event<S: RuntimeType + 'static, A: RuntimeType + 'static>(
    jobs: &Sender<Job>,
    make: impl Fn() -> Job + Send + 'static,
) -> TypedEventHandler<S, A> {
    let jobs = jobs.clone();
    TypedEventHandler::new(move |_, _| {
        let _ = jobs.send(make());
        Ok(())
    })
}

/// Jobs of one kind and session replace each other: only the latest matters. Everything else is kept in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    Sessions,
    Current,
    Props(u64),
    Playback(u64),
    Timeline(u64),
    TimelineWanted,
    Shown,
    CoverPx,
    Refresh,
}

impl Job {
    fn key(&self) -> Option<Key> {
        Some(match self {
            Job::Sessions => Key::Sessions,
            Job::Current => Key::Current,
            Job::Props(id) => Key::Props(*id),
            Job::Playback(id) => Key::Playback(*id),
            Job::Timeline { id, .. } => Key::Timeline(*id),
            Job::TimelineWanted(_) => Key::TimelineWanted,
            Job::Shown(_) => Key::Shown,
            Job::CoverPx { .. } => Key::CoverPx,
            Job::Refresh => Key::Refresh,
            _ => return None,
        })
    }
}

/// `jobs` after a wake: of the jobs that replace each other, only the latest stays (at its own place); the rest, and
/// the order, stay as they were. A `Stop` ends the list.
pub(super) fn coalesce(jobs: Vec<Job>) -> Vec<Job> {
    let mut out: Vec<Job> = Vec::with_capacity(jobs.len());
    for job in jobs {
        if matches!(job, Job::Stop) {
            out.push(job);
            break;
        }
        if let Some(key) = job.key() {
            out.retain(|j| j.key() != Some(key));
        }
        out.push(job);
    }
    out
}

#[cfg(test)]
mod tests;
