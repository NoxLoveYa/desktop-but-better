//! The volume of the app behind the shown session, for the popover's volume row (docs/media-player.md 6.1). The
//! work is `dbb_win::audio::app`, which runs only between [`start`] and [`stop`] (the popover is open); its changes post
//! `WM_APP_MEDIA` and mark [`take_dirty`], so [`super::update`] reports them like any other change of what the popover
//! shows.

use std::sync::atomic::{AtomicBool, Ordering};

pub use dbb_win::audio::app::{Level, Scope, Target};

use crate::apps::AppId;

/// The level changed since [`super::update`] last looked.
static DIRTY: AtomicBool = AtomicBool::new(false);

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

/// Starts watching the sessions of `target` (or points the watcher at it). Its changes post `WM_APP_MEDIA`.
pub fn start(target: Target) {
    let notify = || {
        DIRTY.store(true, Ordering::Release);
        crate::msgs::post_media();
    };
    if let Err(e) = dbb_win::audio::app::start(target, notify) {
        log::warn!("media volume: {e}");
    }
}

/// Stops watching: nothing is registered afterwards.
pub fn stop() {
    dbb_win::audio::app::stop();
    DIRTY.store(false, Ordering::Release);
}

/// The level as the watcher last read it; `None` while it does not run, before its first read, or when there is neither
/// a session of the app nor an output device.
pub fn state() -> Option<Level> {
    dbb_win::audio::app::state()
}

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
    fn a_change_is_reported_once() {
        DIRTY.store(true, Ordering::Release);
        assert!(take_dirty());
        assert!(!take_dirty());
    }
}
