//! What the popover reads from the media model and what it does to it, behind one small interface so the tests can stand
//! in for the system (`Hooks`).

use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};

use super::rules::Clock;
use crate::apps::click::ClickAction;
use crate::apps::focus::{self, Entitlement, Way};
use crate::apps::launch::{self, Target as AppTarget};
use crate::apps::AppId;
use crate::media::{self, Command, Open, Session, Source, View};

/// What the popover shows: the shown session, the app behind it, and the other players.
#[derive(Clone, Debug, PartialEq)]
pub struct Snap {
    pub view: View,
    pub source: Source,
    pub others: Vec<Other>,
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
            shift: shift_live,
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
    // The wall clock as FILETIME ticks (100 ns since 1601): `SystemTime` reads `GetSystemTimePreciseAsFileTime`.
    const UNIX_TO_FILETIME: i64 = 116_444_736_000_000_000;
    let utc = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| (d.as_nanos() / 100) as i64 + UNIX_TO_FILETIME);
    Clock {
        ms: dbb_win::media::now_ms(),
        utc,
    }
}

fn shift_live() -> bool {
    // SAFETY: a plain call.
    unsafe { GetAsyncKeyState(i32::from(VK_SHIFT.0)) as u16 & 0x8000 != 0 }
}
