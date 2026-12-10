# Credits

## Thanks

### Seelen UI

[Seelen UI](https://github.com/eythaann/Seelen-UI) (AGPL-3.0) hides and restores the Windows taskbar in production.
Its source was studied during the design of phase 1. **No code was copied.** This project is a clean-room
implementation: the spec in `docs/` describes behaviour, Windows APIs and reasons in its own words, and the
developers who write code here do not read Seelen UI's source.

Techniques and fixes learned from it, with the file each was learned from:

- Hide with two steps: the auto-hide app-bar state frees the work area, then hiding the taskbar windows removes them.
  [`src/service/modules/taskbar/application/windows.rs`](https://github.com/eythaann/Seelen-UI/blob/master/src/service/modules/taskbar/application/windows.rs)
- Change the auto-hide state only when it differs: `ABM_SETSTATE` re-runs explorer's auto-hide logic and re-shows the
  taskbar, and in a loop it crashed explorer on Windows 10 21H2.
  [`src/service/modules/taskbar/application/windows.rs`](https://github.com/eythaann/Seelen-UI/blob/master/src/service/modules/taskbar/application/windows.rs),
  [`changelog.md`](https://github.com/eythaann/Seelen-UI/blob/master/changelog.md)
- The auto-hide state is shared by all taskbars and belongs to the primary one.
  [`src/service/modules/taskbar/application/windows.rs`](https://github.com/eythaann/Seelen-UI/blob/master/src/service/modules/taskbar/application/windows.rs)
- A focused taskbar stays shown, so move the focus to the desktop first, and only once per pass.
  [`src/service/modules/taskbar/application/windows.rs`](https://github.com/eythaann/Seelen-UI/blob/master/src/service/modules/taskbar/application/windows.rs)
- Taskbars appear and vanish on explorer restart and monitor changes, so look them up again instead of trusting old
  handles; recognize them by class plus an empty title.
  [`src/service/modules/taskbar/application/windows.rs`](https://github.com/eythaann/Seelen-UI/blob/master/src/service/modules/taskbar/application/windows.rs)
- Explorer re-shows the taskbar shortly after it is hidden: coalesce hide requests so none is lost, and check again a
  little later.
  [`src/service/modules/taskbar/application/mod.rs`](https://github.com/eythaann/Seelen-UI/blob/master/src/service/modules/taskbar/application/mod.rs)
- Re-hide on `EVENT_OBJECT_SHOW` of `Shell_TrayWnd` and `Shell_SecondaryTrayWnd`; wait for show rather than create,
  because changing the app-bar state during creation can crash explorer; ignore the taskbar's child windows.
  [`src/background/widgets/weg/windows/raw_events.rs`](https://github.com/eythaann/Seelen-UI/blob/master/src/background/widgets/weg/windows/raw_events.rs)
- Filter WinEvents to `idObject == OBJID_WINDOW` before any other work.
  [`src/background/platform/hook/windows/mod.rs`](https://github.com/eythaann/Seelen-UI/blob/master/src/background/platform/hook/windows/mod.rs)
- Keep the hidden state in a long-lived process separate from the UI, and restore on its shutdown path.
  [`src/service/main.rs`](https://github.com/eythaann/Seelen-UI/blob/master/src/service/main.rs),
  [`src/service/cli/processing.rs`](https://github.com/eythaann/Seelen-UI/blob/master/src/service/cli/processing.rs)
- Receive `WM_QUERYENDSESSION` and `WM_ENDSESSION` through a hidden window so logoff and shutdown restore promptly.
  [`src/service/modules/lifecycle/application/windows.rs`](https://github.com/eythaann/Seelen-UI/blob/master/src/service/modules/lifecycle/application/windows.rs)
- Restore the user's initial auto-hide state instead of a fixed one (an earlier fix recorded in its changelog).
  [`changelog.md`](https://github.com/eythaann/Seelen-UI/blob/master/changelog.md)
- Do not trust `SetForegroundWindow`'s return value; `AttachThreadInput` is the non-invasive way to get foreground
  rights; synthetic key taps have side effects.
  [`libs/utils/src/windows/foreground.rs`](https://github.com/eythaann/Seelen-UI/blob/master/libs/utils/src/windows/foreground.rs)
- `APPBARDATA` / `SHAppBarMessage` usage facts for the state messages.
  [`libs/utils/src/windows/app_bar.rs`](https://github.com/eythaann/Seelen-UI/blob/master/libs/utils/src/windows/app_bar.rs)
- Activation fallback (attach to the foreground thread, then an injected Alt+Ctrl tap, and an elevated service for protected
  foregrounds): technique studied in Seelen UI (https://github.com/eythaann/Seelen-UI, AGPL-3.0); no code copied. Built as
  the `dbb-activate` ladder (`docs/window-switching.md` 2.5, 2.8; option C of `docs/proposals/fullscreen-activation.md`,
  chosen by the owner on 2026-12-07). The design agent studied the behaviour; the implementing agent worked from the proposal and
  Microsoft's documentation only.
- Watch explorer's own tray instead of racing it: a `WH_CALLWNDPROC` hook limited to the thread of explorer's `Shell_TrayWnd` sees every `Shell_NotifyIcon` call explorer receives (none lost to the z-order race, elevated and SYSTEM senders included); load the hook DLL from a copy named by its content hash, since explorer keeps it mapped after unhooking.
  Learned from the project's behaviour as the design phase described it (`docs/shell-design.md` 6.5, "How Seelen UI gets them"); the design record names no file, so none is linked, and the code here (`crates/dbb-trayhook`, `host/observe/`) was written from Microsoft's documentation only.
- Keep the list of apps current without polling: watch the user's and the common Start Menu program folders for file
  changes, and listen to the package catalog's install, update and uninstall events (the Start launcher's app list,
  `docs/start-launcher.md` 3).
  [`src/background/system_modules/start/application/windows.rs`](https://github.com/eythaann/Seelen-UI/blob/master/src/background/system_modules/start/application/windows.rs)
- List the Windows Settings pages from Windows' own localized search index
  (`%WINDIR%\ImmersiveControlPanel\Settings\AllSystemSettings_*.xml`), resolving its indirect strings, with the Settings
  app's resource file as the fallback (the Start launcher's Settings rows, `docs/start-launcher.md` 4.3).
  [`src/background/system_modules/system_settings/application/windows/index.rs`](https://github.com/eythaann/Seelen-UI/blob/master/src/background/system_modules/system_settings/application/windows/index.rs)
- A shortcut made of one key (Win alone) fires on that key's release, and only when no other key came between its press
  and its release (the launcher's Win key machine, `dbb_launcher::winkey`, `docs/start-launcher.md` 2).
  [`src/service/modules/hotkeys/application/windows.rs`](https://github.com/eythaann/Seelen-UI/blob/master/src/service/modules/hotkeys/application/windows.rs)

The Start launcher's Control Panel source, its pending-update signal and its refraction rules come from Microsoft's
documentation and this repo's own popup refraction; nothing new was taken from Seelen UI for them. As everywhere above,
no code was copied: the design agent studied the behaviour, and the agents that wrote the code worked from
`docs/start-launcher.md` and Microsoft's documentation only.

### ManagedShell (Cairo Shell)

[ManagedShell](https://github.com/cairoshell/ManagedShell) (Apache-2.0), the library behind Cairo Shell, was studied
for the same problem. **No code was copied.**

- Save the taskbar state at startup and restore that saved state, not a default.
  [`src/ManagedShell.AppBar/ExplorerHelper.cs`](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.AppBar/ExplorerHelper.cs)
- Hide every secondary taskbar by walking all `Shell_SecondaryTrayWnd` windows, since there is one per extra monitor.
  [`src/ManagedShell.AppBar/ExplorerHelper.cs`](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.AppBar/ExplorerHelper.cs)
- Other programs (shell replacements) can own a `Shell_TrayWnd` too; skip windows that are not explorer's.
  [`src/ManagedShell.Common/Helpers/WindowHelper.cs`](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.Common/Helpers/WindowHelper.cs)
- The undocumented accent-policy blur (`SetWindowCompositionAttribute`) as a Windows 10 glass fallback, considered in
  the glass note and later dropped, because the project is Windows 11 only.
  [`src/ManagedShell.Common/Helpers/WindowHelper.cs`](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.Common/Helpers/WindowHelper.cs)
- A contrast that shaped our design: it re-checks the taskbar on a 100 ms timer; this project reacts to events
  instead, to keep idle CPU at zero.
  [`src/ManagedShell.AppBar/ExplorerHelper.cs`](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.AppBar/ExplorerHelper.cs)
- Answering `ABM_GETTASKBARPOS` as the taskbar: the call arrives as `WM_COPYDATA` with the caller's shared copy of its
  `APPBARDATA`, which the taskbar locks with `SHLockShared(handle, source process)` and fills in (`uEdge`, `rc`). Our host
  does the same (`dbb-shell` `tray::host::taskbar_pos`), with the lock only while we are not elevated, a check of the
  memory before the write, and no `SHFreeShared` of the caller's block.
  [`src/ManagedShell.AppBar/AppBarManager.cs`](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.AppBar/AppBarManager.cs)

### AutoHotkey

[AutoHotkey](https://www.autohotkey.com/) (GPL-2.0) documents the **menu mask key** (`A_MenuMaskKey`, default `vkE8`):
when a hotkey hides a modifier press from the app in front, the script sends one unassigned key while the modifier is
down, so the modifier's release is not a lone Alt or Windows key and opens no menu or Start menu. The Alt+Tab switcher
(`dbb-shell` `switcher::hook`) does the same when it swallows the first Tab, and skips its own tagged keys in the machine.
The Start launcher (`dbb-shell` `switcher::hook`, `dbb_launcher::winkey`) sends the same key right after a Windows key
goes down, so the key's release opens no Windows Start menu.
No code was read or copied; the technique comes from the documentation
([`A_MenuMaskKey`](https://www.autohotkey.com/docs/v2/Variables.htm#MenuMaskKey)).

### EarTrumpet

[EarTrumpet](https://github.com/File-New-Project/EarTrumpet) (File-New-Project, MIT) was studied for behaviour only
(`docs/audio-items.md`). **No code was read or copied.**

- A volume flyout with one slider per app, grouped by app, with the app's icon.
- A click on the icon mutes the app; the system sounds are a row of their own.
- Switching the default device through the policy-config interface.
- The note (discussion #1543) that `IAudioPolicyConfigFactory` changed its IID in 21H2 and needs placeholder vtable
  slots, which is why per-app output devices are left out.

### Windows 11 quick settings and macOS

The output chooser that opens from the volume row instead of a permanent list, and the "App volume and device
preferences" page as the home of per-app output, are behaviours of Windows 11. The Sound menu's short output list with
kind icons, and the orange microphone-in-use indicator that shows only while an app records, are behaviours of macOS
Control Centre and the menu bar. Both are described in our own words in `docs/audio-items.md`.

### vibe

[vibe](https://github.com/thewh1teagle/vibe) (thewh1teagle), issue
[#1701](https://github.com/thewh1teagle/vibe/issues/1701): the report that the `ConsentStore` microphone keys are no
longer written on Windows 11 26200 and 26300, that capture sessions are the working source, and that a WebView2 helper
is attributed to its parent app (`dbb-win` `audio::process`, with a creation-time check against pid reuse). No code was
read or copied.

### Launcher extras: search open windows and commands

Behaviour only, described in our own words in `docs/launcher-extras.md`; no code was read or copied.

- **PowerToys Run** (Microsoft, MIT; [documentation](https://learn.microsoft.com/windows/powertoys/run)): one-character
  "activation commands" at the start of the query that switch the launcher to one source, the warning that such
  characters must not collide with paths and arithmetic, and hints of the available prefixes when the box is empty. Its
  Window Walker searches open windows by title and by the owning process's name, and closes them.
- **Flow Launcher** (MIT), Process Killer plugin: the word `kill` as the keyword for ending processes, offering one
  action for every instance of the same program, and listing again after a kill.
- **Windows' Run dialog (Win+R)**: the command-line semantics the `>` mode copies: environment variables, a quoted or
  unquoted program path, URLs and `shell:` folders, Ctrl+Shift+Enter to run as administrator, a list of past commands.
- **Task Manager**: the "Memory" figure (private working set) shown per program, and ending a program as a group.

### Dock extras: jump lists, folder stacks, Recycle Bin, hot corners

Behaviour and documentation only, described in our own words in `docs/dock-extras.md`; no code was read or copied.

- **Windows taskbar jump lists** (Microsoft's documentation, "Taskbar Extensions" and the `ICustomDestinationList`,
  `IApplicationDocumentLists` and `IApplicationDestinations` references): the section order (pinned, categories or a
  known category, tasks), pinned items not repeated, removal from the list, the "recently opened items" switch.
- **Jump list file layouts**: the public "Jump lists format" description by Joachim Metz (libyal `dtformats`,
  documentation under the GNU FDL;
  [Jump lists format](https://github.com/libyal/dtformats/blob/main/documentation/Jump%20lists%20format.asciidoc)) for
  the `DestList` stream, the custom destinations container and the AppID hash polynomial (which that document credits to
  a hexacorn.com article). Documentation only; no code read or copied.
- **macOS Dock stacks** (Apple's user guide, behaviour only): a folder on the dock that opens as a grid, newest first by
  date added, with a link to the folder and drag out; the choice between a folder icon and the newest items as the dock
  icon.
- **macOS hot corners** (behaviour only): an action per screen corner. The dwell is ours.
- Nexus Dock and Seelen UI were not needed for these designs; nothing is credited to them here.

### Documentation

Microsoft Learn (Win32, WinRT and DirectX references) and the Win2D documentation, linked throughout `docs/`. For the
audio items: Core Audio (`IMMDeviceEnumerator`, `IAudioEndpointVolume`, `IAudioSessionManager2`, `IAudioSessionEvents`,
`PKEY_AudioEndpoint_FormFactor`), `RegisterHotKey` and `SubscribeServiceChangeNotifications`. The launcher extras
(`docs/launcher-extras.md` §11) also rest on the pages for InternalGetWindowText, SetWinEventHook and
`EVENT_OBJECT_NAMECHANGE`, the Windows Integrity Mechanism Design (UIPI), DwmRegisterThumbnail, IVirtualDesktopManager,
ShellExecuteExW and SHELLEXECUTEINFOW, Application Registration (App Paths), ExpandEnvironmentStringsW, Naming Files,
Paths, and Namespaces, GetDriveTypeW, CreateToolhelp32Snapshot and Process32FirstW, ProcessIdToSessionId, OpenProcess and
the process access rights, QueryFullProcessImageNameW, GetProcessTimes, IsProcessCritical, GetProcessMemoryInfo and
PROCESS_MEMORY_COUNTERS_EX2, TerminateProcess, GetFileVersionInfoW, GetMessageExtraInfo and KEYBDINPUT, and
CreateEnvironmentBlock.

### Look measurements (macOS Liquid Glass)

The values of the glass look (edge light, darkened edge, veil, blur per appearance, lens band, shadow) were measured
from public screenshots of macOS: 9to5Mac, MacStories, MacRumors, and the Apple Human Interface Guidelines and Apple
Newsroom images. Sources, method and results are in `docs/liquid-glass-look.md`. No Apple image, icon or font is
shipped, and the screenshots are not in this repository.

### JetBrainsMono Nerd Font Mono

The UI font (top bar, dock labels, menus) is [JetBrainsMono Nerd Font Mono](https://github.com/ryanoasis/nerd-fonts)
v3.5.1 (SIL OFL 1.1): JetBrains Mono by the JetBrains Mono Project Authors, patched by the Nerd Fonts project. Bundled
in `crates/dbb-win/fonts/`; notice in `THIRD_PARTY_NOTICES.md`.