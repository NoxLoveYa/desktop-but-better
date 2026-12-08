//! Runs `Step`s. Nothing here waits on another app: windows get `PostMessageW` / `ShowWindowAsync`; a launch or "Show in
//! Explorer" runs on a short-lived worker thread (COM apartment, `ShellExecuteW`), so
//! the UI thread is never held by the shell either.

use std::path::Path;

use windows::{
    core::{HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::Com::{
            CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
        },
        UI::{
            Shell::{
                AssocQueryStringW, ShellExecuteW, ASSOCF, ASSOCF_INIT_IGNOREUNKNOWN,
                ASSOCF_NOTRUNCATE, ASSOCSTR_EXECUTABLE,
            },
            WindowsAndMessaging::{
                PostMessageW, ShowWindowAsync, SW_MINIMIZE, SW_SHOWNORMAL, WM_CLOSE,
            },
        },
    },
};

use super::{jumplist, pins, AppRef, Launch, Step};
use crate::apps::launch::{self, allow_foreground, Target};
use crate::apps::pending;
use crate::apps::AppId;

fn hwnd(h: isize) -> HWND {
    HWND(h as *mut _)
}

/// Runs the steps in order. `settings_file` is where `Pin` and `Unpin` write (`None`: they are skipped with a
/// warning). Failures are logged and do not stop the later steps.
pub fn perform(steps: &[Step], settings_file: Option<&Path>) {
    for step in steps {
        match step {
            Step::Close(h) => {
                // SAFETY: `PostMessageW` takes any window handle and fails for a dead one.
                if let Err(e) =
                    unsafe { PostMessageW(Some(hwnd(*h)), WM_CLOSE, WPARAM(0), LPARAM(0)) }
                {
                    log::debug!("WM_CLOSE to {h:#x}: {e}");
                }
            }
            Step::ForceQuit(hwnds) => {
                let hwnds = hwnds.clone();
                spawn_worker("dbb-force-quit", move || super::force_quit::perform(&hwnds));
            }
            Step::Minimise(h) => {
                // SAFETY: `ShowWindowAsync` posts the request to the window's thread and returns at once.
                unsafe {
                    let _ = ShowWindowAsync(hwnd(*h), SW_MINIMIZE);
                }
            }
            // The user just clicked our menu: the click is the last input, so the raise (with its fallback) is allowed.
            Step::Activate { hwnd: h, restore } => {
                launch::activate(launch::Source::Menu, *h, *restore)
            }
            Step::NewWindow {
                aumid,
                image_path,
                fallback,
            } => {
                // The user just picked this in our menu: the launched app may take the foreground, and its new window
                // is brought forward when it shows up.
                allow_foreground();
                note_launch(fallback);
                let (aumid, image) = (aumid.clone(), image_path.clone());
                let fallback = fallback.clone();
                spawn_worker("dbb-launch", move || {
                    new_window(aumid.as_deref(), image.as_deref(), &fallback)
                });
            }
            Step::Reveal(path) => {
                allow_foreground();
                let path = path.clone();
                spawn_worker("dbb-reveal", move || reveal(&path));
            }
            Step::Pin(app) => write_pin(settings_file, app, true),
            Step::Unpin(app) => write_pin(settings_file, app, false),
        }
    }
}

/// Records a menu launch for [`crate::apps::pending`]: the app's first new window comes to the front.
fn note_launch(l: &Launch) {
    pending::note_click(launch_ids(l));
}

/// The identities the launched app can show up as.
fn launch_ids(l: &Launch) -> Vec<AppId> {
    let target = match l {
        Launch::AppsFolder(aumid) => Target::from_aumid(aumid.clone()),
        Launch::Path { path, .. } => Target::from_path(path.clone()),
    };
    target.app_ids()
}

fn write_pin(settings_file: Option<&Path>, app: &AppRef, pin: bool) {
    let Some(file) = settings_file else {
        log::warn!("pin: no settings file (LOCALAPPDATA is not set)");
        return;
    };
    let result = if pin {
        pins::pin_app(file, app)
    } else {
        pins::unpin_app(file, app)
    };
    if let Err(e) = result {
        log::warn!("{} failed: {e}", if pin { "pin" } else { "unpin" });
    }
}

fn spawn_worker(name: &str, f: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(f) {
        log::warn!("{name}: cannot start the worker thread: {e}");
    }
}

/// A COM apartment for the life of the guard (the shell wants one before `ShellExecute` and the item-ID calls).
pub(super) struct Apartment(bool);

impl Apartment {
    pub(super) fn enter() -> Self {
        // SAFETY: a plain call; paired with `CoUninitialize` in `drop` only when it succeeded.
        let ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
            .is_ok();
        Self(ok)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful `CoInitializeEx` of `enter`.
            unsafe { CoUninitialize() };
        }
    }
}

pub(super) fn shell_execute(file: &str, args: Option<&str>, dir: Option<&str>) -> bool {
    let file = HSTRING::from(file);
    let args = args.map(HSTRING::from);
    let dir = dir.map(HSTRING::from);
    // SAFETY: the strings outlive the call; the result is an HINSTANCE-style code, above 32 on success.
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR::null(),
            &file,
            args.as_ref().map_or(PCWSTR::null(), |a| PCWSTR(a.as_ptr())),
            dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
            SW_SHOWNORMAL,
        )
    };
    result.0 as isize > 32
}

/// Something is set up to open files with the extension `ext` (with the dot, ".md"): the association names a program.
pub fn has_association(ext: &str) -> bool {
    // Without IGNOREUNKNOWN an extension nobody handles still answers with the "Open with" program of the Unknown type.
    const FLAGS: ASSOCF = ASSOCF(ASSOCF_NOTRUNCATE.0 | ASSOCF_INIT_IGNOREUNKNOWN.0);
    let ext = HSTRING::from(ext);
    let mut len = 0u32;
    // SAFETY: `ext` outlives both calls; the first only asks for the length (the call then reports S_FALSE and sets
    // `len`), the second writes at most `len` units into `buf`.
    unsafe {
        let _ = AssocQueryStringW(
            FLAGS,
            ASSOCSTR_EXECUTABLE,
            &ext,
            PCWSTR::null(),
            None,
            &mut len,
        );
        if len == 0 {
            return false;
        }
        let mut buf = vec![0u16; len as usize];
        AssocQueryStringW(
            FLAGS,
            ASSOCSTR_EXECUTABLE,
            &ext,
            PCWSTR::null(),
            Some(PWSTR(buf.as_mut_ptr())),
            &mut len,
        )
        .is_ok()
    }
}

/// Opens a file or a URL with its default app, on a worker thread (the About popover's links).
pub fn open_target(target: &str) {
    allow_foreground();
    let target = target.to_string();
    spawn_worker("dbb-open", move || {
        let _com = Apartment::enter();
        if !shell_execute(&target, None, None) {
            log::warn!("cannot open {target}");
        }
    });
}

fn launch(target: &Launch) {
    let _com = Apartment::enter();
    let ok = match target {
        Launch::AppsFolder(aumid) => {
            shell_execute(&format!("shell:AppsFolder\\{aumid}"), None, None)
        }
        Launch::Path { path, args } => {
            let dir = Path::new(path)
                .parent()
                .filter(|d| d.is_dir())
                .map(|d| d.to_string_lossy().into_owned());
            shell_execute(
                path,
                args.as_deref().filter(|a| !a.is_empty()),
                dir.as_deref(),
            )
        }
    };
    if !ok {
        log::warn!("New window: cannot start {target:?}");
        pending::cancel(&launch_ids(target));
    }
}

/// "New window" on a worker: the "new window" task of the app's jump list, else (no task, or it did not start) the plain
/// launch of `fallback`.
fn new_window(aumid: Option<&str>, image: Option<&str>, fallback: &Launch) {
    let _com = Apartment::enter();
    match jumplist::find_new_window(aumid, image) {
        Some(task) if jumplist::run(&task) => {
            log::info!("New window: jump list task {} started", task.describe());
            return;
        }
        Some(task) => log::info!(
            "New window: jump list task {} did not start, starting the app again",
            task.describe()
        ),
        None => log::info!("New window: no jump list task, starting the app again"),
    }
    launch(fallback);
}

/// Opens the folder of `path` with the file selected: `explorer.exe /select,"<path>"`, the documented command line.
/// `SHOpenFolderAndSelectItems` does the same through item-ID lists, but its types sit behind the `windows` feature
/// `Win32_UI_Shell_Common`, which the workspace list does not have; the command line needs no new feature.
fn reveal(path: &str) {
    let _com = Apartment::enter();
    if !shell_execute("explorer.exe", Some(&format!("/select,\"{path}\"")), None) {
        // The path is the user's: the log never names it.
        log::warn!("Show in Explorer: cannot open the folder");
    }
}

#[cfg(test)]
mod tests;
