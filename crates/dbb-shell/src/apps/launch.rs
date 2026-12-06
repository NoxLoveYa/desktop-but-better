//! Launching and activating apps (docs/shell-design.md 6.1, W6a). What a click does is decided by [`super::click`]; this
//! module performs it. The calls into other processes are asynchronous: `ShellExecuteExW` runs on a short-lived thread
//! of its own (a slow shortcut or a network share never stalls the UI), windows are restored and minimised with
//! `ShowWindowAsync`, and `SetForegroundWindow` does not wait for the target ([`super::focus`]).

use std::time::Instant;

use windows::{
    core::{w, PCWSTR},
    Win32::{
        System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
        UI::{
            Shell::{ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW},
            WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY, SW_SHOWNORMAL},
        },
    },
};

use super::{click::ClickAction, focus};

/// Prefix of the parsing name of an app in the "Applications" virtual folder (`shell:AppsFolder\<AUMID>`).
const APPS_FOLDER: &str = "shell:AppsFolder\\";

/// What a dock item points at: a pin of `dock.pinned` (`aumid`, `path`, `args`), or the image path of a running app.
/// Both fields may be set; the AUMID is tried first, the path is the fallback.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Target {
    pub aumid: Option<String>,
    pub path: Option<String>,
    pub args: Option<String>,
}

/// One way to start (or draw the icon of) a [`Target`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attempt {
    /// A file path or a `shell:AppsFolder\<AUMID>` parsing name.
    pub file: String,
    /// Command line arguments; only paths take them.
    pub args: Option<String>,
}

fn non_empty(s: &Option<String>) -> Option<&str> {
    s.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

impl Target {
    pub fn from_aumid(aumid: impl Into<String>) -> Self {
        Self {
            aumid: Some(aumid.into()),
            ..Self::default()
        }
    }

    pub fn from_path(path: impl Into<String>) -> Self {
        Self {
            path: Some(path.into()),
            ..Self::default()
        }
    }

    /// `None` for a pin with neither an AUMID nor a path.
    pub fn from_pin(pin: &dbb_config::Pin) -> Option<Self> {
        let t = Self {
            aumid: pin.aumid.clone(),
            path: pin.path.clone(),
            args: pin.args.clone(),
        };
        (!t.attempts().is_empty()).then_some(t)
    }

    /// The app identity a launch of this target will show up as (for `Tracker::launched`): the AUMID, else the path.
    pub fn app_id(&self) -> Option<super::AppId> {
        self.aumid_id().or_else(|| self.path_id())
    }

    /// Every identity the started app can show up as: the AUMID and the path ([`Target::app_id`] is the first).
    pub fn app_ids(&self) -> Vec<super::AppId> {
        self.aumid_id().into_iter().chain(self.path_id()).collect()
    }

    fn aumid_id(&self) -> Option<super::AppId> {
        non_empty(&self.aumid).and_then(super::AppId::from_aumid)
    }

    fn path_id(&self) -> Option<super::AppId> {
        let path = non_empty(&self.path)?;
        // A pin by `explorer.exe` starts what the folder windows are known as.
        if super::AppId::is_explorer_image(path) {
            Some(super::AppId::explorer())
        } else {
            super::AppId::from_path(path)
        }
    }

    /// Whether the target has a file path (an elevated start needs one: an AUMID alone cannot be started with `runas`).
    pub fn has_path(&self) -> bool {
        non_empty(&self.path).is_some()
    }

    /// The ways to reach the target, best first: the AUMID in the apps folder, then the path with its arguments.
    pub fn attempts(&self) -> Vec<Attempt> {
        let mut v = Vec::new();
        if let Some(a) = non_empty(&self.aumid) {
            v.push(Attempt {
                file: format!("{APPS_FOLDER}{a}"),
                args: None,
            });
        }
        v.extend(self.path_attempt());
        v
    }

    fn path_attempt(&self) -> Option<Attempt> {
        non_empty(&self.path).map(|p| Attempt {
            file: p.to_string(),
            args: non_empty(&self.args).map(str::to_string),
        })
    }
}

/// Brings a window of another app to the front (restoring it when minimised) as the answer to the user's input being
/// handled now: the shared activation of [`focus::bring_to_front_with`] with the click as the entitlement and the one
/// retry of a refused raise ([`focus::retry`]), so Windows is not left to flash the app's taskbar button when a second
/// try can land. Call it on the UI thread inside the input's handler (our input windows are `WS_EX_NOACTIVATE`, so the
/// process is never the foreground one; the click is the last input, which is what Windows asks for). `restore` is the
/// caller's view of the window and is not trusted: the window is probed now. One `info` line, named by `source`, says how
/// it went.
pub fn activate(source: Source, hwnd: super::Hwnd, _restore: bool) {
    activate_entitled(source, hwnd, focus::Entitlement::click_now());
}

/// [`activate`] for a click that was handled earlier (`e`, taken in its handler): the dock holds a click back while an open
/// Start closes (`dock::menus::activate`) and activates when Start has left the foreground. The age of the click is in the
/// log line; other input since the click ends the entitlement (`focus::Entitlement::is_last_input`).
pub fn activate_entitled(source: Source, hwnd: super::Hwnd, e: focus::Entitlement) {
    let key = key_for(source, crate::switcher::keys_in_fullscreen());
    activate_with(source, hwnd, e, key, focus::bring_to_front_keyed);
}

/// The mask key a source may send over a fullscreen app (`allowed`: `switcher.in_fullscreen`): one pair for a dock click
/// and the media popover's open row (the same click), none for a menu row.
fn key_for(source: Source, allowed: bool) -> Option<focus::MaskKey> {
    match source {
        Source::DockClick | Source::Media => focus::dock_key(allowed),
        Source::Menu => None,
    }
}

/// One `info` line for a click action that touches no window (a launch, or nothing to do), named by `source`.
pub fn note(source: Source, what: &str) {
    log::info!("{}", report::noted(source, what));
}

/// [`activate`] with the raise injected (`raise(hwnd, entitlement, retry, key)`), for the tests. The retry gets no key
/// ([`focus::bring_to_front_keyed`] passes it to the first raise only).
fn activate_with(
    source: Source,
    hwnd: super::Hwnd,
    e: focus::Entitlement,
    key: Option<focus::MaskKey>,
    raise: impl FnOnce(
        super::Hwnd,
        focus::Entitlement,
        bool,
        Option<focus::MaskKey>,
    ) -> focus::Activated,
) -> focus::Activated {
    let after = e.age_ms(focus::tick_now());
    let started = Instant::now();
    let done = raise(hwnd, e, true, key);
    let took = started.elapsed().as_millis() as u32;
    log::info!("{}", report::activated(source, hwnd, &done, after, took));
    done
}

/// Minimises windows, each asynchronously. One `info` line says what was queued.
pub fn minimize_all(hwnds: &[super::Hwnd]) {
    minimize_with(hwnds, focus::Entitlement::click_now(), focus::try_minimize);
}

/// [`minimize_all`] with the call injected, for the tests. Nothing in between: no probe, no wait, one request per window.
fn minimize_with(
    hwnds: &[super::Hwnd],
    e: focus::Entitlement,
    mut minimize: impl FnMut(super::Hwnd) -> bool,
) -> Vec<bool> {
    let after = e.age_ms(focus::tick_now());
    let started = Instant::now();
    let queued: Vec<bool> = hwnds.iter().map(|&h| minimize(h)).collect();
    let took = started.elapsed().as_millis() as u32;
    log::info!("{}", report::minimized(hwnds, &queued, after, took));
    queued
}

/// Starts the target on a thread of its own. `done` runs on that thread with the outcome (post a message from it;
/// never touch UI state): `Ok` as soon as the shell accepted the launch, `Err` with the last failure otherwise.
pub fn launch(target: Target, done: impl FnOnce(Result<(), String>) + Send + 'static) {
    spawn(target, false, done);
}

/// As [`launch`], as administrator: the `runas` verb on the target's path (the UAC prompt belongs to the shell). A
/// cancelled prompt is an `Err`.
pub fn launch_elevated(target: Target, done: impl FnOnce(Result<(), String>) + Send + 'static) {
    spawn(target, true, done);
}

fn spawn(target: Target, elevated: bool, done: impl FnOnce(Result<(), String>) + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("dbb-launch".into())
        .spawn(move || done(launch_blocking(&target, elevated)));
    if let Err(e) = spawned {
        log::error!("launch thread: {e}");
    }
}

/// Lets the process we are about to start take the foreground. Call it on the UI thread while handling the user's
/// click, before the launch: our process has the last input event then, so Windows allows it. (Our input windows are
/// `WS_EX_NOACTIVATE`, so we are never the foreground process, and a launched app would otherwise open behind the
/// user's window.)
pub fn allow_foreground() {
    // SAFETY: a plain call; a refusal only leaves the launched app to the normal foreground rules.
    if let Err(e) = unsafe { AllowSetForegroundWindow(ASFW_ANY) } {
        log::debug!("AllowSetForegroundWindow(ASFW_ANY): {e}");
    }
}

/// Performs a click action. `Launch` and `LaunchElevated` start `target` through [`launch`] and bring its first window
/// forward ([`super::pending`]); `OpenList` is the dock's and does nothing here; the others ignore `done`.
pub fn run(
    action: &ClickAction,
    target: &Target,
    done: impl FnOnce(Result<(), String>) + Send + 'static,
) {
    match action {
        ClickAction::Launch => {
            allow_foreground();
            super::pending::note_click(target.app_ids());
            launch(target.clone(), done);
        }
        ClickAction::LaunchElevated => {
            allow_foreground();
            super::pending::note_click(target.app_ids());
            launch_elevated(target.clone(), done);
        }
        ClickAction::Ignore | ClickAction::OpenList { .. } => {}
        ClickAction::Activate { hwnd, restore } => activate(Source::DockClick, *hwnd, *restore),
        ClickAction::Minimize(hwnd) => minimize_all(&[*hwnd]),
        ClickAction::MinimizeAll(hwnds) => minimize_all(hwnds),
    }
}

/// The ways to start the target; an elevated start goes through the path only (`runas` has no AppsFolder verb).
fn attempts_for(target: &Target, elevated: bool) -> Vec<Attempt> {
    if elevated {
        target.path_attempt().into_iter().collect()
    } else {
        target.attempts()
    }
}

fn launch_blocking(target: &Target, elevated: bool) -> Result<(), String> {
    let attempts = attempts_for(target, elevated);
    if attempts.is_empty() {
        return Err("the target has neither an AUMID nor a path".into());
    }
    // SAFETY: balanced with `CoUninitialize` below; an STA is what the shell's verbs and handlers expect.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    let mut last = String::new();
    let mut result = Err(String::new());
    for a in &attempts {
        match shell_execute(a, elevated) {
            Ok(()) => {
                result = Ok(());
                break;
            }
            Err(e) => last = format!("{}: {e}", a.file),
        }
    }
    if com {
        // SAFETY: pairs with the successful `CoInitializeEx` above.
        unsafe { CoUninitialize() };
    }
    result.map_err(|_| last)
}

fn shell_execute(a: &Attempt, elevated: bool) -> windows::core::Result<()> {
    let file: Vec<u16> = a.file.encode_utf16().chain(Some(0)).collect();
    let args: Option<Vec<u16>> = a
        .args
        .as_ref()
        .map(|s| s.encode_utf16().chain(Some(0)).collect());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        // NOASYNC: this thread ends right after the call, so the shell must not hand the work to another thread.
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: if elevated {
            w!("runas")
        } else {
            PCWSTR::null()
        },
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: args.as_ref().map_or(PCWSTR::null(), |a| PCWSTR(a.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: `info` and the strings it points at live across the call; the shell does not keep them.
    unsafe { ShellExecuteExW(&mut info) }
}

mod report;
pub use report::Source;

#[cfg(test)]
mod tests;
