//! The volume of the app behind the shown session, for the popover's volume row (docs/media-player.md 6.1) and the top
//! bar's slider (5.2a). The work is `dbb_win::audio::app`, which runs only while somebody needs it: it starts with the
//! first [`start`] of an [`Owner`] and stops with the last [`stop`] (the popover is open, or the bar shows its slider).
//! Its changes post `WM_APP_MEDIA` and mark [`take_dirty`], so [`super::update`] reports them like any other change of
//! what the popover and the bar show.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

pub use dbb_win::audio::app::{Level, Scope, Target};

use crate::apps::AppId;

/// The level changed since [`super::update`] last looked.
static DIRTY: AtomicBool = AtomicBool::new(false);

/// Who needs the watcher: it runs while at least one of them does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// The media popover is open (or pinned and visible).
    Popover,
    /// A top bar shows the media item with its volume slider.
    Bar,
}

impl Owner {
    fn bit(self) -> u8 {
        match self {
            Owner::Popover => 1,
            Owner::Bar => 2,
        }
    }
}

/// The owners that need the watcher now (bits of [`Owner::bit`]).
static OWNERS: AtomicU8 = AtomicU8::new(0);

/// Takes `owner` out of `owners`: `true` when it was the last one (the watcher is not needed any more).
fn release(owners: &AtomicU8, owner: Owner) -> bool {
    owners.fetch_and(!owner.bit(), Ordering::AcqRel) & !owner.bit() == 0
}

/// What identifies the app's audio sessions: the session's AUMID, and what the window model knows of the running app.
pub fn target_of(aumid: &str, running: Option<&AppId>) -> Target {
    let mut target = Target {
        aumid: aumid.trim().to_string(),
        image: None,
        pid: None,
    };
    match running {
        Some(AppId::Path(path)) => target.image = Some(path.clone()),
        Some(AppId::Process(pid)) => target.pid = Some(*pid),
        Some(AppId::Aumid(aumid)) if target.aumid.is_empty() => target.aumid = aumid.clone(),
        _ => {}
    }
    target
}

/// Starts watching the sessions of `target` for `owner` (or points the watcher at it). Its changes post `WM_APP_MEDIA`.
pub fn start(owner: Owner, target: Target) {
    OWNERS.fetch_or(owner.bit(), Ordering::AcqRel);
    let notify = || {
        DIRTY.store(true, Ordering::Release);
        crate::msgs::post_media();
    };
    if let Err(e) = dbb_win::audio::app::start(target, notify) {
        log::warn!("media volume: {e}");
    }
}

/// `owner` does not need the watcher any more: nothing is registered afterwards unless the other owner still needs it.
pub fn stop(owner: Owner) {
    if release(&OWNERS, owner) {
        dbb_win::audio::app::stop();
        DIRTY.store(false, Ordering::Release);
    }
}

/// The level as the watcher last read it; `None` while it does not run, before its first read, or when there is neither
/// a session of the app nor an output device.
pub fn state() -> Option<Level> {
    dbb_win::audio::app::state()
}

/// Sets the volume (0.0 to 1.0) of the app's sessions; no effect while the watcher does not run.
pub fn set_volume(volume: f32) {
    dbb_win::audio::app::set_volume(volume);
}

pub fn set_muted(muted: bool) {
    dbb_win::audio::app::set_muted(muted);
}

/// `true` once after the level changed.
pub(super) fn take_dirty() -> bool {
    DIRTY.swap(false, Ordering::AcqRel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_target_is_the_session_aumid_and_what_the_window_model_knows() {
        let t = target_of(
            " Spotify.exe ",
            Some(&AppId::Path(r"c:\s\spotify.exe".into())),
        );
        assert_eq!(t.aumid, "Spotify.exe");
        assert_eq!(t.image.as_deref(), Some(r"c:\s\spotify.exe"));
        assert_eq!(t.pid, None);
        let t = target_of("X", Some(&AppId::Process(7)));
        assert_eq!((t.image, t.pid), (None, Some(7)));
        let t = target_of("", Some(&AppId::Aumid("fam!app".into())));
        assert_eq!(
            t.aumid, "fam!app",
            "the window's AUMID stands in for a missing one"
        );
        let t = target_of("A!B", Some(&AppId::Aumid("a!b".into())));
        assert_eq!(t.aumid, "A!B");
        assert_eq!(target_of("A", None).image, None);
    }

    #[test]
    fn the_watcher_stops_with_the_last_owner_only() {
        let owners = AtomicU8::new(0);
        assert!(release(&owners, Owner::Popover), "nobody needed it");
        owners.fetch_or(Owner::Popover.bit() | Owner::Bar.bit(), Ordering::AcqRel);
        assert!(!release(&owners, Owner::Popover), "the bar still needs it");
        assert!(
            !release(&owners, Owner::Popover),
            "a second release changes nothing"
        );
        assert!(release(&owners, Owner::Bar));
        assert_eq!(owners.load(Ordering::Acquire), 0);
        owners.fetch_or(Owner::Bar.bit(), Ordering::AcqRel);
        assert!(
            !release(&owners, Owner::Popover),
            "the popover never owned it"
        );
        assert!(release(&owners, Owner::Bar));
    }

    #[test]
    fn a_change_is_reported_once() {
        DIRTY.store(true, Ordering::Release);
        assert!(take_dirty());
        assert!(!take_dirty());
    }
}
