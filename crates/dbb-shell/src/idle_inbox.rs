//! The job channel of a worker thread that ends after a while without jobs and is started again by the next one
//! (`dbb-jump`, `dbb-stack`: a click now and then, a parked thread and its stack for the rest of the run otherwise).
//!
//! The sender and the thread agree through a gate, so a job is never lost to the exit: [`Outbox::send`] sends under the
//! gate's lock and refuses once the gate is closed; [`Inbox::next`] closes it under the same lock after one last look at
//! the queue. A refused job comes back to the caller, who starts a new thread and sends it there.

use std::sync::{
    mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError},
    Arc, Mutex, MutexGuard,
};
use std::time::Duration;

/// How long a worker thread waits for a job before it ends.
pub const IDLE: Duration = Duration::from_secs(30);

type Gate = Arc<Mutex<bool>>;

fn open(gate: &Gate) -> MutexGuard<'_, bool> {
    gate.lock().unwrap_or_else(|e| e.into_inner())
}

/// The caller's end.
pub struct Outbox<J> {
    jobs: Sender<J>,
    /// `true` while the thread takes jobs.
    gate: Gate,
}

/// The thread's end.
pub struct Inbox<J> {
    jobs: Receiver<J>,
    gate: Gate,
}

/// A new channel with its gate open.
pub fn channel<J>() -> (Outbox<J>, Inbox<J>) {
    let (tx, rx) = mpsc::channel();
    let gate: Gate = Arc::new(Mutex::new(true));
    (
        Outbox {
            jobs: tx,
            gate: gate.clone(),
        },
        Inbox { jobs: rx, gate },
    )
}

impl<J> Outbox<J> {
    /// Hands `job` to the thread. `Err(job)`: the thread has ended (idle exit, or a panic that dropped its inbox) or is
    /// going to take no more; the gate is closed then, so the owner starts a new thread.
    pub fn send(&self, job: J) -> Result<(), J> {
        let mut gate = open(&self.gate);
        if !*gate {
            return Err(job);
        }
        self.jobs.send(job).map_err(|e| {
            *gate = false;
            e.0
        })
    }

    /// The thread still takes jobs.
    pub fn is_running(&self) -> bool {
        *open(&self.gate)
    }
}

impl<J> Inbox<J> {
    /// The next job; blocks for at most `idle`. `None`: the thread must end (nothing came for `idle`, or the
    /// [`Outbox`] is gone); the gate is closed by then.
    pub fn next(&self, idle: Duration) -> Option<J> {
        match self.jobs.recv_timeout(idle) {
            Ok(job) => Some(job),
            Err(RecvTimeoutError::Disconnected) => self.close(),
            Err(RecvTimeoutError::Timeout) => {
                let mut gate = open(&self.gate);
                // A job sent after the timeout and before the lock is taken here.
                match self.jobs.try_recv() {
                    Ok(job) => Some(job),
                    Err(TryRecvError::Empty | TryRecvError::Disconnected) => {
                        *gate = false;
                        None
                    }
                }
            }
        }
    }

    fn close(&self) -> Option<J> {
        *open(&self.gate) = false;
        None
    }
}

#[cfg(test)]
mod tests;
