//! The "In use" section of the microphone popover (`docs/audio-items.md` 5.4), all pure: one row per app that captures,
//! its name and icon target, and what its ignore button does.

use dbb_win::audio::mic::{normalise_ignore, MicState, MicUser};

use crate::apps::launch::Target;

pub const IN_USE: &str = "In use";
pub const NO_USERS: &str = "No app is using the microphone";
/// The dimmed word after the name of an app that does not count.
pub const IGNORED_TAG: &str = "(ignored)";

/// One app that captures now, or would (ignored).
#[derive(Clone, Debug, PartialEq)]
pub struct UserRow {
    /// `MicUser::group`: the same app on two endpoints is one row, and a row keeps its identity while the list changes.
    pub group: String,
    pub name: String,
    /// The image path the ignore list is made from (`None`: an app the service knows by its process only).
    pub image: Option<String>,
    /// What the icon is drawn from (`None`: a disc stands in).
    pub icon: Option<Target>,
    /// Its image name is on the ignore list: it does not count for the dot. Dimmed, with the restore button.
    pub ignored: bool,
}

impl UserRow {
    /// The ignore (or restore) button works: there is an image name to put on the list.
    pub fn can_ignore(&self) -> bool {
        self.image
            .as_deref()
            .is_some_and(|i| !normalise_ignore([i.to_string()]).is_empty())
    }

    /// The dimmed text after the name: only an ignored app has one.
    pub fn tag(&self) -> Option<&'static str> {
        self.ignored.then_some(IGNORED_TAG)
    }
}

fn target_of(u: &MicUser) -> Option<Target> {
    let keep = |s: &Option<String>| s.clone().filter(|s| !s.trim().is_empty());
    let t = Target {
        aumid: keep(&u.aumid),
        path: keep(&u.image),
        args: None,
    };
    (t.aumid.is_some() || t.path.is_some()).then_some(t)
}

/// The rows for the state: one per app (`MicUser::group`), in the order of the state, which puts ignored apps last.
/// `name`: the name of a user.
pub fn rows_of(state: &MicState, name: fn(&MicUser) -> String) -> Vec<UserRow> {
    crate::microphone::unique_users(state)
        .into_iter()
        .map(|u| UserRow {
            group: u.group.clone(),
            name: name(u),
            image: u.image.clone().filter(|i| !i.trim().is_empty()),
            icon: target_of(u),
            ignored: u.ignored,
        })
        .collect()
}

/// The index of the row of `group` in `rows`.
pub fn position_of(rows: &[UserRow], group: &str) -> Option<usize> {
    rows.iter().position(|r| r.group == group)
}
