//! The menus of the dock's special items (`docs/dock-extras.md` 4.2, 5.4) and the rows of the empty dock that add to them:
//! the stack menu, the bin menu, "Recycle Bin" and "Add folder to dock…". Models and picks are pure; the calls that open
//! a folder, empty the bin or ask for a folder run on threads of their own (never the UI thread).

use dbb_config::{KnownFolder, Settings, Stack, StackSort};
use dbb_win::glyph::Glyph;
use std::path::PathBuf;

use super::pick::{Ctx, Edit, Outcome};
use super::{clip, jump, Cmd, MAX_TITLE_CHARS};
use crate::menu::{MenuModel, Row};

/// The values of `dock.stacks[].sort` the stack menu offers, in order, and their labels.
pub(super) const SORTS: [(StackSort, &str); 3] = [
    (StackSort::Added, "Date added"),
    (StackSort::Modified, "Date modified"),
    (StackSort::Name, "Name"),
];

/// The menu of a stack: open its folder, the order of its popover, remove it from the dock. `name` is the label of the
/// dock item.
pub fn stack_menu(name: &str, sort: StackSort) -> MenuModel {
    let sorts: Vec<Row> = SORTS
        .iter()
        .enumerate()
        .map(|(i, (s, label))| Row::item(Cmd::StackSort(i).id(), *label).checked(*s == sort))
        .collect();
    let open = format!("Open {}", clip(name, MAX_TITLE_CHARS));
    super::grouped(vec![
        vec![
            Row::item(Cmd::StackOpen.id(), open).with_glyph(Glyph::Folder),
            Row::submenu("Sort by", sorts),
        ],
        vec![Row::item(Cmd::StackRemove.id(), "Remove from dock").with_glyph(Glyph::Unpin)],
    ])
}

/// The menu of the Recycle Bin: open it, empty it. `items` is the count of the last query; "Empty Recycle Bin" is
/// disabled when the bin has nothing in it.
pub fn bin_menu(items: i64) -> MenuModel {
    let mut empty = Row::item(Cmd::BinEmpty.id(), "Empty Recycle Bin").with_glyph(Glyph::Close);
    if items <= 0 {
        empty = empty.disabled();
    }
    super::grouped(vec![
        vec![Row::item(Cmd::BinOpen.id(), "Open").with_glyph(Glyph::Folder)],
        vec![empty],
    ])
}

/// The item menu of a stack's popover (our glass menu; Shift + right click opens the shell's own menu instead): open the
/// item, choose a program for it, show it in Explorer, copy it, move it to the Recycle Bin.
pub fn item_menu() -> MenuModel {
    super::grouped(vec![
        vec![
            Row::item(Cmd::ItemOpen.id(), "Open"),
            Row::item(Cmd::ItemOpenWith.id(), "Open with…"),
            Row::item(Cmd::ItemShow.id(), "Show in Explorer").with_glyph(Glyph::Folder),
        ],
        vec![
            Row::item(Cmd::ItemCopy.id(), "Copy"),
            Row::item(Cmd::ItemTrash.id(), "Move to Recycle Bin"),
        ],
    ])
}

/// A row of this file or of the jump list.
fn is_extra(cmd: Cmd) -> bool {
    matches!(
        cmd,
        Cmd::ItemOpen
            | Cmd::ItemOpenWith
            | Cmd::ItemShow
            | Cmd::ItemCopy
            | Cmd::ItemTrash
            | Cmd::StackOpen
            | Cmd::StackSort(_)
            | Cmd::StackRemove
            | Cmd::BinOpen
            | Cmd::BinEmpty
            | Cmd::RecycleBin
            | Cmd::AddFolder
            | Cmd::Jump(_)
            | Cmd::JumpOpen(_)
            | Cmd::JumpRemove(_)
            | Cmd::JumpLocation(_)
    )
}

/// What a pick means for the rows of this file and of the jump list (a row in a menu it does not belong to does
/// nothing); `None` for any other row.
pub(super) fn resolve(cmd: Cmd, ctx: &Ctx, settings: &Settings) -> Option<Outcome> {
    let outcome = match (cmd, ctx) {
        // A stack that left the list while the menu was open does nothing.
        (Cmd::StackOpen, Ctx::Stack(target)) => {
            stack_in(settings, target).map_or(Outcome::None, |s| Outcome::OpenStack(s.clone()))
        }
        (Cmd::StackSort(k), Ctx::Stack(target)) => stack_in(settings, target)
            .map_or(Outcome::None, |s| {
                Outcome::Edit(Edit::StackSort(s.clone(), SORTS[k].0))
            }),
        (Cmd::StackRemove, Ctx::Stack(target)) => stack_in(settings, target)
            .map_or(Outcome::None, |s| {
                Outcome::Edit(Edit::RemoveStack(s.clone()))
            }),
        (Cmd::BinOpen, Ctx::Bin) => Outcome::OpenBin,
        (Cmd::BinEmpty, Ctx::Bin) => Outcome::EmptyBin,
        (Cmd::RecycleBin, Ctx::DockEmpty) => {
            Outcome::Edit(Edit::RecycleBin(!settings.dock.recycle_bin))
        }
        (Cmd::AddFolder, Ctx::DockEmpty) => Outcome::AddFolder,
        (Cmd::ItemOpen, Ctx::StackItem(p)) => Outcome::ItemOpen(p.clone()),
        (Cmd::ItemOpenWith, Ctx::StackItem(p)) => Outcome::ItemOpenWith(p.clone()),
        (Cmd::ItemShow, Ctx::StackItem(p)) => Outcome::ItemShow(p.clone()),
        (Cmd::ItemCopy, Ctx::StackItem(p)) => Outcome::ItemCopy(p.clone()),
        (Cmd::ItemTrash, Ctx::StackItem(p)) => Outcome::ItemTrash(p.clone()),
        (_, Ctx::Dock(a)) => jump::resolve(cmd, a),
        _ => Outcome::None,
    };
    is_extra(cmd).then_some(outcome)
}

// --- the folder of a stack -----------------------------------------------------------------------------------------------

/// The folder a stack stands for: its known folder as the shell has it now (a moved Downloads folder is followed), else
/// its path.
pub(crate) fn stack_path(stack: &Stack) -> Option<PathBuf> {
    stack
        .known
        .and_then(known_path)
        .or_else(|| stack.path.as_deref().map(PathBuf::from))
}

/// `SHGetKnownFolderPath` of a known folder name of `dock.stacks`.
fn known_path(folder: KnownFolder) -> Option<PathBuf> {
    use windows::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{
            FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music,
            FOLDERID_Pictures, FOLDERID_Profile, FOLDERID_Videos, SHGetKnownFolderPath,
            KF_FLAG_DEFAULT,
        },
    };
    let id = match folder {
        KnownFolder::Downloads => &FOLDERID_Downloads,
        KnownFolder::Documents => &FOLDERID_Documents,
        KnownFolder::Desktop => &FOLDERID_Desktop,
        KnownFolder::Pictures => &FOLDERID_Pictures,
        KnownFolder::Music => &FOLDERID_Music,
        KnownFolder::Videos => &FOLDERID_Videos,
        KnownFolder::Home => &FOLDERID_Profile,
    };
    // SAFETY: the returned string is copied and freed with `CoTaskMemFree`.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let path = p.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(p.0 as *const _));
        path
    }
}

/// Every known folder a stack can name, with its path now.
fn known_paths() -> Vec<(KnownFolder, String)> {
    [
        KnownFolder::Downloads,
        KnownFolder::Documents,
        KnownFolder::Desktop,
        KnownFolder::Pictures,
        KnownFolder::Music,
        KnownFolder::Videos,
        KnownFolder::Home,
    ]
    .into_iter()
    .filter_map(|k| Some((k, known_path(k)?.to_string_lossy().into_owned())))
    .collect()
}

/// True when two entries of `dock.stacks` stand for the same folder: the same known folder (it wins over a path), or, with
/// no known folder on either, the same path.
pub(super) fn same_stack(a: &Stack, b: &Stack) -> bool {
    match (a.known, b.known) {
        (Some(x), Some(y)) => x == y,
        (None, None) => match (&a.path, &b.path) {
            (Some(x), Some(y)) => same_folder(x, y),
            _ => false,
        },
        _ => false,
    }
}

/// The entry of `settings.dock.stacks` that stands for `target` now, if it is still there.
fn stack_in<'a>(settings: &'a Settings, target: &Stack) -> Option<&'a Stack> {
    settings.dock.stacks.iter().find(|s| same_stack(s, target))
}

fn same_folder(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        s.trim()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    !norm(a).is_empty() && norm(a) == norm(b)
}

/// The stack of a folder the user picked: a known folder when it is one (the shell then follows a move of it), else the
/// path.
pub(super) fn stack_for_path(path: &str, known: &[(KnownFolder, String)]) -> Stack {
    match known.iter().find(|(_, p)| same_folder(p, path)) {
        Some((k, _)) => Stack::of_known(*k),
        None => Stack {
            known: None,
            path: Some(path.to_string()),
            sort: StackSort::default(),
            name: None,
        },
    }
}

/// Appends `new` to `stacks` unless the dock has that folder already (the same known folder, or the same path, whatever
/// the way each is named). `true` when it was added.
pub(super) fn add_stack(
    stacks: &mut Vec<Stack>,
    new: Stack,
    known: &[(KnownFolder, String)],
) -> bool {
    let place = |s: &Stack| -> Option<String> {
        s.known
            .and_then(|k| known.iter().find(|(f, _)| *f == k).map(|(_, p)| p.clone()))
            .or_else(|| s.path.clone())
    };
    let wanted = place(&new);
    let present = stacks.iter().any(|s| match (&wanted, place(s)) {
        (Some(w), Some(p)) => same_folder(w, &p),
        _ => false,
    });
    if !present {
        stacks.push(new);
    }
    !present
}

// --- the calls -----------------------------------------------------------------------------------------------------------

/// Runs `work` on a short-lived STA thread named `name` (shell dialogs and the bin need an apartment, and nothing here may
/// block the UI thread).
fn spawn_sta(name: &str, work: impl FnOnce() + Send + 'static) {
    use windows::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    let started = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            // SAFETY: balanced by `CoUninitialize` below, only when it succeeded.
            let com =
                unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
                    .is_ok();
            work();
            if com {
                // SAFETY: pairs with the successful `CoInitializeEx` above.
                unsafe { CoUninitialize() };
            }
        });
    if let Err(e) = started {
        log::warn!("{name}: cannot start the thread: {e}");
    }
}

/// Opens the folder of `stack` in Explorer.
pub(super) fn open_stack(stack: &Stack) {
    match stack_path(stack) {
        Some(path) => super::pick::launch_windows(path.to_string_lossy().into_owned()),
        None => log::warn!("menu: a stack has no folder to open"),
    }
}

/// "Open with…" of a stack item: Windows' own dialog, which blocks until the user decides, so it runs on a thread with
/// an apartment of its own.
pub(super) fn open_with(path: PathBuf) {
    crate::apps::launch::allow_foreground();
    spawn_sta("dbb-open-with", move || {
        if let Err(e) = dbb_win::shell_item::open_with(None, &path) {
            log::warn!("menu: {e}");
        }
    });
}

/// "Copy" of a stack item: the shell's data object goes on the clipboard (OLE is up on the UI thread, where this runs).
pub(super) fn copy_item(path: &std::path::Path) {
    if let Err(e) = dbb_win::shell_item::copy_to_clipboard(path) {
        log::warn!("menu: cannot copy {}: {e}", path.display());
    }
}

/// "Add folder to dock…": the folder picker (`FOS_PICKFOLDERS`), then one write of `dock.stacks`.
pub(super) fn add_folder() {
    crate::apps::launch::allow_foreground();
    spawn_sta("dbb-add-folder", || {
        let Some(path) = pick_folder() else {
            return; // cancelled
        };
        let Some(file) = dbb_config::settings_path() else {
            log::warn!("menu: no settings file (LOCALAPPDATA is not set)");
            return;
        };
        let known = known_paths();
        let stack = stack_for_path(&path, &known);
        if let Err(e) = dbb_config::update(&file, |s| {
            add_stack(&mut s.dock.stacks, stack, &known);
        }) {
            log::warn!("menu: cannot write the settings: {e}");
        }
    });
}

/// The folder picker: one folder of the file system. Blocks until the user answers (call it on a thread of its own).
/// `None` when cancelled or when the dialog could not be made.
fn pick_folder() -> Option<String> {
    use windows::{
        core::w,
        Win32::{
            System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL},
            UI::Shell::{
                FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS,
                SIGDN_FILESYSPATH,
            },
        },
    };
    // SAFETY: COM is initialised on this thread by `spawn_sta`; the path string the dialog returns is copied and freed
    // with `CoTaskMemFree`.
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        let options = dialog.GetOptions().ok()?;
        dialog
            .SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)
            .ok()?;
        dialog.SetTitle(w!("Add a folder to the dock")).ok()?;
        dialog.Show(None).ok()?; // an error here is also "cancelled"
        let item = dialog.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        path
    }
}
