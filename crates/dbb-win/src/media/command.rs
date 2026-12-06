//! The commands of the UI as calls on a GSMTC session. Each is an async call; its completion comes back as
//! `CommandDone`, so a player that does not answer holds nothing up.

use std::sync::mpsc::Sender;

use windows_future::IAsyncOperation;

use super::jobs::{on_complete, Job, Res};
use super::session::{repeat_to, Tracked};
use super::state::{play_pause_call, Command, PlayPause};

impl Tracked {
    /// Starts `command`. `Err` when the call could not even be made; a refusal arrives later as `CommandDone`.
    pub(super) fn run(&self, command: Command, jobs: &Sender<Job>) -> windows::core::Result<()> {
        let s = &self.gsmtc;
        let (what, op): (&'static str, Res<IAsyncOperation<bool>>) = match command {
            Command::PlayPause => match play_pause_call(self.data.controls, self.data.status) {
                PlayPause::Toggle => ("toggle play/pause", s.TryTogglePlayPauseAsync()),
                PlayPause::Pause => ("pause", s.TryPauseAsync()),
                PlayPause::Play => ("play", s.TryPlayAsync()),
            },
            Command::Previous => ("previous", s.TrySkipPreviousAsync()),
            Command::Next => ("next", s.TrySkipNextAsync()),
            Command::Seek(ticks) => {
                // The range of the timeline the UI shows, or a fresh read when it does not subscribe to it.
                let ticks = match self.data.timeline.or_else(|| self.timeline_now(0, false)) {
                    Some(t) => t.clamp_seek(ticks),
                    None => ticks,
                };
                ("seek", s.TryChangePlaybackPositionAsync(ticks))
            }
            Command::Shuffle(on) => ("shuffle", s.TryChangeShuffleActiveAsync(on)),
            Command::Repeat(mode) => ("repeat", s.TryChangeAutoRepeatModeAsync(repeat_to(mode))),
        };
        let id = self.id;
        on_complete(&op?, jobs, move |r| Job::CommandDone {
            id,
            what,
            ok: r.unwrap_or(false),
        })
    }
}
