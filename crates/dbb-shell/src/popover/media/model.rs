//! What the popover reads from the media model and what it does to it, behind one small interface so the tests can stand
//! in for the system (`Hooks`).

use super::rules::Clock;
use crate::apps::click::{self, Button, ClickAction, ClickInput};
use crate::apps::launch::{self, Source as LaunchSource, Target as AppTarget};
use crate::apps::{AppId, AppInfo};
use crate::media::volume::{self, Level, Target as VolumeTarget};
use crate::media::{self, Command, Session, Source, View};
use dbb_config::MultiWindowClick;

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
    /// "Open <app>": what a left click on the app's dock icon does (`running`: `Source::running`), minus the minimise.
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
    /// Does what the popover asks. `true`: an app was raised or started (`Act::Open` only), so it keeps the foreground.
    pub act: fn(Act) -> bool,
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

fn act_live(act: Act) -> bool {
    match act {
        Act::Command(c) => media::command(c),
        Act::CommandFor(id, c) => media::command_for(id, c),
        Act::Pick(id) => media::pick(id),
        Act::Open { target, running } => return open_app(target, running.as_ref()),
        Act::Timeline(wanted) => media::set_timeline_wanted(wanted),
        Act::CoverPx(px) => media::set_big_cover_px(px),
        Act::Tick => crate::trace::media_tick(),
        Act::Volume(Some(target)) => volume::start(volume::Owner::Popover, target),
        Act::Volume(None) => volume::stop(volume::Owner::Popover),
        Act::SetVolume(v) => volume::set_volume(v),
        Act::SetMuted(m) => volume::set_muted(m),
    }
    false
}

/// "Open <app>" is a left click on the app's dock icon (`apps::click`), read now from the window model: a window behind
/// comes to the front, a minimised one is restored, an app without a window (not running, or hidden in the tray) is
/// started the way the dock starts it: the shell starts the app, or hands the start to the instance that runs (packaged
/// apps and single-instance apps raise their window), and its first new window comes to the front.
/// `true` when it raised a window or started the app (the app takes the foreground); `false` when there was nothing to do.
/// A start counts as launched in the dock's model like a dock click's (`launch_done`: the icon bounces, a second "Open"
/// while the app starts is ignored).
fn open_app(target: AppTarget, running: Option<&AppId>) -> bool {
    // A running app by its id; one that only starts (no window yet, so not `running`) by what the launch shows up as.
    let app = media::app_of(running).or_else(|| media::app_in(&target.app_ids()));
    let input = open_input(app.as_ref(), target.has_path());
    match open_action(&input) {
        ClickAction::Activate { hwnd, restore } => {
            launch::activate(LaunchSource::Media, hwnd, restore);
            true
        }
        ClickAction::Launch => {
            launch::note(LaunchSource::Media, &format!("open: launch {target:?}"));
            let done = crate::dock::ui::launch_done(
                target.app_id(),
                crate::msgs::app_hwnd(),
                target.app_ids(),
            );
            launch::run(&ClickAction::Launch, &target, done);
            true
        }
        other => {
            launch::note(
                LaunchSource::Media,
                &format!("open: nothing to do ({other:?})"),
            );
            false
        }
    }
}

/// What the dock reads at a plain left click on the app (`None`: no window of it is known).
fn open_input(app: Option<&AppInfo>, has_path: bool) -> ClickInput {
    ClickInput::read(
        app,
        Button::Left,
        false,
        false,
        has_path,
        MultiWindowClick::Recent,
    )
}

/// The dock's decision for that click, except that nothing is minimised: an app whose window is in front stays as it is.
pub(super) fn open_action(input: &ClickInput) -> ClickAction {
    match click::decide(input) {
        ClickAction::Minimize(_) | ClickAction::MinimizeAll(_) => ClickAction::Ignore,
        action => action,
    }
}

fn now_live() -> Clock {
    Clock {
        ms: dbb_win::media::now_ms(),
        utc: dbb_win::media::filetime_now(),
    }
}
