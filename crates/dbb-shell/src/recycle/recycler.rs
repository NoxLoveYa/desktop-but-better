//! A worker for moving files to the bin that does not depend on the bin's icon (`docs/dock-extras.md` 2.3, 5.4). The
//! stacks' "Move to Recycle Bin" and Delete and a drop on the bin must work with `dock.recycle_bin` off, when there is no
//! [`super::State`] and no `dbb-recycle` worker. This one starts on the first request, parks on its channel, and has no
//! state to report: it queues no event and posts no message.

use std::{path::PathBuf, sync::mpsc};

use super::worker::{self, Sta};

/// What the thread runs for one request: the owner window of Windows' dialogs and the files.
type Action = Box<dyn Fn(isize, &[PathBuf]) + Send>;

/// The `dbb-recycle-ops` STA thread. It ends when the `Recycler` is dropped (after the job it runs).
pub struct Recycler {
    jobs: mpsc::Sender<(isize, Vec<PathBuf>)>,
}

impl Recycler {
    /// Starts the thread with the shell's delete. `None` when the thread cannot start.
    pub fn start() -> Option<Self> {
        Self::start_with(Box::new(worker::recycle_paths))
    }

    fn start_with(action: Action) -> Option<Self> {
        let (jobs, inbox) = mpsc::channel::<(isize, Vec<PathBuf>)>();
        let spawned = std::thread::Builder::new()
            .name("dbb-recycle-ops".into())
            .spawn(move || {
                let _sta = Sta::enter();
                while let Ok((owner, paths)) = inbox.recv() {
                    action(owner, &paths);
                }
            });
        if let Err(e) = spawned {
            log::warn!("recycle bin: cannot start the delete thread: {e}");
            return None;
        }
        Some(Self { jobs })
    }

    /// Queues `paths` for the bin (Windows' own dialogs, owned by the window `owner`). An empty list is ignored.
    pub fn recycle(&self, owner: isize, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        log::debug!("recycle bin: {} item(s) to the bin", paths.len());
        // A thread that ended (it never does before the `Recycler` is dropped) leaves nothing to tell.
        let _ = self.jobs.send((owner, paths));
    }
}

#[cfg(test)]
mod tests;
