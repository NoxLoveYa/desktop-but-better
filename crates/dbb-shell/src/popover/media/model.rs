//! What the popover reads from the media model and what it does to it, behind one small interface so the tests can stand
//! in for the system (`Hooks`).

use super::rules::Clock;
use crate::apps::click::ClickAction;
use crate::apps::focus::{self, Entitlement, Way};
use crate::apps::launch::{self, Target as AppTarget};
use crate::apps::AppId;
use crate::media::volume::{self, Level, Target as VolumeTarget};
use crate::media::{self, Command, Open, Session, Source, View};

/// What the popover shows: the shown session, the app behind it, the other players, and the volume of the app (`None`:
/// not read yet, or there is nothing to set).
#[derive(Clone, Debug, PartialEq)]
pub struct Snap {
    pub view: View,
    pub source: Source,
    pub others: Vec<Other>,
    pub volume: Option<Level>,
}

/// One row of "Other players".
#[derive(Clone, Debug, PartialEq)]
pub struct Other {
    pub session: Session,
    pub source: Source,
}

impl Snap {
    pub fn session(&self) -> &Session {
        &self.view.session
    }

    /// The title to draw: the track's, else the app's name.
    pub fn title(&self) -> &str {
        self.view.display_title(&self.source.name)
    }

    /// Whose audio sessions the volume row sets.
    pub fn volume_target(&self) -> VolumeTarget {
        volume::target_of(&self.view.session.aumid, self.source.running.as_ref())
    }

    /// What "Open <app>" starts or activates.
    pub fn open_target(&self) -> AppTarget {
        self.source
            .icon
            .clone()
            .unwrap_or_else(|| AppTarget::from_aumid(self.view.session.aumid.clone()))
    }
}

/// What the popover asks of the system.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// On the shown session.
    Command(Command),
    /// On another session (a row's play/pause), without picking it.
    CommandFor(u64, Command),
    Pick(u64),
    /// "Open <app>": bring its window to the front when it runs (`running`: `Source::running`), else launch it.
    Open {
        target: AppTarget,
        running: Option<AppId>,
    },
    /// The timeline is wanted (the popover is open) or not.
    Timeline(bool),
    /// The large cover's box in physical pixels (`None`: closed).
    CoverPx(Option<u32>),
    /// One timeline tick, for the idle counter.
    Tick,
    /// Watch the audio sessions of this app (the popover is open and shows it); `None`: stop, nothing is registered.
    Volume(Option<VolumeTarget>),
    /// The volume row: the app's volume (0.0 to 1.0), mute on or off.
    SetVolume(f32),
    SetMuted(bool),
}

/// The system, as the popover sees it.
#[derive(Clone, Copy)]
pub struct Hooks {
    pub read: fn() -> Option<Snap>,
    pub act: fn(Act),
    pub now: fn() -> Clock,
    pub shift: fn() -> bool,
}

impl Hooks {
    pub fn live() -> Self {
        Self {
            read: read_live,
            act: act_live,
            now: now_live,
            shift: crate::popup::shift_down,
        }
    }
}

/// The shown session, its source and the others; `None` when nothing is shown.
fn read_live() -> Option<Snap> {
    let view = media::view()?;
    let source = media::source_of(&view.session.aumid);
    let others = media::others()
        .into_iter()
        .map(|session| {
            let source = media::source_of(&session.aumid);
            Other { session, source }
        })
        .collect();
    Some(Snap {
        view,
        source,
        others,
        volume: volume::state(),
    })
}

fn act_live(act: Act) {
    match act {
        Act::Command(c) => media::command(c),
        Act::CommandFor(id, c) => media::command_for(id, c),
        Act::Pick(id) => media::pick(id),
        Act::Open { target, running } => open_app(target, running.as_ref()),
        Act::Timeline(wanted) => media::set_timeline_wanted(wanted),
        Act::CoverPx(px) => media::set_big_cover_px(px),
        Act::Tick => crate::trace::media_tick(),
        Act::Volume(Some(target)) => volume::start(volume::Owner::Popover, target),
        Act::Volume(None) => volume::stop(volume::Owner::Popover),
        Act::SetVolume(v) => volume::set_volume(v),
        Act::SetMuted(m) => volume::set_muted(m),
    }
}

/// An app that runs comes to the front (the popup holds the foreground at the click, so the shell may give it away);
/// otherwise (or when its window is gone) the dock's click on an app without windows: the shell starts the app, or hands
/// the start to the instance that runs (packaged apps and single-instance apps raise their window), and its first new
/// window comes to the front.
fn open_app(target: AppTarget, running: Option<&AppId>) {
    if let Open::Focus(window) = media::open_way(running) {
        if focus::bring_to_front(window, Entitlement::Foreground) != Way::Failed {
            return;
        }
    }
    launch::run(&ClickAction::Launch, &target, |done| {
        if let Err(e) = done {
            log::debug!("media popover: open the player: {e}");
        }
    });
}

fn now_live() -> Clock {
    Clock {
        ms: dbb_win::media::now_ms(),
        utc: dbb_win::media::filetime_now(),
    }
}
