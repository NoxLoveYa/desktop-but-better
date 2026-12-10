//! The pure decisions of the microphone service (`docs/audio-items.md` 5.2, 5.3): who uses the microphone, which
//! endpoints a mute reaches, and what a click on the mute does. The worker feeds them what it read.

use super::{MicState, MicUser};

/// The state of a capture session (`AudioSessionState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    /// The stream runs: the only state that counts as "in use".
    Active,
    /// The stream is open and stopped.
    Inactive,
    Expired,
}

/// One capture session as the worker read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub device_id: String,
    pub pid: u32,
    /// The system sounds session every endpoint has (pid 0).
    pub system: bool,
    pub activity: Activity,
    pub image: Option<String>,
    pub aumid: Option<String>,
}

/// The file name of an image path, lower case: what the ignore list holds.
pub fn image_name(image: &str) -> String {
    image
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(image)
        .trim()
        .to_lowercase()
}

/// The group of an app's sessions: `aumid:<AUMID>`, else `path:<image path, lower case>`, else `pid:<n>`. One app has
/// several processes (a browser, Discord's helpers) and they are one user.
fn group_key(s: &Session) -> String {
    let aumid = s.aumid.as_deref().map(str::trim).filter(|a| !a.is_empty());
    let path = s.image.as_deref().map(str::trim).filter(|p| !p.is_empty());
    match (aumid, path) {
        (Some(a), _) => format!("aumid:{a}"),
        (None, Some(p)) => format!("path:{}", p.replace('/', "\\").to_lowercase()),
        (None, None) => format!("pid:{}", s.pid),
    }
}

/// The image names of an ignore list as the matching wants them: trimmed, lower case, no empty entry, each once. A
/// full path is cut to its file name.
pub fn normalise_ignore(list: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for entry in list {
        let name = image_name(&entry);
        if !name.is_empty() && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// The apps that capture now: one [`MicUser`] per (endpoint, group) with at least one `Active` session, in the order
/// the sessions came. System sounds sessions and sessions that are not `Active` are left out. A user whose image name is
/// in `ignore` (compared without case) is flagged and sorted after the others.
pub fn users_of(sessions: &[Session], ignore: &[String]) -> Vec<MicUser> {
    let mut users: Vec<MicUser> = Vec::new();
    for s in sessions {
        if s.system || s.activity != Activity::Active {
            continue;
        }
        let group = group_key(s);
        if users
            .iter()
            .any(|u| u.device_id == s.device_id && u.group == group)
        {
            continue;
        }
        let ignored = s.image.as_deref().is_some_and(|image| {
            let name = image_name(image);
            ignore.iter().any(|i| i.eq_ignore_ascii_case(&name))
        });
        users.push(MicUser {
            device_id: s.device_id.clone(),
            group,
            pid: s.pid,
            image: s.image.clone(),
            aumid: s.aumid.clone(),
            ignored,
        });
    }
    users.sort_by_key(|u| u.ignored);
    users
}

/// The microphone is in use: at least one user that is not ignored.
pub fn in_use(state: &MicState) -> bool {
    state.users.iter().any(|u| !u.ignored)
}

/// The capture endpoints a mute reaches: the console default, and the communications default when it is another
/// device (Discord's "Default" may follow either). Console first; no duplicates.
pub fn mute_targets(console: Option<&str>, comms: Option<&str>) -> Vec<String> {
    let mut ids: Vec<String> = console.map(str::to_string).into_iter().collect();
    if let Some(c) = comms {
        if !ids.iter().any(|i| i == c) {
            ids.push(c.to_string());
        }
    }
    ids
}

/// The microphone shows as muted when it has targets and every one is muted.
pub fn muted_of(target_mutes: &[bool]) -> bool {
    !target_mutes.is_empty() && target_mutes.iter().all(|m| *m)
}

/// What a click sets: unmute when every target is muted, otherwise mute all (so a mixed state mutes).
pub fn toggle_of(target_mutes: &[bool]) -> bool {
    !muted_of(target_mutes)
}
