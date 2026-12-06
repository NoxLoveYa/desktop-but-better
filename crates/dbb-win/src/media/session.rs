//! One tracked GSMTC session: its event registrations, and the reads that fill the published [`Session`]. All of it runs
//! on the worker thread; the handlers it registers only send jobs.

use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Instant;

use windows::{
    core::{IUnknown, Interface},
    Media::{
        Control::{
            GlobalSystemMediaTransportControlsSession as Gsmtc,
            GlobalSystemMediaTransportControlsSessionMediaProperties as Properties,
            MediaPropertiesChangedEventArgs, PlaybackInfoChangedEventArgs,
            TimelinePropertiesChangedEventArgs,
        },
        MediaPlaybackAutoRepeatMode,
    },
    Storage::Streams::IRandomAccessStreamReference,
};

use windows_future::IAsyncInfo;

use super::cover::Cover;
use super::flight::Flight;
use super::jobs::{on_complete, on_event, Job, Read};
use super::state::{
    base_time, now_ms, tidy, track_status, Controls, Repeat, Session, Status, Timeline, TEXT_MAX,
};

/// The event tokens of one session object.
#[derive(Default)]
struct Tokens {
    props: Option<i64>,
    playback: Option<i64>,
    timeline: Option<i64>,
}

pub(super) struct Tracked {
    pub(super) id: u64,
    /// The COM identity of `gsmtc`, to find the same session again in a new list.
    pub(super) ident: usize,
    pub(super) gsmtc: Gsmtc,
    /// What is published for this session.
    pub(super) data: Session,
    tokens: Tokens,
    /// The properties request in flight, and whether another was asked for meanwhile (see `flight`).
    pub(super) props: Flight,
    /// The cover chain in flight (see `cover_load`).
    pub(super) cover: Flight,
    /// The cancel handles of the cover chain's current calls.
    pub(super) cover_ops: Vec<IAsyncInfo>,
    /// Scalings of the cover chain that have not answered yet.
    pub(super) pixels_left: u8,
    /// The thumbnail reference of the last properties, to read it again for another size.
    pub(super) thumb: Option<IRandomAccessStreamReference>,
    /// The hash of a picture that failed to decode: it is not tried again.
    pub(super) bad_hash: Option<u64>,
    /// The first properties answer came: before it the session has no title and is not published.
    pub(super) ready: bool,
}

/// The COM identity of a session object (its `IUnknown`), the same for every interface of the object.
pub(super) fn identity(session: &Gsmtc) -> usize {
    session
        .cast::<IUnknown>()
        .map(|u| u.as_raw() as usize)
        .unwrap_or(0)
}

fn repeat_from(mode: MediaPlaybackAutoRepeatMode) -> Repeat {
    match mode {
        MediaPlaybackAutoRepeatMode::Track => Repeat::Track,
        MediaPlaybackAutoRepeatMode::List => Repeat::List,
        _ => Repeat::None,
    }
}

pub(super) fn repeat_to(repeat: Repeat) -> MediaPlaybackAutoRepeatMode {
    match repeat {
        Repeat::None => MediaPlaybackAutoRepeatMode::None,
        Repeat::List => MediaPlaybackAutoRepeatMode::List,
        Repeat::Track => MediaPlaybackAutoRepeatMode::Track,
    }
}

impl Tracked {
    /// Registers the properties and playback events and reads the first playback info. The properties are asked for
    /// by the caller.
    pub(super) fn attach(id: u64, gsmtc: Gsmtc, jobs: &Sender<Job>) -> windows::core::Result<Self> {
        let aumid = gsmtc
            .SourceAppUserModelId()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();
        let mut t = Self {
            id,
            ident: identity(&gsmtc),
            gsmtc,
            data: Session::new(id, tidy(&aumid, TEXT_MAX)),
            tokens: Tokens::default(),
            props: Flight::default(),
            cover: Flight::default(),
            cover_ops: Vec::new(),
            pixels_left: 0,
            thumb: None,
            bad_hash: None,
            ready: false,
        };
        t.subscribe(jobs)?;
        Ok(t)
    }

    fn subscribe(&mut self, jobs: &Sender<Job>) -> windows::core::Result<()> {
        let id = self.id;
        self.tokens.props = Some(self.gsmtc.MediaPropertiesChanged(&on_event::<
            Gsmtc,
            MediaPropertiesChangedEventArgs,
        >(
            jobs,
            move || Job::Props(id),
        ))?);
        self.tokens.playback =
            Some(self.gsmtc.PlaybackInfoChanged(
                &on_event::<Gsmtc, PlaybackInfoChangedEventArgs>(jobs, move || Job::Playback(id)),
            )?);
        Ok(())
    }

    /// The same logical session came back as another object: events move to it.
    pub(super) fn rebind(&mut self, gsmtc: Gsmtc, jobs: &Sender<Job>) -> windows::core::Result<()> {
        let timeline = self.tokens.timeline.is_some();
        self.detach();
        // What the old object was asked for may never answer: the next ask goes to the new one.
        self.props.reset();
        self.cancel_cover();
        self.ident = identity(&gsmtc);
        self.gsmtc = gsmtc;
        self.subscribe(jobs)?;
        if timeline {
            self.set_timeline_events(true, jobs);
        }
        Ok(())
    }

    /// Removes every event registration (the handlers are released with them).
    pub(super) fn detach(&mut self) {
        let t = std::mem::take(&mut self.tokens);
        // A failure leaves nothing to undo: the session object is going away.
        if let Some(t) = t.props {
            let _ = self.gsmtc.RemoveMediaPropertiesChanged(t);
        }
        if let Some(t) = t.playback {
            let _ = self.gsmtc.RemovePlaybackInfoChanged(t);
        }
        if let Some(t) = t.timeline {
            let _ = self.gsmtc.RemoveTimelinePropertiesChanged(t);
        }
    }

    pub(super) fn timeline_events(&self) -> bool {
        self.tokens.timeline.is_some()
    }

    /// Registers or removes the timeline event. Only the shown session has it, and only while the popover is open.
    pub(super) fn set_timeline_events(&mut self, on: bool, jobs: &Sender<Job>) {
        let id = self.id;
        match (on, self.tokens.timeline) {
            (true, None) => {
                let handler =
                    on_event::<Gsmtc, TimelinePropertiesChangedEventArgs>(jobs, move || {
                        Job::Timeline {
                            id,
                            arrived: filetime_now(),
                        }
                    });
                match self.gsmtc.TimelinePropertiesChanged(&handler) {
                    Ok(token) => self.tokens.timeline = Some(token),
                    Err(e) => log::debug!("media: timeline events of {}: {e}", self.data.aumid),
                }
            }
            (false, Some(token)) => {
                let _ = self.gsmtc.RemoveTimelinePropertiesChanged(token);
                self.tokens.timeline = None;
                self.data.timeline = None;
            }
            _ => {}
        }
    }

    /// Asks for the properties; the answer comes back as `PropsReady`. One request runs at a time: an ask while one is
    /// in flight only marks it, and the worker asks again when the answer has been applied.
    pub(super) fn request_props(&mut self, jobs: &Sender<Job>) -> windows::core::Result<()> {
        let Some(seq) = self.props.begin(Instant::now()) else {
            return Ok(());
        };
        let read = Read { id: self.id, seq };
        let started = self
            .gsmtc
            .TryGetMediaPropertiesAsync()
            .and_then(|op| on_complete(&op, jobs, move |props| Job::PropsReady { read, props }));
        if started.is_err() {
            self.props.finish(seq);
        }
        started
    }

    /// Takes title, artist, album and the thumbnail reference from `props`.
    pub(super) fn apply_props(&mut self, props: &Properties) {
        let text = |r: windows::core::Result<windows::core::HSTRING>| {
            tidy(
                &r.map(|s| s.to_string_lossy()).unwrap_or_default(),
                TEXT_MAX,
            )
        };
        self.data.title = text(props.Title());
        self.data.artist = text(props.Artist());
        self.data.album = text(props.AlbumTitle());
        self.thumb = props.Thumbnail().ok();
    }

    /// Reads status, controls, shuffle, repeat and rate.
    pub(super) fn read_playback(&mut self) -> windows::core::Result<()> {
        let info = self.gsmtc.GetPlaybackInfo()?;
        track_status(
            &mut self.data,
            Status::from_raw(info.PlaybackStatus()?.0),
            now_ms,
        );
        let c = info.Controls()?;
        let bit = |on: windows::core::Result<bool>, bit: Controls| {
            if on.unwrap_or(false) {
                bit
            } else {
                Controls::NONE
            }
        };
        self.data.controls = bit(c.IsPlayEnabled(), Controls::PLAY)
            | bit(c.IsPauseEnabled(), Controls::PAUSE)
            | bit(c.IsPlayPauseToggleEnabled(), Controls::TOGGLE)
            | bit(c.IsPreviousEnabled(), Controls::PREVIOUS)
            | bit(c.IsNextEnabled(), Controls::NEXT)
            | bit(c.IsPlaybackPositionEnabled(), Controls::SEEK)
            | bit(c.IsShuffleEnabled(), Controls::SHUFFLE)
            | bit(c.IsRepeatEnabled(), Controls::REPEAT);
        self.data.shuffle = info.IsShuffleActive().ok().and_then(|r| r.Value().ok());
        self.data.repeat = info
            .AutoRepeatMode()
            .ok()
            .and_then(|r| r.Value().ok())
            .map(repeat_from);
        self.data.rate = info
            .PlaybackRate()
            .ok()
            .and_then(|r| r.Value().ok())
            .filter(|r| r.is_finite() && *r > 0.0)
            .unwrap_or(1.0);
        Ok(())
    }

    /// Reads the timeline into `data`. `arrived` and `from_event` decide the base time (see `base_time`).
    pub(super) fn read_timeline(&mut self, arrived: i64, from_event: bool) {
        self.data.timeline = self.timeline_now(arrived, from_event);
    }

    /// The timeline as the session says it now.
    pub(super) fn timeline_now(&self, arrived: i64, from_event: bool) -> Option<Timeline> {
        let read = || -> windows::core::Result<Timeline> {
            let t = self.gsmtc.GetTimelineProperties()?;
            Ok(Timeline {
                start: t.StartTime()?.Duration,
                end: t.EndTime()?.Duration,
                position: t.Position()?.Duration,
                min_seek: t.MinSeekTime()?.Duration,
                max_seek: t.MaxSeekTime()?.Duration,
                base_utc: base_time(t.LastUpdatedTime()?.UniversalTime, arrived, from_event),
            })
        };
        read().ok()
    }

    /// Replaces the published cover; `true` when the picture changed.
    pub(super) fn set_cover(&mut self, cover: Option<Cover>) -> bool {
        match (&self.data.cover, cover) {
            (None, None) => false,
            (Some(old), Some(new)) if **old == new => false,
            (_, new) => {
                self.data.cover = new.map(Arc::new);
                true
            }
        }
    }
}

/// FILETIME ticks now (100 ns since 1601-01-01 UTC), the clock of [`Timeline::base_utc`].
pub fn filetime_now() -> i64 {
    // SAFETY: plain call with no arguments to check.
    let ft = unsafe { windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime() };
    (i64::from(ft.dwHighDateTime) << 32) | i64::from(ft.dwLowDateTime)
}
