//! What a pick on a jump list row does (`docs/dock-extras.md` 3.6). Never on the UI thread: [`spawn`] and
//! [`spawn_reveal`] run the work on a short-lived STA thread (as `actions::perform` does for a launch). A gone file shows
//! Windows' own message (no `SEE_MASK_FLAG_NO_UI`: the user asked for that file). No path is logged.

use windows::{
    core::{HSTRING, PCWSTR},
    Win32::{
        Foundation::HWND,
        System::Com::{
            CoCreateInstance, CoTaskMemFree, IBindCtx, IDataObject, CLSCTX_LOCAL_SERVER,
        },
        UI::{
            Shell::{
                ApplicationActivationManager, BHID_DataObject, IApplicationActivationManager,
                IAssocHandler, IShellItem, SHAssocEnumHandlers, SHCreateItemFromParsingName,
                SHOpenFolderAndSelectItems, SHParseDisplayName, ShellExecuteExW, AO_NONE,
                ASSOC_FILTER_RECOMMENDED, SEE_MASK_INVOKEIDLIST, SEE_MASK_NOASYNC,
                SHELLEXECUTEINFOW,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
};

use super::{worker::Sta, OpenSpec};
use crate::actions::{lnk::expand_env, process_env};

/// Whether the handler `name` (what `IAssocHandler::GetName` gives: the handler's exe path) is the exe that owns the
/// jump list: the same full path, or when one side has no folder, the same file name; without regard to case or slash.
fn is_owner(handler: &str, owner_exe: &str) -> bool {
    let norm = |s: &str| s.trim().trim_matches('"').replace('/', "\\").to_lowercase();
    let (handler, owner) = (norm(handler), norm(owner_exe));
    if handler.is_empty() || owner.is_empty() {
        return false;
    }
    let name = |s: &str| s.rsplit('\\').next().unwrap_or(s).to_string();
    handler == owner
        || ((!handler.contains('\\') || !owner.contains('\\')) && name(&handler) == name(&owner))
}

fn expand(s: &str) -> String {
    expand_env(s, process_env)
}

/// The shell item of a parsing name.
fn shell_item(parsing_name: &str) -> Option<IShellItem> {
    // SAFETY: the string outlives the call.
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(parsing_name), None::<&IBindCtx>).ok() }
}

/// The handler of the extension `ext` that is the owner's exe, among the recommended ones.
fn owner_handler(ext: &str, owner_exe: &str) -> Option<IAssocHandler> {
    // SAFETY: plain COM calls; the enumerator and the handlers are released at the end of their scope, the name string is
    // freed after it is copied.
    unsafe {
        let handlers = SHAssocEnumHandlers(&HSTRING::from(ext), ASSOC_FILTER_RECOMMENDED).ok()?;
        loop {
            let mut next = [None];
            let mut got = 0u32;
            if handlers.Next(&mut next, Some(&mut got)).is_err() || got == 0 {
                return None;
            }
            let handler: IAssocHandler = next[0].take()?;
            let name = handler.GetName().ok()?;
            let matches = name.to_string().is_ok_and(|n| is_owner(&n, owner_exe));
            CoTaskMemFree(Some(name.0 as *const _));
            if matches {
                return Some(handler);
            }
        }
    }
}

/// Opens `item` with the owner's handler. `false` when there is none or the call fails (the caller falls back).
fn open_with_owner(parsing_name: &str, owner_exe: &str) -> bool {
    let ext = match parsing_name.rfind('.') {
        Some(dot) if !parsing_name[dot..].contains(['\\', '/']) => &parsing_name[dot..],
        _ => return false,
    };
    let Some(handler) = owner_handler(ext, owner_exe) else {
        return false;
    };
    let Some(item) = shell_item(parsing_name) else {
        return false;
    };
    // SAFETY: plain COM calls on interfaces owned here.
    unsafe {
        let data: Result<IDataObject, _> = item.BindToHandler(None::<&IBindCtx>, &BHID_DataObject);
        data.and_then(|d| handler.CreateInvoker(&d))
            .and_then(|invoker| invoker.Invoke())
            .is_ok()
    }
}

/// `ShellExecuteExW` with what `file` and the strings say, or with the item's ID list (`file` is then ignored).
fn execute(file: &str, args: Option<&str>, dir: Option<&str>, id_list: bool) -> bool {
    let wide_file = HSTRING::from(file);
    let wide_args = args.map(HSTRING::from);
    let wide_dir = dir.map(HSTRING::from);
    let mut pidl = std::ptr::null_mut();
    if id_list {
        // SAFETY: `pidl` receives a list we free below.
        let parsed =
            unsafe { SHParseDisplayName(&wide_file, None::<&IBindCtx>, &mut pidl, 0, None) };
        if parsed.is_err() {
            return false;
        }
    }
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | if id_list { SEE_MASK_INVOKEIDLIST } else { 0 },
        hwnd: HWND::default(),
        lpFile: if id_list {
            PCWSTR::null()
        } else {
            PCWSTR(wide_file.as_ptr())
        },
        lpParameters: wide_args
            .as_ref()
            .map_or(PCWSTR::null(), |a| PCWSTR(a.as_ptr())),
        lpDirectory: wide_dir
            .as_ref()
            .map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        lpIDList: pidl.cast(),
        ..Default::default()
    };
    // SAFETY: every string outlives the call; the ID list is freed after it.
    let ok = unsafe { ShellExecuteExW(&mut info).is_ok() };
    if !pidl.is_null() {
        // SAFETY: the list came from `SHParseDisplayName`.
        unsafe { windows::Win32::UI::Shell::ILFree(Some(pidl)) };
    }
    ok
}

/// A packaged app's task: `ActivateApplication(aumid, args)`.
fn activate(aumid: &str, args: Option<&str>) -> bool {
    let (aumid, args) = (HSTRING::from(aumid), HSTRING::from(args.unwrap_or("")));
    // SAFETY: the strings outlive the call.
    let result = unsafe {
        CoCreateInstance::<_, IApplicationActivationManager>(
            &ApplicationActivationManager,
            None,
            CLSCTX_LOCAL_SERVER,
        )
        .and_then(|m| m.ActivateApplication(&aumid, PCWSTR(args.as_ptr()), AO_NONE))
    };
    result.is_ok()
}

/// Does what a pick on `spec` asks for; `true` when it was started. `owner_exe` is the exe of the app that owns the list
/// (a document opens with it when it is one of the file type's handlers). COM must be initialised (an STA thread).
#[allow(dead_code)] // first caller: JL3
pub fn open(spec: &OpenSpec, owner_exe: Option<&str>) -> bool {
    match spec {
        OpenSpec::Task {
            target: Some(target),
            args,
            dir,
            ..
        } => execute(
            &expand(target),
            args.as_deref().map(expand).as_deref(),
            dir.as_deref().map(expand).as_deref(),
            false,
        ),
        OpenSpec::Task {
            target: None,
            args,
            aumid: Some(aumid),
            ..
        } => activate(aumid, args.as_deref()),
        OpenSpec::Task { .. } => false,
        OpenSpec::Document { parsing_name } => {
            owner_exe.is_some_and(|exe| open_with_owner(parsing_name, exe))
                || execute(parsing_name, None, None, true)
        }
        OpenSpec::Folder { parsing_name } => execute(parsing_name, None, None, true),
    }
}

/// Opens the folder of the item and selects it ("Show in folder").
#[allow(dead_code)] // first caller: JL3
pub fn reveal(parsing_name: &str) -> bool {
    let mut pidl = std::ptr::null_mut();
    // SAFETY: `pidl` receives a list freed below; the string outlives the call.
    unsafe {
        if SHParseDisplayName(
            &HSTRING::from(parsing_name),
            None::<&IBindCtx>,
            &mut pidl,
            0,
            None,
        )
        .is_err()
        {
            return false;
        }
        let ok = SHOpenFolderAndSelectItems(pidl, None, 0).is_ok();
        windows::Win32::UI::Shell::ILFree(Some(pidl));
        ok
    }
}

fn spawn_thread(name: &str, work: impl FnOnce() -> bool + Send + 'static) {
    let started = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let _sta = Sta::enter();
            if !work() {
                log::warn!("jump list: the pick did not start anything");
            }
        });
    if let Err(e) = started {
        log::warn!("{name}: cannot start the thread: {e}");
    }
}

/// [`open`] on a short-lived STA thread; the caller closes the menu first and allows the foreground change.
#[allow(dead_code)] // first caller: JL3
pub fn spawn(spec: OpenSpec, owner_exe: Option<String>) {
    spawn_thread("dbb-jump-open", move || open(&spec, owner_exe.as_deref()));
}

/// [`reveal`] on a short-lived STA thread.
#[allow(dead_code)] // first caller: JL3
pub fn spawn_reveal(parsing_name: String) {
    spawn_thread("dbb-jump-reveal", move || reveal(&parsing_name));
}

#[cfg(test)]
mod tests;
