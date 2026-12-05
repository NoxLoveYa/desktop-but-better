# Windows taskbar pins and packaged-app identity

Findings from reading this PC (Windows 11 26300) read-only, and the rules built on them. Code: `crates/dbb-shell/src/actions/{taskband,pin_sync,lnk,pins}.rs`, `apps/identity.rs`.

## Where Windows keeps the pins

`[U]` = undocumented, observed.

- `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband`, `FavoritesResolve` (REG_BINARY) **[U]**: records `u32 size` + a complete shell link, one per pin, in taskbar order. Read by `taskband::parse_records` with the `.lnk` reader of `lnk.rs`.
  - Classic app (Explorer, Discord, Spotify, Steam, OpenChamber): the record is a link **to the pin's own `.lnk`** (its link-info target is `...\User Pinned\TaskBar\X.lnk`, or `...\User Pinned\ImplicitAppShortcuts\<hash>\Steam.lnk`). It has no property store. The `.lnk` has the AUMID and the real target. So the record selects the file, and the file gives AUMID, target, arguments and name.
  - Packaged app (Arc, Dia, Terminal): no file, no link-info, no property store. The ID list holds the AUMID `Package_hash!App` as UTF-16 text, found by scanning the list for a string of that shape **[U]**.
- `Favorites` (same pins as bare ID lists), `FavoritesChanges`, `FavoritesVersion`, `FavoritesRemovedChanges`: not read.
- The `TaskBar` folder alone (the old import) misses packaged pins and Steam (its link sits in `ImplicitAppShortcuts`), and its file-name order is not the taskbar order.

Pins on this PC, in Windows' order: File Explorer, Discord, Discord Canary, Arc, Dia, Spotify, Steam, OpenChamber.

## Arc and Dia

- Window: class `WinUIDesktopWin32WindowClass`, title `Arc`, visible, not cloaked, unowned, no `WS_EX_APPWINDOW`; it counts as a taskbar window. Not hosted by `ApplicationFrameHost`.
- `SHGetPropertyStoreForWindow` returns an **empty** AUMID for it, so the old code fell back to the image path `C:\Program Files\WindowsApps\TheBrowserCompany.Arc_1.135.0.285_x64__...\Arc.exe`. That path holds the package version (changes on every update), matches no pin, and has no icon (the blue placeholder).
- Fix: an empty window AUMID is none, then `GetApplicationUserModelId(process)` gives `TheBrowserCompany.Arc_ttt1ap7aakyb4!Arc` (`identity::window_aumid`; classic processes answer `APPMODEL_ERROR_NO_APPLICATION`). The window now matches its pin, the icon comes from `shell:AppsFolder\<AUMID>` (`IShellItemImageFactory`), the name from the same apps-folder item (`names::apps_folder_name`, now also fed with this AUMID).
- Title: `GetWindowText` returns the constant `Arc` at rest; the title is also re-read when the window is activated, because a WinUI/Chromium window may not send `EVENT_OBJECT_NAMECHANGE` that we get. Not verified with tab changes (no input was allowed).
- Dia was not running; it is handled like Arc by AUMID (pin `TheBrowserCompany.Dia_ttt1ap7aakyb4!Dia`).

## Sync rules (every start, before the settings load)

State in `settings.json`: `dock.windows_pins` (keys the last sync put in) and `dock.unpinned` (Windows pins the user removed from the dock). Key: `aumid:<lower>` else `path:<lower>`.

- A Windows pin the dock lacks is added, unless it is in `unpinned`.
- A synced pin Windows no longer has is removed; pins the user added in the dock stay.
- A synced pin gone from the dock was removed by the user: it goes to `unpinned` and stays out while Windows still pins it. When Windows drops it, the key leaves `unpinned`; pinned again in Windows it comes back.
- A pin the dock already has and Windows lists becomes synced.
- Order: first sync (`windows_pins` empty) = Windows' order, dock-only pins after. Later: the dock's order is kept; a new pin goes to its Windows position while the dock still has the synced pins in Windows' order, else at the end.
- Same app = same AUMID, same path, or a shared dock identity (Explorer by AUMID and by `explorer.exe`).
- If the taskbar pins cannot be read, `dock.pinned` is left alone. `dock.pins_imported` is set (kept for old files).

## Direction (owner decision, 2026-12-05)

One-way: the dock follows the Windows taskbar pins on every start; pins, unpins and reorders made in the dock stay in
dbb and are not written back. Reasons: Windows has no API for another app to pin, unpin or reorder taskbar pins (the
"Pin to taskbar" verb is gone, `TaskbarManager` only pins the calling packaged app, other apps need a Limited Access
Feature token); the only route is writing the undocumented `Taskband` value while explorer is stopped, which needs an
explorer restart and risks losing the user's pins. Pins the dock adopted from Windows follow Windows (an unpin in
Windows removes them from the dock).
