//! Which audio sessions belong to a media player, and what one number stands for them. Pure: the processes come in as
//! arguments (`worker` reads them from the system).

/// The app behind a media session, as far as audio sessions can be matched to it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Target {
    /// The media session's AppUserModelID: a packaged app's id (`Family!App`), or the image's file name
    /// (`Spotify.exe`) of an unpackaged one. Empty: unknown.
    pub aumid: String,
    /// The image path of the app's running window, when the window model knows it.
    pub image: Option<String>,
    /// A process id to match as it is (the window model could read neither an AUMID nor a path).
    pub pid: Option<u32>,
}

/// A process that owns an audio session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    pub image: Option<String>,
    /// The AUMID of a packaged process.
    pub aumid: Option<String>,
}

fn same_path(a: &str, b: &str) -> bool {
    let norm = |s: &str| s.trim().replace('/', "\\").to_lowercase();
    !a.trim().is_empty() && norm(a) == norm(b)
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// The process belongs to the app: its pid is the target's, or its AUMID is, or its image is the app's image, or (an
/// AUMID that is an image name) its image has that file name. A browser's audio runs in helper processes of the same
/// image, which the path and the AUMID catch.
pub fn matches(target: &Target, process: &Process) -> bool {
    let aumid = target.aumid.trim();
    if target.pid == Some(process.pid) {
        return true;
    }
    if !aumid.is_empty()
        && process
            .aumid
            .as_deref()
            .is_some_and(|a| a.trim().eq_ignore_ascii_case(aumid))
    {
        return true;
    }
    let Some(image) = process.image.as_deref() else {
        return false;
    };
    if target.image.as_deref().is_some_and(|t| same_path(t, image)) {
        return true;
    }
    aumid.len() > 4
        && aumid.to_lowercase().ends_with(".exe")
        && file_name(image).eq_ignore_ascii_case(aumid)
}

/// What one audio session says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub volume: f32,
    pub muted: bool,
}

/// Whose volume a [`Level`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The app's own audio sessions.
    App,
    /// The app has no audio session (it is not playing, or is not known): the default output device's master volume.
    System,
}

/// The volume the popover shows and sets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    pub volume: f32,
    pub muted: bool,
    pub scope: Scope,
}

/// The one number for several sessions: the loudest volume, muted only when every session is.
pub fn combine(readings: &[Reading]) -> Option<Reading> {
    let first = readings.first()?;
    let volume = readings.iter().fold(first.volume, |m, r| m.max(r.volume));
    Some(Reading {
        volume: volume.clamp(0.0, 1.0),
        muted: readings.iter().all(|r| r.muted),
    })
}

/// The level to show: the app's sessions when it has any, else the master volume (`master`, `None` without an output
/// device: nothing to show).
pub fn level_of(app: &[Reading], master: Option<Reading>) -> Option<Level> {
    let (reading, scope) = match combine(app) {
        Some(r) => (r, Scope::App),
        None => (master?, Scope::System),
    };
    Some(Level {
        volume: reading.volume,
        muted: reading.muted,
        scope,
    })
}
