//! What the launcher's `kill` never lists and never ends (docs/launcher-extras.md §3.3.1). Pure: the callers feed it the
//! facts they read.

/// Image names that are never listed or ended, lower-case. System and session-critical processes, the desktop's own
/// hosts, `explorer.exe` (AGENTS.md "Safety": never ended without the owner's OK) and dbb's own programs.
const NAMES: &[&str] = &[
    "[system process]",
    "system",
    "idle",
    "registry",
    "memory compression",
    "secure system",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "lsaiso.exe",
    "svchost.exe",
    "fontdrvhost.exe",
    "dwm.exe",
    "logonui.exe",
    "userinit.exe",
    "sihost.exe",
    "ctfmon.exe",
    "conhost.exe",
    "applicationframehost.exe",
    "textinputhost.exe",
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
    "searchhost.exe",
    "explorer.exe",
    "dbb.exe",
    "dbb-shell.exe",
    "dbb-admin-helper.exe",
    "dbb-settings.exe",
];

/// Whether the image name (a file name, or a path: only its last part counts) is on the deny list, in any case.
pub fn is_denied(image: &str) -> bool {
    let name = image.rsplit(['\\', '/']).next().unwrap_or(image);
    NAMES.iter().any(|n| n.eq_ignore_ascii_case(name))
}

/// What was read about one process, for the rules below.
pub(super) struct Facts<'a> {
    pub pid: u32,
    /// Our own pid.
    pub own_pid: u32,
    /// The image file name (or path).
    pub image: &'a str,
    /// Whether it runs in our session.
    pub same_session: bool,
    /// `IsProcessCritical`: `None` when it could not answer.
    pub critical: Option<bool>,
}

/// Whether the process may be listed and ended: not pid 0, 4 or ours, not on the name list, in our session, and not
/// critical (a process that cannot say is treated as critical).
pub(super) fn allowed(f: &Facts) -> bool {
    f.pid != 0
        && f.pid != 4
        && f.pid != f.own_pid
        && f.same_session
        && f.critical == Some(false)
        && !is_denied(f.image)
}
