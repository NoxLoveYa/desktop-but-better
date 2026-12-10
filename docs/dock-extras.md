# Dock extras: jump lists, folder stacks, Recycle Bin, hot corners

Design spec, 2026-12-10. Owner's brief: all four features, "Do it". Owner's PC: desktop, two monitors, gamer, Windows 11
build 26300.

Markers: **[V]** verified in Microsoft's documentation, **[U]** unverified behaviour that a package must check (and
record in this doc when it does), **[M]** measured.

Clean room: the behaviour of other products (Windows taskbar, macOS Dock, Nexus Dock, Seelen UI) is described here in our
own words. The undocumented file layouts in §3.3 come from public format descriptions (documentation, not code; see
§11). Agents that write code work from this doc and Microsoft's documentation only.

---

## 0. Recommendation

| Feature | Recommendation in one line |
|---|---|
| Jump lists | The dock icon menu gets the app's **Pinned**, **Recent** (or **Frequent**, or the app's own categories) and **Tasks** above its current rows. Recent and Frequent through the documented `IApplicationDocumentLists`; pinned items and category names from a read-only parse of the two undocumented files [U], each with a format check that falls back to "section absent". Read on a worker when the menu is asked for, a 150 ms budget, a cache keyed by the files' write times. **Remove from list: in** (documented `IApplicationDestinations::RemoveDestination`). **Pin or unpin an item: out** (no documented write; a bad write would damage the user's jump lists). **Tasks: in.** |
| Folder stacks | A dock item for a folder, **Downloads** by default. The dock shows the **folder's own shell icon**, not the newest file (no watch at rest). A click opens a glass popover: a **grid** of the newest 20 items, newest first by **date added** (creation time), real thumbnails, "Open in Explorer". Drag a file out (OLE drag source), click to open, right-click for a **small glass menu of ours** (the real shell menu only on Shift + right-click). The folder is watched only while the popover is open. |
| Recycle Bin | The last dock item, after a divider shared with the stacks. Its icon is the **shell's own empty or full bin icon**, both read once and cached as two keys, so a change of state only swaps which one is drawn (the launcher's freeze cannot happen). State from `SHQueryRecycleBinW` on a worker, woken by `SHChangeNotifyRegister` on the bin. Click opens the bin; files dropped on it go to the bin through `IFileOperation`; right-click: Open, Empty Recycle Bin (Windows' own confirmation). **On every dock** when there are several. |
| Hot corners | One tiny topmost layered window (1 device pixel, window alpha 1) per **true corner** that has an action, with `TrackMouseEvent(TME_HOVER)` as the dwell: **no hook, no timer, no message** while the cursor is elsewhere. Dwell **300 ms**. A corner fires once per visit and never with a mouse button held. A press on a corner pixel is handed to our top bar or dock when one of them has input there. No corner windows on a monitor where a fullscreen app runs. All corners **off** by default. |

Shared parts (§2): the dock gets a **trailing group** (stacks, then the bin) after a divider; the UI thread becomes an
**OLE thread** (`OleInitialize`) so the dock can be a drop target and the stack popover a drag source; three small
on-demand workers; one new message block.

---

## 1. Requirements and constraints

From the brief:

- R1 Jump lists in the dock icon menu: Pinned, Recent, Frequent, custom categories, Tasks, as the Windows taskbar shows
  them. Open on click, remove from the list; pin or unpin decided here (out, §3.5).
- R2 Folder stacks: Downloads by default, any folder by menu; glass popover with newest files, real thumbnails,
  "Open in Explorer"; drag out, open, right-click; event-driven updates.
- R3 Recycle Bin at the end of the dock; empty/full icon kept current; click opens, drop deletes to the bin,
  right-click Open and Empty; every dock.
- R4 Hot corners: dwell then action; actions none, launcher, Task View, show desktop, lock, screensaver, Action Center,
  our switcher; no permanent global mouse hook; no stolen clicks on the top bar's corner items; only true corners; off
  over fullscreen games; all off by default.
- R5 For each: settings keys and defaults (§7 of `shell-design.md`, release defaults §7.3), idle cost, failure
  handling, work packages with tests and owner hand checks.

From the project (`AGENTS.md`, `shell-design.md`):

- C1 Event-driven, no polling, near-zero idle CPU, small memory. Every worker parks; nothing wakes while idle.
- C2 Nothing on the UI thread waits on another process or on disk; shell calls go to workers (`shell-design.md` 6.3).
- C3 Window procedures never touch app state: they post to the app window (`msgs`).
- C4 `SendInput` only as a direct response to the user's click on our button (`shell-design.md` 6.4). A dwell is not a
  click: see decision D3.
- C5 A user's file paths are never logged (counts only), as `start-launcher.md` §5.
- C6 Code size: files ≤ 500 non-blank lines, functions ≤ 80; tests in sibling files; `tools\style\check.ps1`.
- C7 Desktop tests only when a brief asks, only on the secondary monitor, no input, no activation.
- C8 `crates/dbb-shell/src/bin/` must **not** exist: Cargo treats `src/bin/*.rs` as extra binaries. The bin's module is
  `recycle/`.

---

## 2. Shared parts

### 2.1 Dock slots: the trailing group

Order of the dock (left to right):

```
[Start] | pinned apps | (divider) running apps | (divider) stack 1 … stack n, Recycle Bin
```

- The trailing group is the stacks of `dock.stacks` in order, then the bin when `dock.recycle_bin`. It is preceded by a
  divider when anything comes before it. An empty group has no divider.
- Keys: `dbb:stack:<i>` (index into `dock.stacks`) and `dbb:bin`, like `items::START_KEY`: no app identity has this
  form. These items are never pinned, never running, never part of `pin_slots` or reorder (the trailing group comes after
  every pin, so `items::lead` and `reorder_pins` are untouched).
- `Item` gets a kind instead of the lone `start: bool`: `enum Special { None, Start, Stack(usize), Bin }`, with
  `Item::start()` kept and `item.start` read through `item.is_start()`. Click routing grows from `start_action` to
  `special_action(button) -> Option<SpecialAction>` (`OpenStart`, `PowerMenu`, `OpenStack(i)`, `StackMenu(i)`,
  `OpenBin`, `BinMenu`).
- No indicator under a stack or the bin. Label: the folder's display name (`SIGDN_NORMALDISPLAY`, read with the stack's
  data) and the bin's shell name (`places::read`'s `recycle-bin` name, or "Recycle Bin").
- Icons: a stack draws its folder through the shared icon cache (`Target` with the folder path: the shell gives the
  folder's own icon, the Downloads arrow for Downloads). The bin draws one of two resource keys (§5.2).

### 2.2 OLE on the UI thread

`RegisterDragDrop` and `DoDragDrop` need an OLE-initialised STA thread [V]. The UI thread is already single-threaded
(`CompHost::new` calls `RoInitialize(RO_INIT_SINGLETHREADED)`). The app calls `OleInitialize(None)` once after
`CompHost::new` and `OleUninitialize` at exit [U: `OleInitialize` after `RoInitialize(SINGLETHREADED)` returns `S_FALSE`
or `S_OK` and works; if it fails, log once, and the drop target and drag-out are off for the run, everything else works].

`dbb_win::ole` (new):

```rust
/// What the dock answers while a drag passes over it. Read in the drop target's callbacks (UI thread, inside the
/// drag's message loop), so it is a snapshot the dock writes at each layout, never the app state.
pub struct DropZones { pub zones: Vec<(Rect, ZoneKind)> }   // screen pixels
pub enum ZoneKind { Bin, Reveal /* trigger window: reveal only */ }

/// One drop target per window. `on_event` posts; it never touches app state.
pub fn register_drop(hwnd: HWND, zones: Rc<RefCell<DropZones>>, notify: Notify) -> Result<DropReg, String>;
// DropReg: Drop = RevokeDragDrop.

pub enum DropEvent { Enter, Over { x: i32, y: i32, kind: Option<ZoneKind> }, Leave, Drop { kind: ZoneKind, paths: Vec<PathBuf> } }

/// Starts a shell drag of `paths` (files of one folder) with the shell's own drag image. Blocks in OLE's loop until the
/// drop; call it from a posted message's handler with no `RefCell` of the app borrowed.
pub fn drag_paths(owner: HWND, paths: &[PathBuf]) -> Result<DropEffect, String>;
```

- **Drop target** (`#[implement(IDropTarget)]`): `DragEnter` checks the data object once for file-system items
  (`CF_HDROP`, else `SHCreateShellItemArrayFromDataObject` and every item has `SFGAO_FILESYSTEM`); `DragOver` looks the
  point up in `DropZones` and answers `DROPEFFECT_MOVE` over `Bin` with files **when the source allows a move**,
  `DROPEFFECT_NONE` elsewhere and for a copy-only or link-only source (`DropEffect::fit` has no Move-to-Copy fallback, the
  same rule as `drop_kind`, so the cursor never promises a copy that would be a deletion); it posts
  `Over` only when the zone under the point changed. `Drop` copies the paths out (`DragQueryFileW` or the item array,
  `SIGDN_FILESYSPATH`) and posts them **only when the source allows a move** (`drop_kind`: a copy-only or link-only
  source gets no drop, because it keeps its files and we would recycle them); paths inside a `$Recycle.Bin` folder are
  refused by the delete (`is_in_bin`). It then answers `*pdwEffect = DROPEFFECT_NONE`, so the source never deletes anything
  itself: the deletion is ours and goes to the bin [U: Explorer as the source treats `DROPEFFECT_NONE` after a drop as
  "nothing to clean up"]. Virtual items (a browser's download shelf, `CFSTR_FILEDESCRIPTOR` without paths) are refused.
- **Drag source**: the data object comes from the shell (`SHCreateDataObject` over the parent folder's ID list and the
  children's, or `IShellItemArray::BindToHandler(BHID_DataObject)`); `SHDoDragDrop(owner, data, None, COPY | MOVE |
  LINK)` [V] supplies the default drop source and the drag image.
- Where the dock registers: the dock's **input window** and the auto-hiding dock's **trigger window**. During an OLE drag
  the source holds the mouse capture, so the trigger hears no `WM_MOUSEMOVE`; its drop target's `DragEnter` posts
  `Enter` and the app reveals the dock as for a cursor entry (zone `Reveal`, effect `NONE`). `DragLeave` and the end of
  the drag post `Leave`, so the autohide machine lets go as for a cursor leave.

### 2.3 Workers

| Worker | Apartment | Starts | Parks | Ends |
|---|---|---|---|---|
| `dbb-jump` (jump lists) | STA | first dock icon menu with `dock.jump_lists`, and again by the next one after an idle exit | on its channel | after 30 s without a job (`idle_inbox::IDLE`), or with the app; its cache and log set stay with the UI side |
| `dbb-stack` (folder listing) | none (file APIs only) | first stack popover, and again by the next one after an idle exit | on its channel | after 30 s without a request, or with the app |
| stack thumbnails | STA, an `IconCache` of the popover's own (`apps::icons::IconCache::new`) | popover open | — | dropped with the popover (the cache's worker ends) |
| `dbb-recycle` (bin state, delete, empty) | STA | dock start with `dock.recycle_bin` | on its channel | with the app or when the setting goes off |
| `dbb-recycle-ops` (delete only, bin off) | STA | first delete with `dock.recycle_bin` off | on its channel | with the app |
| hot corner actions | the existing actions executor (`actions::exec`, STA, `COINIT_DISABLE_OLE1DDE`) | per action | — | — |

A parked thread costs no CPU; its stack is reserved, not committed.

### 2.4 Messages and timers (proposed; the scaffold package fixes them with the `msgs` uniqueness test)

| Id | Name | From | Meaning |
|---|---|---|---|
| `WM_APP + 0x84` | `WM_APP_JUMP` | `dbb-jump` | a jump list answer is waiting (ticket in `wParam`) |
| `WM_APP + 0x85` | `WM_APP_STACK` | `dbb-stack` | a folder listing is waiting |
| `WM_APP + 0x86` | `WM_APP_BIN_NOTIFY` | the shell (`SHChangeNotifyRegister`) | something changed in the bin |
| `WM_APP + 0x87` | `WM_APP_BIN` | `dbb-recycle` | new bin state, or an operation ended |
| `WM_APP + 0x88` | `WM_APP_CORNER` | corner window procedure | enter, dwell done, leave, button (§6.3) |
| `WM_APP + 0x89` | `WM_APP_DROP` | drop target | `DropEvent` (payload in a thread-local queue, as `popup` does) |
| `WM_APP + 0x8A` | `WM_APP_DRAG_OUT` | stack popover's `closed` | start `ole::drag_paths` on the next turn |
| `WM_APP + 0x8B` | `WM_APP_BIN_KEY` | a thread-pool wait on the bin's `DefaultIcon` key | Explorer rewrote the key (§5.3) |
| timer 18 | `TIMER_JUMP_BUDGET` (15 is the display's revert timer) | | the menu stops waiting for the jump list |
| timer 16 | `TIMER_STACK_SETTLE` | | 200 ms quiet after a folder change, then one re-list |
| timer 17 | `TIMER_BIN_SETTLE` | | 300 ms quiet after a bin notification, then one query |

The block `0x84..=0x8F` is new and reserved for these features. The stack popover's directory watch handle joins the
UI's wait set (the pattern of the settings watch, `shell-design.md` 7.1) only while the popover is open.

---

## 3. Jump lists in the dock icon menu

### 3.1 What Windows shows (behaviour, our words)

The taskbar's jump list of an app has, top to bottom: **Pinned** items; then either the app's **own categories** (a
browser's "Most visited", "Recently closed") or one known category, **Recent** or **Frequent**; then **Tasks** (actions
such as "New window", "New private window"); then the app rows (the app, pin/unpin, close). Items that are pinned are not
repeated in Recent or Frequent. An item can be removed from the list ("Remove from this list") and pinned or unpinned
with a pushpin. When "Show recently opened items in Start, Jump Lists, and File Explorer" is off, Recent and Frequent are
empty; pinned items and tasks stay [U: Windows 11 26300 keeps pinned items then].

### 3.2 The app's AppID

The jump list belongs to an **AppUserModelID** (AppID). Candidates, in order; the first that has a jump list file wins
(§3.3: the file name is a hash of the AppID, so "has a file" costs two `GetFileAttributesExW`):

1. **Explicit AUMID**: `Pin.aumid`; for a running app the window's `PKEY_AppUserModel_ID` (`SHGetPropertyStoreForWindow`,
   already read by `apps::identity`) [V]; for a shortcut pin, the `.lnk`'s `PKEY_AppUserModel_ID` (`actions::lnk`).
2. **Implicit AppID of an unpackaged exe**: the exe path with the longest matching known-folder prefix replaced by the
   folder's GUID in braces, e.g. `{6D809377-6AF0-444B-8957-A3773F02200E}\Notepad++\notepad++.exe` (Program Files, 64
   bit) [U: the set of folders and the case rule; this is the form the Apps folder shows as parsing name for such apps].
   Pure: `implicit_app_id(exe: &str, folders: &[(GUID, String)]) -> Option<String>`, the folder list read once
   (`SHGetKnownFolderPath` for ProgramFilesX64, ProgramFilesX86, ProgramFilesCommonX64, ProgramFilesCommonX86, System,
   SystemX86, Windows, UserProgramFiles, LocalAppData, RoamingAppData).
3. **The Apps folder's parsing name** for the exe, when the launcher's catalog (`dbb_win::apps_folder`) has an entry
   whose target is this exe (no new read: the catalog is already held when the launcher is on).
4. The raw exe path (some apps set nothing and Windows uses the path) [U].

Explorer (`AppId::explorer()`): AppID `Microsoft.Windows.Explorer` [U]; its pinned items are Quick access and are shown
as Pinned like any other.

### 3.3 Sources: documented and not

| Part | Source | Status |
|---|---|---|
| Recent, Frequent | `IApplicationDocumentLists` (`CLSID_ApplicationDocumentLists`): `SetAppID(appid)`, `GetList(ADLT_RECENT \| ADLT_FREQUENT, n, IID_IObjectArray)` → `IShellItem` or `IShellLinkW` objects [V]. Pinned items are returned too [V: "the item will still be returned"] | documented |
| Remove an item | `IApplicationDestinations`: `SetAppID`, `RemoveDestination(item)` [V] | documented |
| Pinned items | the `DestList` stream of `%APPDATA%\Microsoft\Windows\Recent\AutomaticDestinations\<hash>.automaticDestinations-ms` (an OLE compound file; one stream per item, named by the entry number in hex, each a shell link) | **[U] undocumented** |
| Custom categories, which known category, Tasks | `...\CustomDestinations\<hash>.customDestinations-ms` | **[U] undocumented container**; the links inside are standard shell links ([MS-SHLLINK]) |
| File name `<hash>` | a CRC-64 of the AppID, as 16 hex digits: polynomial `0x92C64265D32139A4`, reflected (the table shifts right), start value all ones, no final xor, over the upper-cased AppID as UTF-16 LE with no NUL. Checked on the owner's PC (JL1): `Microsoft.Windows.Explorer` gives `f01b4d95cf55d32a` | undocumented, checked on this PC |

The layouts, as public format descriptions give them (our words; every field read with a bounds check):

- **`DestList` header** (32 bytes): format version (u32: 1 on Windows 7, 3 or 4 on Windows 10 and later, 6 on Windows 11
  build 26300, where the layout is the same as 3 and 4; the parser accepts 1, 3, 4 and 6 and refuses any other), entry
  count, pinned count. **Entry** (version ≥ 2): at offset 88 the entry number (u32, the stream name in hex), at 100 a FILETIME,
  at 108 the pin state (i32: −1 not pinned, 0 or more the pin order), at 128 the path length in UTF-16 units and from 130
  the path; then 4 bytes of padding. Version 1: the same up to 108, path length at 112, path from 114, no padding.
- **Custom destinations**: header (version u32 = 2, category count u32, a reserved u32); each category starts with a
  type u32: 0 = custom (u16 name length, UTF-16 name, u32 entry count, entries), 1 = known (u32 id: 1 Frequent,
  2 Recent; `0xFFFFFFFF` means none, which Windows writes for an app that picked no known category: that category lists
  nothing and the app is treated as having none), 2 = tasks (u32 entry count, entries); every category ends with the footer u32 `0xBABFFBAB`. An entry is a
  16-byte class id then the object's data; `CLSID_ShellLink` (`00021401-0000-0000-C000-000000000046`) entries are loaded
  with `IPersistStream::Load` (what `actions::jumplist::read` does today); any other class ends the parse of that
  category.

**Recommendation.** Use the documented API for Recent, Frequent and removal. Parse the two files **read-only** for what no
API gives (pinned flags, category names, tasks), behind strict checks:

- `DestList`: an unknown version, a count that does not fit the stream, or an entry that runs past the end → no Pinned
  section for that app (logged once per AppID, no path). Pinned items are the entries with pin state ≥ 0, sorted by it;
  each item's link is the stream named by its entry number.
- Custom file: a wrong version, a missing footer, or a count past the end → stop at the last whole category; with none
  whole, the old behaviour of `actions::jumplist::read` (links found by class id, all in one "Tasks" section, no names).
- Never write either file. Never call the undocumented `IAutomaticDestinationList`.

The compound file is read as bytes first (`std::fs` with full sharing, cap 4 MiB) and opened in memory
(`CreateILockBytesOnHGlobal` + `StgOpenStorageOnILockBytes`, `STGM_READ | STGM_SHARE_EXCLUSIVE`) [V for the calls; U
that explorer's open handle allows our read]: explorer is never blocked by a handle of ours.

### 3.4 Sections and the menu

```rust
pub struct JumpList { pub sections: Vec<Section> }
pub struct Section { pub kind: SectionKind, pub title: String, pub items: Vec<JumpItem> }
pub enum SectionKind { Pinned, Known(Known), Custom, Tasks }
pub enum Known { Recent, Frequent }
pub struct JumpItem {
    pub label: String,          // SIGDN_NORMALDISPLAY, or the link's System.Title (indirect strings resolved)
    pub ext: Option<String>,    // for the type icon (IconKey::for_type): never opens the file
    pub open: OpenSpec,         // what a pick does (§3.6)
    pub removable: bool,        // Recent, Frequent: yes; Pinned, Custom, Tasks: no
    pub pinned: bool,
}
```

The model (pure, `dock/jump/sections.rs`):

1. **Pinned** (title "Pinned") if any.
2. Then: the custom file's categories in its order (titles as stored, indirect strings through `SHLoadIndirectString`);
   for a known category the documented list of that kind ("Recent" or "Frequent"). No custom file, or one without a
   category: **Recent**.
3. **Tasks** (title "Tasks").
4. Recent, Frequent and custom items that are pinned are dropped (compared by parsing name, case-insensitive).
5. The task that `actions::jumplist::pick_new_window` would choose is dropped: the menu's own "New window" row already
   runs it.
6. Recent and Frequent are empty when `dbb_win::recent::tracking_on()` is false (the existing privacy gate).
7. Each section is cut to `dock.jump_list_items` rows (default 8); the whole jump part to 3 × that. Empty sections are
   left out.

The dock icon menu becomes (top to bottom, the menu opens above the icon): jump sections (each with a header row), then
the current groups unchanged (window rows, app rows, close rows). Section headers are `Row::header`. Rows show a **type
icon** (§3.7) and the label clipped to `MAX_TITLE_CHARS`; pinned rows carry a small pin glyph at the right.

### 3.5 Pin and unpin, remove

- **Pin or unpin: out.** The only ways are the undocumented `IAutomaticDestinationList` or writing the `DestList`
  stream; a wrong write damages the list the taskbar and Start also use. Pinned items are **shown**, read-only.
- **Remove from this list: in.** Right-click on a removable row opens a small second level (the menu's cascade):
  "Open", "Show in folder", "Remove from this list". Delete on a selected removable row removes it at once. Removal runs
  on `dbb-jump`: `IApplicationDestinations::SetAppID` + `RemoveDestination(item)` with the item object re-read from
  `GetList` and matched by parsing name [U: an item object from a new `GetList` call is accepted]. The row disappears at
  once (optimistic); the cache entry is dropped. A failure is a `warn` (no path) and the row comes back on the next open.
- Pinned rows get "Open" and "Show in folder" only. Task rows have no second level.

### 3.6 Opening an item

| Item | How |
|---|---|
| Task link with an AUMID and no target | `IApplicationActivationManager::ActivateApplication(aumid, args)` (as `actions::jumplist::run`) |
| Task link with a target | `ShellExecuteExW` of the target with its arguments and working directory (as today) |
| Document (shell item or link to a file) | Open **with the app that owns the list**: `SHAssocEnumHandlers(ext, ASSOC_FILTER_RECOMMENDED)` → the handler whose `IAssocHandler::GetName` is the app's exe → `IAssocHandler::Invoke(data object of the item)` [V for the calls; U the name match]. No match: `ShellExecuteExW` with `SEE_MASK_INVOKEIDLIST` and the item's ID list (the default handler) |
| Folder | `ShellExecuteExW` on the ID list (Explorer opens it) |

All on the actions executor (never the UI thread); the pick closes the menu first. A gone file: Windows' own message
(no `SEE_MASK_FLAG_NO_UI` here, the user asked for that file). The path is never logged.

### 3.7 Row icons

`menu::Row` gets `with_image(IconKey)`: the menu asks the shared icon cache for `IconKey::for_type(ext, px)` (exists: a
type key never opens a file) and draws the placeholder glyph `Glyph::Document` (or `Folder`) until it arrives. Icons that
arrive after the menu opened redraw it (the app already tells popups on `WM_APP_ICONS`). No thumbnails in menus.

### 3.8 Timing: worker, budget, cache

- `dock::menus::request` (right-click on an app icon) sends `JumpRequest { ticket, ids: Vec<String> }` to `dbb-jump` at
  once, in parallel with the Start gate. `Pending::DockIcon` carries the ticket.
- `menus::build` for a dock icon: answer ready → menu with jump sections. Not ready → the request waits (`jump::Wait`,
  pure: ticket and deadline) and `TIMER_JUMP_BUDGET` is armed for the rest of **150 ms** from the right-click. The menu
  opens on `WM_APP_JUMP` of that ticket or at the timer, whichever first; at the timer it opens without jump sections
  (log `debug`). An answer that comes later fills the cache only.
- Cache in `dbb-jump`: per AppID the last `JumpList` with the write times of both files; a request whose files have the
  same write times answers from the cache (two `GetFileAttributesExW`, well under 1 ms). At most 32 AppIDs, least
  recently used goes first. A removal or a changed write time drops the entry. No watch on the folders. The cache (and
  the set of AppIDs whose failure is already logged) is held on the UI side in an `Arc<Mutex<…>>` and handed to each
  `dbb-jump` thread, so it outlives the thread's idle exit (§2.3): the first right click after a quiet spell still hits
  it and stays inside the 150 ms budget.
- Cost of a cold read [U, measure in JL1]: one `GetList` per known category, one compound file of at most a few hundred
  KB, one custom file of at most 1 MiB.

### 3.9 Failure handling

| Failure | Result |
|---|---|
| No AppID candidate has a file | No jump sections; the menu is as today |
| `CoCreateInstance(ApplicationDocumentLists)` or `GetList` fails | No Recent/Frequent; Pinned and Tasks still come from the files |
| Unknown `DestList` version, bad counts | No Pinned section (logged once per AppID) |
| Bad custom container | Whole categories up to the fault; else the class-id scan into one "Tasks" section |
| Worker hangs past the budget (a network document) | Menu opens without the sections; the worker's answer fills the cache later |
| `dock.jump_lists` off | Worker never started; nothing read |

### 3.10 Idle cost

None. No watch, no timer. The worker starts with the right click, parks on its channel and ends after 30 s without a job;
the next right click starts a thread again on the same cache. Memory at rest: the cache, a few KB per app, and no thread.

---

## 4. Folder stacks

### 4.1 Behaviour (macOS stacks in our words, and what we keep)

macOS shows a folder at the right of the Dock; its icon is either the folder or the newest items piled up; a click opens
the contents as a fan, a grid or a list, sorted by date added by default, with a link to open the folder; items can be
dragged out. We keep: grid, newest first by date added, the "Open in Explorer" link, drag out. We leave out in v1: fan and
list views, the bouncing on a new download (it needs a watch at rest), the "pile" icon.

### 4.2 The dock item

- `dock.stacks`: an array; default one stack, Downloads. Each entry is `{ "known"?: "downloads" | "documents" |
  "desktop" | "pictures" | "music" | "videos" | "home", "path"?: string, "sort"?: "added" | "modified" | "name",
  "name"?: string }`; `known` wins over `path`; an entry with neither is dropped on read. A known folder is resolved with
  `SHGetKnownFolderPath` at each popover open (a moved Downloads folder is followed).
- **Icon: the folder's own shell icon** (recommended over the newest file). The newest-file icon would change on every
  download: a watch at rest, a thumbnail read and a dock redraw for each file, for little gain. The folder icon is
  constant and recognisable (Downloads has its arrow). Decision D5.
- Added by the empty-dock menu "Add folder to dock…" (`IFileOpenDialog` with `FOS_PICKFOLDERS`, on the actions
  executor; a folder equal to a known folder is stored as `known`). Removed by the stack's menu "Remove from dock".
  Dropping a folder onto the dock does not add a stack in v1.
- Left click: opens the popover; a click on the icon of an open popover closes it and the click is dropped (the window
  list's rule). Right click: glass menu "Open <name>", "Sort by" (Date added, Date modified, Name; checked), "Remove from
  dock".
- An open popover holds an auto-hiding dock up, as a menu does.

### 4.3 The popover (`popover/stack/`, a `popup::Content`)

```
┌──────────────────────────────────────────┐
│ Downloads                                │   header: folder name, semibold
│ [img] [img] [img] [img] [img]            │
│ name  name  name  name  name             │   grid: thumbnail 64 px (logical), 2 lines of name
│ [img] [img] [img] …                      │
│ Open in Explorer              12 more    │   footer: link; "N more" when cut
└──────────────────────────────────────────┘
```

- Anchored above the stack icon (`popup::Anchor::Above`), glass and refraction as other popovers.
- **Grid**, recommended over list and fan: thumbnails are the point; a fan only reads well up to about ten items and is a
  bespoke curved layout; a list hides thumbnails. Columns `min(5, n)`, rows `ceil(n / 5)`, at most `dock.stack_items`
  (default 20, so 5 × 4). No scrolling in v1: the rest is behind "Open in Explorer".
- Cell: 88 × 104 logical px, thumbnail 64 px, name in two lines with an ellipsis.
- Items: newest first by the stack's `sort`: `added` = creation time (a download is created when it starts; a move on
  the same volume keeps it), `modified` = last write time, `name` = case-insensitive name. Ties by name. Folders inside
  are listed like files (a click opens them in Explorer).
- Left out: hidden or system files, `desktop.ini`, and partial downloads (`.crdownload`, `.part`, `.partial`,
  `.download`, `.opdownload`) [U: list complete for Chrome, Edge, Firefox, Opera].
- Empty folder: "No items" and the footer. Folder missing or denied: "Folder not available" and no link.
- Pointer: hover highlights a cell; click opens the item (`ShellExecuteExW` on the actions executor, default verb,
  Windows' own UI for errors) and closes the popover; a press then a move past `SM_CXDRAG`/`SM_CYDRAG` starts a drag (§4.5).
- Keyboard: arrows move the selection, Enter opens, Delete moves the selected item to the bin (§5.4), Shift+F10 or the
  menu key opens the item menu, Esc closes.
- Right click on an item: **our glass menu**: Open, Open with… (`SHOpenWithDialog`, [V]), Show in Explorer
  (`SHOpenFolderAndSelectItems`, [V]), Copy (puts the shell data object on the clipboard, `OleSetClipboard`), Move to
  Recycle Bin. **Shift + right click**: the real shell context menu (§4.6).

### 4.4 Listing and thumbnails

- `dbb_win::folder_list::newest(dir, n, sort, cancel) -> Result<Vec<Entry>, ListError>`: one
  `FindFirstFileExW(FindExInfoBasic, FIND_FIRST_EX_LARGE_FETCH)` pass keeping the best `n` in a bounded heap (a Downloads
  folder of 5,000 files costs one directory read, no file is opened). `Entry { name, path, created, modified, attrs,
  is_dir }`. On `dbb-stack`, posted with `WM_APP_STACK`; the popover opens at once with the last list it had for this
  stack (kept in memory while the app runs, names only) or with an empty grid, and swaps in the new list.
- Thumbnails: the popover's own `IconCache` (own worker, dropped at close). Each cell first draws the type icon from the
  **shared** cache (`IconKey::for_type`, instant once seen), then the thumbnail when it comes:
  `IShellItemImageFactory::GetImage(px, SIIGBF_THUMBNAILONLY)`, falling back to the icon (`SIIGBF_ICONONLY`). Cloud
  placeholders (`FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`, `RECALL_ON_OPEN`, `OFFLINE`) ask with `SIIGBF_INCACHEONLY` so a
  thumbnail never downloads the file [U]. New key kind `IconKey::thumb(path, px, modified)` (the write time is part of
  the key, so a changed file gets a new thumbnail).
- Memory: 20 thumbnails of 64 px at 150 % (96 px) ≈ 0.7 MB, freed at close.

### 4.5 Drag out

On the drag threshold the content closes the popover (`CloseReason::Content`, no hand-over) and its `closed` posts
`WM_APP_DRAG_OUT` with the item's path; the app's handler calls `ole::drag_paths(dock input window, &[path])`, the
button still held [U: OLE's loop sees the button up when the user let go in between, and ends at once with no drop:
harmless]. One item per drag in v1. A drop onto our own bin works (same thread, same drop target).

### 4.6 The shell context menu (Shift + right click only)

`IShellItem::BindToHandler(BHID_SFUIObject, IContextMenu)`, `QueryContextMenu` into an `HMENU` (`CMF_NORMAL |
CMF_EXTENDEDVERBS`), `TrackPopupMenuEx` on a hidden owner window of the UI thread, `InvokeCommand`. It is a Win32 menu,
not glass, and it loads third-party shell extensions **into dbb-shell**: a faulty extension can crash the UI (the guard
restarts it, the taskbar stays restorable). That is why it is behind Shift and not the default (decision D6).

### 4.7 Updates

- The dock item needs no watch (folder icon).
- While the popover is open: `FindFirstChangeNotificationW(dir, FALSE, FILE_NOTIFY_CHANGE_FILE_NAME |
  FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE)` [V], its handle in the UI's wait set; a signal arms
  `TIMER_STACK_SETTLE` (200 ms, restarted by later signals; a download writes many times, but never later than 1 s
  after the first change not yet listed, `dock/stack/settle.rs`) and calls
  `FindNextChangeNotification`; the timer sends one re-list to `dbb-stack`. Closed at popover close.
  `ReadDirectoryChangesW` is not needed: we re-list anyway, and the plain notification needs no buffer or overlapped I/O.

### 4.8 Failure handling

| Failure | Result |
|---|---|
| Known folder cannot be resolved, folder gone, access denied | "Folder not available"; the dock item stays (a drive may come back) |
| Listing slower than 150 ms | The popover shows the last list (or empty) and fills in |
| Thumbnail fails | The type icon stays |
| Watch handle fails | No live update while open (logged once); the next open lists again |
| Drag start fails (`OleInitialize` failed) | Drag disabled; click and menu still work |

### 4.9 Idle cost

Popover closed: nothing (no watch, no timer; `dbb-stack` parked, and ended after 30 s without a request, started again by
the next click; the thumbnail cache dropped). The last listing of each folder is kept on the UI side (§4.4), so the
popover still opens with it after the thread ended. Open: one wait handle, one listing per change burst, thumbnails once.

---

## 5. Recycle Bin on the dock

### 5.1 Placement

Last item of the trailing group (§2.1). With `dock.monitor = all` every dock has it (recommended: the same dock on each
monitor, the same muscle memory; one shared state, drawn by each dock). Decision D7.

### 5.2 Icon without the freeze

The launcher's places icon froze because the shared cache keys the bin's icon by its identity: the first read (empty or
full) stays. Here the two states are **two keys** read once each:

- `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\CLSID\{645FF040-5081-101B-9F08-00AA002F954E}\DefaultIcon`,
  values `empty` and `full` (`"path,index"`), else the same under `HKCR\CLSID\{645FF040-…}\DefaultIcon` [U: the location
  Windows 11 reads, and that icon themes write there]. Fallback: `%SystemRoot%\System32\imageres.dll,-55` (empty) and
  `,-54` (full) [U: indices on 26300].
- New key kind `IconKey::resource(path, index, px)`: the worker extracts with `SHDefExtractIconW(path, index, 0, &icon,
  None, px)` [V] and converts like any icon. Last fallback: new vector glyphs `Glyph::Bin` and `Glyph::BinFull`.
- The dock draws `full` when `count > 0`, else `empty`; a change of state is only a redraw of that slot.

### 5.3 State and updates

- `dbb_win::recycle_bin::query() -> Result<BinState, String>`: `SHQueryRecycleBinW(None, &mut SHQUERYRBINFO)` [V] for
  all drives; `BinState { items: i64, bytes: i64 }`. On `dbb-recycle` (it walks every drive's bin and can take tens of
  ms with many items [U]).
- Wake-ups: `SHChangeNotifyRegister(app_hwnd, SHCNRF_ShellLevel | SHCNRF_InterruptLevel | SHCNRF_NewDelivery,
  SHCNE_CREATE | SHCNE_DELETE | SHCNE_MKDIR | SHCNE_RMDIR | SHCNE_UPDATEDIR | SHCNE_UPDATEITEM | SHCNE_RENAMEITEM |
  SHCNE_RENAMEFOLDER, WM_APP_BIN_NOTIFY, 1, &[SHChangeNotifyEntry { pidl: the bin's ID list
  (SHGetKnownFolderIDList(FOLDERID_RecycleBinFolder)), fRecursive: TRUE }])` [V for the call]. The handler takes the
  event with `SHChangeNotification_Lock` / `_Unlock` [V] and only arms `TIMER_BIN_SETTLE` (300 ms); the timer asks for one
  query. Whatever the event, the query is the truth. [U: which events a delete from Explorer, from another app's
  `IFileOperation`, and an empty from Explorer each deliver for this registration; each event leaves one trace line
  (`recycle bin: shell event 0x…`, `DBB_TRACE`) so the owner can check by hand.] `SHCNE_UPDATEIMAGE` is not registered
  (the shell sends it for any icon update anywhere, and its item cannot be matched to the bin's icon reliably), and an
  event id outside the registered set starts nothing.
- Safety net for a full/empty change that arrives as no bin event: `IconKeyWatch` (`dbb-win`, `recycle_bin/icon_key.rs`)
  watches the `DefaultIcon` key of §5.2 with `RegNotifyChangeKeyValue` (thread-agnostic, one-shot, re-armed on each
  signal) on a thread-pool wait (`RegisterWaitForSingleObject`): no thread of ours, no timer, zero idle cost. A change
  posts `WM_APP_BIN_KEY` and arms `TIMER_BIN_SETTLE` like a bin event (trace line `recycle bin: icon key changed`).
  [U: that Explorer rewrites this key when the bin turns full or empty; the key may not exist, then nothing is watched.]
- Extra triggers, all user-driven: the end of our own delete or empty; the bin's right-click (the worker queries while
  the menu shows the last count); the session unlock. None runs at rest.
- Start: one query when the dock starts with the bin on. `dock.recycle_bin` off: `SHChangeNotifyDeregister`, worker
  ends.

### 5.4 Actions

| Input | Action |
|---|---|
| Left click | `ShellExecuteExW("shell:RecycleBinFolder")` on the actions executor |
| Drop files (§2.2) | `dbb-recycle`: `IFileOperation` (`CLSID_FileOperation`), `SetOperationFlags(flags)`, `DeleteItems(items from the paths)`, `PerformOperations` [V]. Then a query |
| Right click | Glass menu: "Open", "Empty Recycle Bin" (disabled at 0 items; the menu shows the last count the worker read, and opening it asks the worker for a fresh query out of turn; the menu never waits for the answer, which the next menu shows) |
| "Empty Recycle Bin" | `dbb-recycle`: `SHEmptyRecycleBinW(app_hwnd, null, 0)` [V]: flags 0 = Windows' own confirmation, progress and sound. Then a query |
| Delete in a stack popover, "Move to Recycle Bin" | Same as a drop. With `dock.recycle_bin` off there is no `dbb-recycle`: `dbb-recycle-ops` (STA, started on the first request, delete only, no state and no message) does it |

Delete flags (pure `op_flags(no_confirm: bool)`): always `FOFX_RECYCLEONDELETE | FOF_ALLOWUNDO | FOFX_ADDUNDORECORD |
FOF_WANTNUKEWARNING`; plus `FOF_NOCONFIRMATION` only when the user turned off the recycle confirmation
(`SHGetSetSettings(SSF_NOCONFIRMRECYCLE)`, [V]). `FOF_WANTNUKEWARNING` makes Windows warn before anything would be
deleted for good instead of recycled (too large, a drive without a bin, a network share) [V: flag meaning; U: that it
holds with `FOF_NOCONFIRMATION`]. **Safety rule: a drop on the bin never deletes for good without a Windows prompt.**
An acceptance test checks that `op_flags` never returns `FOF_NOCONFIRMATION` without `FOF_WANTNUKEWARNING`.

Dialogs (confirmation, elevation, nuke warning) are Windows' own, owned by the app window. They appear in front because
the user's drop or menu pick just gave our process the right to take the foreground [U].

### 5.5 Failure handling

| Failure | Result |
|---|---|
| `SHChangeNotifyRegister` returns 0 | The state still refreshes on the extra triggers; logged once |
| Query fails | Keep the last state; logged once per failure kind |
| Icon resource missing | Fallback chain (§5.2) |
| `DefaultIcon` key missing, or its watch fails (open, wait registration, or a re-arm after a change) | No safety net from the key; the state still refreshes on the bin events, the menu, the session unlock and our own delete or empty. Start returns no watch silently; a failed re-arm logs one `debug` line |
| `IFileOperation` fails or the user cancels | Nothing else; a `warn` with the HRESULT and the item count (no paths) |
| `OleInitialize` failed | No drop target; click and menu work |

### 5.6 Idle cost

One shell notification registration and one thread-pool wait on the bin's `DefaultIcon` key (no thread of ours, no wake
at rest); no message unless something touches the bin. No timer at rest. `dbb-recycle` parked. Two icon bitmaps per dock size.

---

## 6. Hot corners

### 6.1 Behaviour

- Moving the cursor into a corner and leaving it there for `hot_corners.delay_ms` (default **300**) runs that corner's
  action. macOS fires at once on arrival; on Windows, where the top corners hold the Start glyph and the close button of
  maximised windows, a dwell prevents accidents. `0` fires on arrival.
- A corner fires **once per visit**: it rearms only after the cursor left it.
- It does not fire while any mouse button is held (a window or file drag into the corner; the `MK_*` bits of
  `WM_MOUSEHOVER`'s `wParam` [V]).
- A **true corner** is one the cursor stops in: for the corner point `p` of a monitor and its outward direction
  `(dx, dy)`, none of `p + (dx, 0)`, `p + (0, dy)`, `p + (dx, dy)` lies on any monitor. A corner that touches another
  monitor is not a corner. Each monitor names its own corners: with two monitors side by side at equal height the left
  one has top-left and bottom-left, the right one top-right and bottom-right.
- No corner windows on a monitor where a fullscreen app runs (`FullscreenState`, `shell-design.md` 4.4); they come back
  with the bars (same hysteresis). Over a borderless game that the rule judges fullscreen, the same.

### 6.2 Detection: options

| Option | Idle cost | Click stealing | Verdict |
|---|---|---|---|
| (a) Tiny topmost layered windows at true corners, `TrackMouseEvent(TME_HOVER \| TME_LEAVE)` as the dwell (the dock trigger's dwell mode) | **0** messages while the cursor is elsewhere; 3 messages per visit | the one corner pixel; handed on to our bars (§6.3) | **Chosen** |
| (b) Share the raw-input cursor source (`dbb_win::cursor_monitor`) | up to 25 checks a second while the mouse moves anywhere; only one raw-input registration per process, already owned by `dock::follow` | none | Rejected: costs while gaming in a window; couples to `follow` |
| (c) `WH_MOUSE_LL` hook | every mouse event of the system passes through our thread; adds input latency | none | Rejected (brief, and the owner is a gamer) |
| (d) Reuse the dock's reveal zone | covers only the dock's span at the bottom | — | Does not reach corners; not reused (a full-width dock's trigger may overlap a bottom corner: the corner window is raised above it and wins that pixel) |

### 6.3 The corner window (`corners/window.rs`)

- Class `DesktopButBetter.Corner`, `WS_POPUP`, `WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST`,
  window alpha 1 (`SetLayeredWindowAttributes(.., 1, LWA_ALPHA)`: invisible, yet it takes the mouse), **1 × 1 device
  pixel** at the corner pixel (the cursor is clamped there), `SW_SHOWNOACTIVATE`, `MA_NOACTIVATE`. One per
  (monitor, corner) whose action is not `none` and that is a true corner.
- Procedure (posts only, user data bits as `dock::trigger`): first `WM_MOUSEMOVE` of a visit arms `TME_HOVER |
  TME_LEAVE` with `dwHoverTime = delay_ms` and posts `Enter` (with a delay of 0 it arms only `TME_LEAVE` and posts
`Enter` then `Dwell` at once; `TME_HOVER` with 0 would mean the system's default hover time);
  `WM_MOUSEHOVER` posts `Dwell { buttons }`; `WM_MOUSELEAVE` posts `Leave`; a button down or up posts `Button { msg,
  keys }` and cancels the hover (`TME_CANCEL | TME_HOVER`) for the rest of the visit.
- **Clicks**: the app hands a press on a corner pixel to our bar there when the bar has input at that point (the top
  bar's item areas: the Windows glyph at top-left and the notification icon at top-right [U: whether those areas reach
  the corner pixel]; the dock's input region or trigger), the way `dock::wm::TRIGGER_BUTTON` hands presses to the dock.
  Where no bar of ours is (a monitor without the top bar, `top_bar.enabled` off), the press on that one pixel is lost:
  the close button of a maximised window there no longer closes from the exact corner pixel (one pixel in from it
  still does). Decision D4.
- **Z-order**: placed after the bars at every layout (`HWND_TOPMOST`, `SWP_NOACTIVATE`). On each `WM_APP_FOREGROUND`
  the app checks `WindowFromPoint(corner) == corner window` (no messages sent) and raises only a covered one.
- Hidden (`SW_HIDE`, tracking reset as `Trigger::hide`) on a fullscreen monitor, destroyed when its corner goes `none`
  or stops being a true corner (monitor change).

### 6.4 The rule (`corners/machine.rs`, pure)

```rust
pub enum CornerEvent { Enter, Dwell { buttons: bool }, Leave, Button, Fired }
pub struct Visit { armed: bool }                 // per corner window
pub fn on_event(v: &mut Visit, e: CornerEvent, facts: &Facts) -> Step;
pub struct Facts { pub fullscreen: bool, pub locked: bool, pub popup_open: bool }
pub enum Step { Nothing, Fire, CancelHover }
```

`Enter` arms; `Dwell` fires when armed, no button held, not fullscreen, the session not locked, and no popup of ours
holds the mouse (it has the capture then, so the corner hears nothing anyway); firing disarms; `Leave` rearms;
`Button` disarms for the visit. The geometry (`corners/geometry.rs`, pure): `true_corners(monitors: &[Rect]) ->
Vec<(usize, Corner, POINT)>`.

### 6.5 Actions (`corners/actions.rs`)

| Value | Action | How | Notes |
|---|---|---|---|
| `none` | — | no window | |
| `launcher` | Our launcher, else Windows Start | `launcher.enabled`: `msgs::post_launcher_start(Some(monitor))` (the same toggle as the Windows glyph, opens on the corner's monitor). Off: the `SC_TASKLIST` post of `top_bar::open_windows_start` without its Win key fallback (C4) | [U: our panel gets the foreground after a dwell; the mouse input our window received should allow it] |
| `task_view` | Windows Task View | `ShellExecuteExW("shell:::{3080F90E-D7AD-11D9-BD98-0000947B0257}")` on the actions executor | [U: on 26300 this opens Task View, as widely reported for Windows 10 and 11]. Fallback Win+Tab by `SendInput` only with decision D3 |
| `show_desktop` | Show desktop (toggle) | `IShellDispatch4::ToggleDesktop` (`CLSID_Shell`, STA) [V] | [U: works while explorer's taskbar is hidden] |
| `lock` | Lock | `dbb_win::session` (`LockWorkStation`) [V], as the launcher's power row | |
| `screensaver` | Start the screensaver | `PostMessageW(app_hwnd, WM_SYSCOMMAND, SC_SCREENSAVE, 0)`; the app procedure passes it to `DefWindowProcW` [V: `SC_SCREENSAVE` "executes the screen saver application"] | No screensaver configured (`SPI_GETSCREENSAVEACTIVE` false, or no `SCRNSAVE.EXE` under `HKCU\Control Panel\Desktop`): nothing, one `info` log; the settings window greys the choice with a note |
| `action_center` | Notification centre | `top_bar::system::open_notification_centre` (`ms-actioncenter:`) without its Win+N fallback unless D3 | |

### 6.6 Switcher in mouse mode

The Alt+Tab session ends on Alt's release; a corner has no Alt. New entry `switcher::open_by_mouse(monitor)`: a
**sticky** session (as Windows' Ctrl+Alt+Tab) on the corner's monitor. It stays open until a card is clicked, Enter,
Esc, or a click outside. Without the keyboard hook (switcher off, or over the panel's foreground), the overlay takes the
foreground through the popup host and reads keys itself (arrows, Enter, Esc, Delete). Thumbnails and the list are the
same as §3.4 to §3.6 of `window-switching.md`. This is the largest corner package (SW1); decision D8 may defer it.

### 6.7 Failure handling

| Failure | Result |
|---|---|
| Window creation fails | That corner is off for the run (logged once) |
| An action's call fails | One `warn` with the action name; nothing else (no retries, no input fallback without D3) |
| A topmost window covers the corner | Raised on the next foreground change |
| Monitors change | Corners recomputed from the new monitor list; windows made or destroyed |

### 6.8 Idle cost

At most one window per enabled true corner (≤ 4 on the owner's two monitors side by side, only for corners with an
action). No hook, no timer, no message while the cursor is elsewhere. Per visit: `Enter`, `Dwell` or `Leave`, one
`WindowFromPoint` per corner per foreground change.

---

## 7. Settings

### 7.1 Keys

| Key | Code default | Release default | Range | Presets | Settings window |
|---|---|---|---|---|---|
| `dock.jump_lists` | true | true | bool | yes | Dock > Menus ("Recent files and tasks in icon menus") |
| `dock.jump_list_items` | 8 | 8 | 0..20 rows per section | yes | Dock > Menus ("Items per section") |
| `dock.stacks` | `[{"known":"downloads"}]` | same | array, §4.2 | **no** (paths) | Dock > Stacks: the list with Remove, "Add Downloads" when missing; other folders from the empty-dock menu. **Not built yet:** the list UI with Remove and "Add Downloads" is missing from the settings window; stacks are managed from the dock menus (stack menu "Remove from dock", empty-dock menu "Add folder to dock…") |
| `dock.stack_items` | 20 | 20 | 4..60 | yes | Dock > Stacks ("Items shown") |
| `dock.recycle_bin` | true | true | bool | yes | Dock > Icons ("Recycle Bin") ; empty-dock menu "Recycle Bin" (checked) |
| `hot_corners.top_left`, `.top_right`, `.bottom_left`, `.bottom_right` | `"none"` | `"none"` | none \| launcher \| task_view \| show_desktop \| lock \| screensaver \| action_center | **no** (input bindings, like `switcher.*`) | General > Hot corners (one choice per corner) |
| `hot_corners.delay_ms` | 300 | 300 | 0..1500, step 50 | no | General > Hot corners ("Delay") |

- A per-stack `sort` lives in its `dock.stacks` entry (written by the stack menu's "Sort by").
- All keys follow `dbb-config`'s rules: clamped numbers, unknown choice → default with a warning, an unknown `known`
  name drops that stack entry with a warning, `changed_keys` reports `dock.stacks` as one key.
- New keys get code defaults equal to the release defaults, so an upgraded install gets the bin and the Downloads stack
  (decision D1).
- `hot_corners.*` and `dock.stacks` go in the preset module's excluded (local) list; the other four in `PRESET_KEYS`
  (`settings-presets.md` §2.2).

### 7.2 Menus

- Empty-dock menu: add "Recycle Bin" (checked) after "Start button", and "Add folder to dock…".
- Dock icon menu: jump sections (§3.4).
- Stack menu and bin menu: §4.2, §5.4.

---

## 8. Idle cost summary

| Feature, state | Threads | Windows | Handles, registrations | Timers | Messages at rest |
|---|---|---|---|---|---|
| Jump lists, after first use | `dbb-jump` parked | — | — | — | 0 |
| Stacks, popover closed | `dbb-stack` parked (after first use) | — | — | — | 0 |
| Stacks, popover open | + thumbnail worker | popover windows | 1 change notification | settle (only after a change) | per change burst |
| Recycle Bin | `dbb-recycle` parked | — | 1 shell notification registration | settle (only after a notification) | only when the bin changes |
| Hot corners | — | 1 per enabled true corner | — | — | 0 (3 per visit) |
| OLE on the UI thread | — | — | 1 drop target per dock window and trigger | — | 0 |

---

## 9. Work packages

Rules for every package (the launcher's rules, `start-launcher.md` §11.0, applied here):

- `AGENTS.md`: clean room, code size, verification ladder (`cargo check -p`, then once `cargo test -p <crate>` and
  `cargo clippy -p <crate>` for the crates touched, `cargo fmt -p`, `tools\style\check.ps1` on the files touched with its
  result line in the report). No desktop test unless the brief says so.
- **Branches.** X0 makes the integration branch `dock-extras` from `main`. Each package works in its own worktree and
  branch from `dock-extras` and merges back; `main` receives `dock-extras` once, after X9 and the milestone suite, so
  `main` never holds code nothing calls.
- **Files.** Each package owns exactly the files listed; no two packages of one wave share a file; a file not listed is
  asked for through the coordinator.
- **Dead code.** Until X9, `cargo clippy -p dbb-shell` on `dock-extras` may warn `dead_code` only for items this section
  names as called by a later package; any other warning fails the check; no `#[allow(dead_code)]`.

### 9.1 Wave 0

**X0 scaffold (S to M, about 450 lines).** Files: `crates/dbb-config/src/lib.rs` (fields), new
`crates/dbb-config/src/extras.rs` (`Stack`, `KnownFolder`, `StackSort`, `HotCorners`, `CornerAction`, parse and write),
`crates/dbb-config/src/json/*` (keys), `crates/dbb-config/src/preset/keys.rs`, `crates/dbb-config/defaults/settings.json`,
`crates/dbb-settings/src/rows/table.rs` (+ the page files the rows need), `crates/dbb-shell/src/msgs.rs` (ids, timers,
`APP_MESSAGES`), root `Cargo.toml` (`windows` features: `Win32_System_Ole`, `Win32_System_SystemServices`,
`Win32_Storage_StructuredStorage`, `Win32_UI_Shell_Common` and what the compiler asks; nothing else), and the **empty
module files** (a one-line doc comment, no items) with their `mod` lines: `crates/dbb-win/src/{ole/mod.rs,
folder_list.rs, dir_watch.rs, recycle_bin/mod.rs, jumplist/mod.rs}` (in `dbb-win/src/lib.rs`);
`crates/dbb-shell/src/{corners/mod.rs, recycle/mod.rs}` (in `main.rs`), `dock/{jump/mod.rs, stack/mod.rs, drop.rs}`
(in `dock/mod.rs`), `popover/stack/mod.rs` (in `popover/mod.rs`), `actions/desktop.rs` (in `actions/mod.rs`).
Check: `cargo check --workspace` (timeout 900000 ms: new `windows` features rebuild it); tests (pure): every key's
default, clamp, bad value, round trip, `changed_keys`; preset lists (each new key in exactly one list); release defaults
parse; `msgs` uniqueness test.

### 9.2 Wave 1 (parallel, disjoint files)

| Pkg | Files | Content | Pure tests | Size |
|---|---|---|---|---|
| **JL1** jump list sources | `crates/dbb-win/src/jumplist/{mod.rs, destlist.rs, custom.rs, appid.rs, read.rs}` + tests | `destlist::parse(&[u8])`, `custom::parse(&[u8])`, `appid::hash(&str) -> String` (CRC-64), `appid::implicit(exe, folders)`, `read::documents(appid, kind, n)` (`IApplicationDocumentLists`), `read::pinned(file)`, `read::remove(appid, parsing_name)`, compound file in memory | synthetic `DestList` v1/v3/v4 buffers (pinned order, −1, bad version, truncated entry, count past end); custom file (custom + known + tasks categories, footer missing, wrong version, non-link class); CRC-64 against a hand-checked pair (D9 gives one from the owner's PC); `implicit` with Program Files x64/x86, System32, a path outside every folder, case | M, 550 |
| **JL2** jump list model and worker | `crates/dbb-shell/src/dock/jump/{mod.rs, sections.rs, candidates.rs, wait.rs, worker.rs, open.rs}` + tests | AppID candidates (§3.2), sections (§3.4), budget wait machine (§3.8), cache, the worker, open (§3.6) | sections: pinned dedupe, caps, empty sections dropped, tracking off, new-window task dropped, custom vs known; candidates order; wait: answer first, timer first, stale ticket ignored (fake clock); cache hit on same write times, miss on change, LRU cap 32 | M, 600 |
| **MN1** menu rows | `crates/dbb-shell/src/menu/{model.rs, layout.rs, paint.rs, nav.rs, session.rs}` + tests | `Row::with_image(IconKey)`; right press on a row with `context` rows opens them as a cascade level; Delete on a row with a `delete_id` picks it | model builders; layout height with image rows; right press opens the context level; Delete emits the row's delete id; rows without context ignore right press | M, 350 |
| **ST1** folder listing | `crates/dbb-win/src/{folder_list.rs, dir_watch.rs}` + tests | `newest` (§4.4), `DirWatch` (handle, `rearm`, `Drop` closes) | `pick_newest` over fake entries: sort modes, ties, exclusions, `n` cap, folders included; `DirWatch` on a temp dir signals after a file write (no window, allowed) | S, 300 |
| **ST2** stack popover | `crates/dbb-shell/src/popover/stack/{mod.rs, layout.rs, paint.rs, input.rs}` + tests | the `Content` (§4.3): grid, header, footer, states, keyboard, hover, drag threshold, item menu request | layout: columns and rows for n = 0, 1, 5, 6, 20, 60 at 100 % and 150 %; hit test; keyboard moves and wraps; threshold → `DragOut(i)`; footer pick → `OpenFolder`; "N more" text | M, 650 |
| **IC1** icon kinds | `crates/dbb-shell/src/apps/icons/{mod.rs, worker.rs, render.rs}` + tests | `IconKey::thumb(path, px, modified)`, `IconKey::resource(path, index, px)`, worker jobs with the §4.4 flags and `SHDefExtractIconW` | key equality (write time part of the thumb key); flag choice for placeholder attributes; `"path,-55"` parse | S, 250 |
| **OL1** OLE | `crates/dbb-win/src/ole/{mod.rs, drop_target.rs, drag.rs, data.rs}` + tests | §2.2 | `effect_for(zones, point, has_files)`; `paths_of` over a data object made by `SHCreateDataObject` for a temp file (in-process, no window) | M, 450 |
| **BN1** bin calls | `crates/dbb-win/src/recycle_bin/{mod.rs, notify.rs, ops.rs, icon.rs}` + tests | `query`, `register`, `notification_event` (lock/unlock), `recycle(paths)`, `empty(owner)`, `op_flags`, `default_icons()` | `op_flags` safety (never `NOCONFIRMATION` without `WANTNUKEWARNING`, always `RECYCLEONDELETE`); `DefaultIcon` value parse; `query()` returns `Ok` (read-only call) | M, 400 |
| **HC1** corners core | `crates/dbb-shell/src/corners/{mod.rs, geometry.rs, machine.rs, window.rs}` + tests | §6.1 to §6.4; `Corners` state (windows per corner, apply settings, monitors, fullscreen, raise) | geometry: side by side equal and unequal heights, offset vertically, stacked, three monitors in an L, a single monitor; machine: fire once per visit, rearm on leave, button blocks, press disarms, fullscreen and locked block, delay 0 | M, 550 |
| **HC2** corner actions | `crates/dbb-shell/src/corners/actions.rs`, `crates/dbb-shell/src/actions/desktop.rs` + tests | §6.5: `plan(action, facts) -> Vec<StepKind>` (pure) and the calls (Task View, ToggleDesktop, screensaver check and post) | plan per action with launcher on/off and D3 on/off; screensaver configured check over fake registry values | S, 300 |
| **SW1** switcher mouse mode (D8) | `crates/dbb-shell/src/switcher/{mod.rs, session.rs, overlay.rs}` + tests | §6.6 | sticky session: no Alt release end; click, Enter, Esc, outside click end it; first selection as §3.5 of `window-switching.md` | M, 400 |
| **DK1** dock slots | `crates/dbb-shell/src/dock/{items.rs, layout.rs, render.rs, input.rs}` + tests | §2.1: `Special`, trailing group, keys, dividers, `special_action`, no indicator for specials | slot order with and without Start, pins, running, stacks, bin; divider rules (empty groups, nothing before); keys; pin reorder untouched by the trailing group; hit test on special slots | M, 400 |

Called later (allowed `dead_code` until X9): the public items of `dock/jump`, `popover/stack`, `corners`, `recycle`,
`actions/desktop.rs`, the new `menu::Row` builders, the new `IconKey` kinds, `switcher::open_by_mouse`, and the
`Special` kinds of `dock/items.rs` that no click reaches before DK2.

### 9.3 Wave 2

| Pkg | Files | Content | Tests |
|---|---|---|---|
| **JL3** jump menu wiring | `crates/dbb-shell/src/menus/{mod.rs, open.rs, pick.rs}`, `crates/dbb-shell/src/dock/menus.rs` + tests | ticket in `Pending::DockIcon`, the deferred build, `Cmd::Jump(i)`, `JumpOpen`, `JumpRemove`, `JumpLocation` id ranges (`0x300`, `0x400`, `0x500`), stack menu and bin menu models, empty-dock rows | ids round trip; section order above the existing groups; stack and bin menus; disabled "Empty" at 0 items |
| **DK2** dock UI wiring | `crates/dbb-shell/src/dock/ui/*`, `crates/dbb-shell/src/dock/trigger.rs`, new `crates/dbb-shell/src/dock/drop.rs`, `crates/dbb-shell/src/recycle/*`, `crates/dbb-shell/src/dock/stack/*` | `DropZones` written at layout; drop target on the input window and the trigger; reveal on drag enter; bin state in the dock (`recycle::State`, settle timer); stack open/close and popover hold; bin icon keys | drop zones geometry per layout; autohide machine fed by drag enter/leave; bin state transitions |

### 9.4 Wave 3

**X9 app wiring (M, about 400 lines).** Files: `crates/dbb-shell/src/app/*` (handlers for §2.4, `OleInitialize`, wait
set entry, corner and drop routing, press hand-over to bars, `WM_SYSCOMMAND` to `DefWindowProcW`), `docs/shell-design.md`
§6.1 and §7.2 rows for the new keys and items, `CREDITS.md` (§11). Tests: handler routing unit tests where pure; the full
suite only if the coordinator calls a milestone.

### 9.5 Owner hand checks (after X9, once, owner present; agents never run them)

Jump lists:
1. Right-click a pinned browser (Edge or Chrome): Pinned (if any), its own categories, Tasks; "New window" not repeated.
2. Right-click Notepad++ or another Win32 editor after opening two files: Recent shows them; click opens in that app.
3. Remove one recent item; reopen the menu: gone; the Windows jump list (Start or taskbar) also lost it.
4. Turn off "Show recently opened items…": Recent empty, Pinned and Tasks stay.
5. Menu opens without a visible delay (budget 150 ms).

Stacks:
6. Click Downloads: grid, newest first, thumbnails for images and videos; "Open in Explorer".
7. Download a file with the popover open: it appears within a second, at the top.
8. Drag an image from the stack into a chat app: copied. Drag it to a folder on the same drive in Explorer: the file is moved (the drag allows copy, move and link; Explorer picks a move on one drive, Ctrl copies). Onto the dock bin: recycled.
9. Right-click an item: our menu; Shift + right-click: Windows' menu.

Recycle Bin:
10. Delete a file in Explorer: the bin turns full within a second; empty it in Explorer: empty.
11. Drop a file on the bin: recycled (restorable); drop a file from a network share or USB stick without a bin: Windows
    warns first.
12. "Empty Recycle Bin": Windows' confirmation; the icon turns empty.
13. With `dock.monitor = all`: the bin on both docks, both switch state.

Hot corners:
14. Set top-left to launcher, bottom-right to show desktop, delay 300: each fires once per visit, not while dragging a
    window into the corner.
15. Click the Windows glyph in the exact top-left pixel: Start or the launcher opens as before.
16. A fullscreen game on one monitor: no corner fires there; the other monitor's corners work.
17. Each action once: Task View, lock, screensaver (with one configured), Action Center, switcher.
18. Idle: Task Manager shows dbb-shell at 0 % with the mouse still and with the mouse moving away from the corners.

---

## 10. Risks and unverified points

| # | Risk | Mitigation |
|---|---|---|
| K1 | The undocumented jump list files change format in a Windows update | Strict checks, fall back to "section absent"; documented API still gives Recent/Frequent |
| K2 | Implicit AppID derivation wrong for some apps | Candidate chain plus file-existence check; worst case no jump sections for that app |
| K3 | `RemoveDestination` with an item from a fresh `GetList` not accepted [U] | JL1 tests it on the owner's PC in its first run (hand check 3) |
| K4 | Shell notifications miss some bin changes [U] | Extra triggers (§5.3); worst case a stale icon until the next trigger |
| K5 | Shift + right-click loads shell extensions in-process | Only on explicit Shift; the guard restarts the UI |
| K6 | OLE's modal drag loop runs our handlers re-entrantly | Drag started from a posted message with no borrow held; `reentry::Serial` queues |
| K7 | Corner pixel click loss on monitors without our top bar | Only for corners with an action; D4 |
| K8 | Task View `shell:::{3080F90E-…}` does not open Task View on 26300 [U] | D3 fallback, or the action is removed from the list |
| K9 | Our launcher or a Windows dialog cannot take the foreground after a dwell or a drop [U] | The launcher already handles `foreground_result(false)`; dialogs come up behind at worst |
| K10 | Large Downloads folders on slow disks | One listing, bounded heap; the popover shows the last list first |

[U] list to resolve in the packages: §2.2 OLE init after `RoInitialize`, drop effect semantics; §3.2 implicit AppID form;
§3.3 file name hash, layouts, read while explorer holds the file; §3.6 handler match; §4.3 partial-download extensions;
§4.4 `SIIGBF_INCACHEONLY` and placeholders; §5.2 `DefaultIcon` location and indices; §5.3 notification events, query
time; §5.4 flag behaviour, dialog foreground; §6.3 top bar areas at the corner pixel; §6.5 Task View, foreground,
`ToggleDesktop` with the taskbar hidden.

---

## 11. Credits to add to `CREDITS.md` (package X9)

- **Windows taskbar jump lists** (Microsoft's documentation, "Taskbar Extensions" and the `ICustomDestinationList`,
  `IApplicationDocumentLists`, `IApplicationDestinations` references): the section order (pinned, categories or a known
  category, tasks), pinned items not repeated, removal from the list, the "recently opened items" switch.
- **Jump list file layouts**: the public "Jump lists format" description by Joachim Metz (libyal `dtformats`,
  documentation under the GNU FDL; https://github.com/libyal/dtformats/blob/main/documentation/Jump%20lists%20format.asciidoc)
  for the `DestList` stream, the custom destinations container and the AppID hash polynomial (which that document credits
  to a hexacorn.com article). Documentation only; no code read or copied.
- **macOS Dock stacks** (Apple's user guide, behaviour only): a folder on the dock that opens as a grid, newest first by
  date added, with a link to the folder and drag out; the choice between a folder icon and the newest items as the
  dock icon.
- **macOS hot corners** (behaviour only): an action per screen corner. The dwell is ours.
- Nexus Dock and Seelen UI were not needed for these designs; nothing is credited to them here.

---

## 12. Decisions for the owner

**Answered (owner, 2026-12-10):** D1 yes, D2 no, D3 yes as a fallback, D4 accept, D5 folder icon, D6 ours (Windows'
with Shift), D7 yes, **D8 leave the switcher out of the corner actions**, D9 yes.

| # | Question | Recommendation |
|---|---|---|
| D1 | Do upgraded installs get the Downloads stack and the bin without asking (code default = release default)? | **Yes**: both are small and removable from the dock |
| D2 | Pin and unpin jump list items from our menu? | **No** (undocumented write, risk to the user's lists); pinned items shown read-only |
| D3 | May a hot corner send a synthetic key (Win+Tab for Task View, Win+N for Action Center) when the documented way fails? The dwell is the user's gesture but not a click | **Yes, only as the fallback** of an action the user set on a corner, never over a fullscreen app |
| D4 | On a monitor without our top bar, accept that a top corner with an action takes the exact corner pixel's click? | **Yes** (one pixel; the action is the user's choice) |
| D5 | Stack icon: folder icon or newest file? | **Folder icon** (no watch at rest) |
| D6 | Item right-click in a stack: our glass menu or Windows' menu? | **Ours**, Windows' on Shift + right-click |
| D7 | Bin on every dock with `dock.monitor = all`? | **Yes** |
| D8 | Build the switcher's mouse mode now (SW1) or drop `switcher` from the corner actions for v1? | **Build it**, last in wave 1; cut if it runs late |
| D9 | For JL1's hash test: the owner runs one command that lists `%APPDATA%\Microsoft\Windows\Recent\AutomaticDestinations` so a known app's file name can be matched (no paths leave the PC) | **Yes**, once, when JL1 starts |
