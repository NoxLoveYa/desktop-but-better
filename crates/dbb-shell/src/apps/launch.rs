//! Launching and activating apps (docs/shell-design.md 6.1, W6a). The dock's left-click rules are a pure function
//! ([`click_action`]); the calls into other processes are asynchronous: `ShellExecuteExW` runs on a short-lived thread
//! of its own (a slow shortcut or a network share never stalls the UI), windows are restored and minimised with
//! `ShowWindowAsync`, and `SetForegroundWindow` does not wait for the target.

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::HWND,
        System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
        UI::{
            Shell::{ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW},
            WindowsAndMessaging::{
                AllowSetForegroundWindow, GetForegroundWindow, GetMessageTime, IsHungAppWindow,
                IsIconic, ShowWindowAsync, ASFW_ANY, SW_MINIMIZE, SW_RESTORE, SW_SHOWNORMAL,
            },
        },
    },
};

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

    /// The ways to reach the target, best first: the AUMID in the apps folder, then the path with its arguments.
    pub fn attempts(&self) -> Vec<Attempt> {
        let mut v = Vec::new();
        if let Some(a) = non_empty(&self.aumid) {
            v.push(Attempt {
                file: format!("{APPS_FOLDER}{a}"),
                args: None,
            });
        }
        if let Some(p) = non_empty(&self.path) {
            v.push(Attempt {
                file: p.to_string(),
                args: non_empty(&self.args).map(str::to_string),
            });
        }
        v
    }
}

/// A window of an app as the click rules see it. `hwnd` is the raw window handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppWindow {
    pub hwnd: isize,
    pub minimized: bool,
}

impl From<&super::WindowInfo> for AppWindow {
    fn from(w: &super::WindowInfo) -> Self {
        Self {
            hwnd: w.hwnd,
            minimized: w.minimized,
        }
    }
}

impl AppWindow {
    /// Reads the minimised state of a window now (`IsIconic` does not wait for the window's thread).
    pub fn probe(hwnd: isize) -> Self {
        // SAFETY: a plain call; a window that is gone gives false.
        let minimized = unsafe { IsIconic(HWND(hwnd as *mut _)) }.as_bool();
        Self { hwnd, minimized }
    }
}

/// What a left click on a dock icon does (6.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClickAction {
    /// Not running: start the target.
    Launch,
    /// Already starting, nothing to activate yet: a second click does nothing.
    Ignore,
    /// Bring a window forward, restoring it first when it is minimised.
    Activate { hwnd: isize, restore: bool },
    /// The app is in front: minimise all its windows that are not minimised yet.
    MinimizeAll(Vec<isize>),
}

/// Left-click rules. `windows` are the app's windows, most recently active first; `foreground` = the app owns the
/// foreground window; `starting` = a launch is under way (its first window has not appeared).
pub fn click_action(windows: &[AppWindow], foreground: bool, starting: bool) -> ClickAction {
    let Some(first) = windows.first() else {
        return if starting {
            ClickAction::Ignore
        } else {
            ClickAction::Launch
        };
    };
    if foreground {
        let open: Vec<isize> = windows
            .iter()
            .filter(|w| !w.minimized)
            .map(|w| w.hwnd)
            .collect();
        if !open.is_empty() {
            return ClickAction::MinimizeAll(open);
        }
    }
    ClickAction::Activate {
        hwnd: first.hwnd,
        restore: first.minimized,
    }
}

/// What bringing a window to the front takes, decided from the state at the click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RaisePlan {
    /// Restore it first (it is minimised; only then: `SW_RESTORE` would un-maximise a maximised window).
    pub restore: bool,
    /// The fallback may borrow the foreground thread's input state ([`crate::glass_window::raise_foreground`]).
    pub attach: bool,
}

/// Pure decision of [`activate`]. `None`: nothing to do (the window is in front already and not minimised: the click
/// rules chose to activate it anyway, for example after a stale probe). `click_is_last_input`: the user gave no input
/// since the click, so it still entitles us to the foreground; with other input since, Windows is left to flash the
/// taskbar button instead of pulling the app in front of what the user types in. `target_hung`: a hung window never
/// reads its queue, so no attachment (the foreground window's hang is checked at the call, where it is known).
pub fn raise_plan(
    minimized: bool,
    already_front: bool,
    click_is_last_input: bool,
    target_hung: bool,
) -> Option<RaisePlan> {
    if already_front && !minimized {
        return None;
    }
    Some(RaisePlan {
        restore: minimized,
        attach: click_is_last_input && !target_hung,
    })
}

/// Brings a window of another app to the front on the monitor it is on (it is never moved): restores it when
/// `restore` (minimised), then raises it. Call it on the UI thread while handling the user's click: our input
/// windows are `WS_EX_NOACTIVATE`, so the process is never the foreground one, and a bare `SetForegroundWindow`
/// later only flashes the taskbar button. The click is the last input then, which is what Windows asks for.
pub fn activate(hwnd: isize, restore: bool) {
    let h = HWND(hwnd as *mut _);
    // SAFETY: plain calls with a handle by value (it may be stale: the calls then fail or answer false), and a read of
    // the time of the message being handled.
    let (front, hung, click) = unsafe {
        (
            GetForegroundWindow(),
            IsHungAppWindow(h).as_bool(),
            GetMessageTime() as u32,
        )
    };
    let click_is_last_input = super::hook::last_input_tick()
        .is_some_and(|last| !super::pending::input_after_click(last, click));
    let Some(plan) = raise_plan(restore, front == h, click_is_last_input, hung) else {
        return;
    };
    if plan.restore {
        // SAFETY: posts to the window's thread and returns at once; it does not wait for a hung window.
        let _ = unsafe { ShowWindowAsync(h, SW_RESTORE) };
    }
    crate::glass_window::raise_foreground(h, plan.attach);
}

/// Minimises windows, each asynchronously.
pub fn minimize_all(hwnds: &[isize]) {
    for &hwnd in hwnds {
        // SAFETY: a plain asynchronous call on a handle that may be stale.
        let _ = unsafe { ShowWindowAsync(HWND(hwnd as *mut _), SW_MINIMIZE) };
    }
}

/// Starts the target on a thread of its own. `done` runs on that thread with the outcome (post a message from it;
/// never touch UI state): `Ok` as soon as the shell accepted the launch, `Err` with the last failure otherwise.
pub fn launch(target: Target, done: impl FnOnce(Result<(), String>) + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("dbb-launch".into())
        .spawn({
            let target = target.clone();
            move || done(launch_blocking(&target))
        });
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

/// Performs a click action. `Launch` starts `target` through [`launch`] and brings its first window forward
/// ([`super::pending`]); the other actions ignore `done`.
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
        ClickAction::Ignore => {}
        ClickAction::Activate { hwnd, restore } => activate(*hwnd, *restore),
        ClickAction::MinimizeAll(hwnds) => minimize_all(hwnds),
    }
}

fn launch_blocking(target: &Target) -> Result<(), String> {
    let attempts = target.attempts();
    if attempts.is_empty() {
        return Err("the target has neither an AUMID nor a path".into());
    }
    // SAFETY: balanced with `CoUninitialize` below; an STA is what the shell's verbs and handlers expect.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    let mut last = String::new();
    let mut result = Err(String::new());
    for a in &attempts {
        match shell_execute(a) {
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

fn shell_execute(a: &Attempt) -> windows::core::Result<()> {
    let file: Vec<u16> = a.file.encode_utf16().chain(Some(0)).collect();
    let args: Option<Vec<u16>> = a
        .args
        .as_ref()
        .map(|s| s.encode_utf16().chain(Some(0)).collect());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        // NOASYNC: this thread ends right after the call, so the shell must not hand the work to another thread.
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: args.as_ref().map_or(PCWSTR::null(), |a| PCWSTR(a.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: `info` and the strings it points at live across the call; the shell does not keep them.
    unsafe { ShellExecuteExW(&mut info) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(hwnd: isize, minimized: bool) -> AppWindow {
        AppWindow { hwnd, minimized }
    }

    #[test]
    fn not_running_launches_once() {
        assert_eq!(click_action(&[], false, false), ClickAction::Launch);
        assert_eq!(click_action(&[], false, true), ClickAction::Ignore);
        // A stale foreground flag changes nothing without windows.
        assert_eq!(click_action(&[], true, false), ClickAction::Launch);
    }

    #[test]
    fn a_background_app_comes_forward_on_its_most_recent_window() {
        assert_eq!(
            click_action(&[w(5, false), w(6, false)], false, false),
            ClickAction::Activate {
                hwnd: 5,
                restore: false
            }
        );
    }

    #[test]
    fn a_minimised_most_recent_window_is_restored() {
        assert_eq!(
            click_action(&[w(5, true), w(6, false)], false, false),
            ClickAction::Activate {
                hwnd: 5,
                restore: true
            }
        );
    }

    #[test]
    fn the_foreground_app_minimises_all_its_open_windows() {
        assert_eq!(
            click_action(&[w(5, false)], true, false),
            ClickAction::MinimizeAll(vec![5])
        );
        assert_eq!(
            click_action(&[w(5, false), w(6, true), w(7, false)], true, false),
            ClickAction::MinimizeAll(vec![5, 7])
        );
    }

    #[test]
    fn a_foreground_app_with_everything_minimised_is_restored_instead() {
        assert_eq!(
            click_action(&[w(5, true), w(6, true)], true, false),
            ClickAction::Activate {
                hwnd: 5,
                restore: true
            }
        );
    }

    #[test]
    fn starting_does_not_block_activating_an_existing_window() {
        assert_eq!(
            click_action(&[w(5, false)], false, true),
            ClickAction::Activate {
                hwnd: 5,
                restore: false
            }
        );
    }

    #[test]
    fn a_minimised_window_is_restored_then_raised() {
        assert_eq!(
            raise_plan(true, false, true, false),
            Some(RaisePlan {
                restore: true,
                attach: true
            })
        );
        // Never in front while minimised, but a stale foreground answer still restores.
        assert_eq!(
            raise_plan(true, true, true, false),
            Some(RaisePlan {
                restore: true,
                attach: true
            })
        );
    }

    #[test]
    fn a_background_window_is_raised_without_a_restore() {
        assert_eq!(
            raise_plan(false, false, true, false),
            Some(RaisePlan {
                restore: false,
                attach: true
            })
        );
    }

    #[test]
    fn a_window_that_is_in_front_already_is_left_alone() {
        assert_eq!(raise_plan(false, true, true, false), None);
    }

    #[test]
    fn no_attachment_after_other_input_or_to_a_hung_window() {
        assert_eq!(
            raise_plan(false, false, false, false),
            Some(RaisePlan {
                restore: false,
                attach: false
            })
        );
        assert_eq!(
            raise_plan(true, false, true, true),
            Some(RaisePlan {
                restore: true,
                attach: false
            })
        );
    }

    #[test]
    fn a_launch_never_runs_on_the_calling_thread() {
        let (tx, rx) = std::sync::mpsc::channel();
        // No AUMID and no path: the worker answers with an error without starting anything.
        launch(Target::default(), move |result| {
            tx.send((std::thread::current().id(), result)).unwrap()
        });
        let (worker, result) = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the worker answered");
        assert_ne!(worker, std::thread::current().id());
        assert!(result.is_err());
    }

    #[test]
    fn attempts_prefer_the_aumid_then_the_path() {
        let t = Target {
            aumid: Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into()),
            path: Some(r"C:\Windows\System32\calc.exe".into()),
            args: Some("/x".into()),
        };
        assert_eq!(
            t.attempts(),
            vec![
                Attempt {
                    file: r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into(),
                    args: None
                },
                Attempt {
                    file: r"C:\Windows\System32\calc.exe".into(),
                    args: Some("/x".into())
                },
            ]
        );
    }

    #[test]
    fn empty_and_blank_fields_are_ignored() {
        let t = Target {
            aumid: Some("  ".into()),
            path: Some("a.exe".into()),
            args: Some("".into()),
        };
        assert_eq!(
            t.attempts(),
            vec![Attempt {
                file: "a.exe".into(),
                args: None
            }]
        );
        assert!(Target::default().attempts().is_empty());
        assert!(Target::from_pin(&dbb_config::Pin::default()).is_none());
    }

    #[test]
    fn the_app_id_follows_the_aumid_then_the_path() {
        use super::super::AppId;
        let both = Target {
            aumid: Some("A!B".into()),
            path: Some("C:/X.exe".into()),
            args: None,
        };
        assert_eq!(both.app_id(), Some(AppId::Aumid("a!b".into())));
        assert_eq!(
            Target::from_path("C:/X.exe").app_id(),
            Some(AppId::Path("c:\\x.exe".into()))
        );
        assert_eq!(Target::default().app_id(), None);
    }

    #[test]
    fn every_identity_of_a_target_is_listed_aumid_first() {
        use super::super::AppId;
        let both = Target {
            aumid: Some("A!B".into()),
            path: Some("C:/X.exe".into()),
            args: None,
        };
        assert_eq!(
            both.app_ids(),
            vec![AppId::Aumid("a!b".into()), AppId::Path("c:\\x.exe".into())]
        );
        assert_eq!(
            Target::from_path(r"C:\Windows\explorer.exe").app_ids(),
            vec![AppId::explorer()]
        );
        assert!(Target::default().app_ids().is_empty());
    }

    #[test]
    fn a_pin_maps_to_a_target() {
        let pin = dbb_config::Pin {
            aumid: Some("A!B".into()),
            path: None,
            args: None,
            name: Some("x".into()),
        };
        assert_eq!(Target::from_pin(&pin), Some(Target::from_aumid("A!B")));
    }
}
