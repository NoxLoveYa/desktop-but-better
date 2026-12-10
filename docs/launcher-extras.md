# Launcher extras: search open windows, and commands

Status: design, 2026-12-10 (design agent). Nothing here is built. Audience: the coordinator and the coding agents.
Owner's choices (2026-12-10): both features, "Do it". dbb sends nothing over the network.

Inputs: `AGENTS.md`; `start-launcher.md` (cited as **SL §n**: §2.4 type-ahead, §4.1 ranking, §4.4 calculator, §8.3 keys
and the confirm delay, §8.5 states, §9 settings, §10 code map and shared types); `window-switching.md` §2.5 (the
activation ladder), §2.8 (the admin helper), §6.2 (the window model); and the code at `4a46c4f`:
`crates/dbb-launcher/src/{catalog,intent,view,rank,results,nav,actions,usage}.rs`, `session/`,
`crates/dbb-shell/src/launcher/{mod,act,history}.rs`, `launcher/sources/`, `launcher/panel/{outcome,events}.rs`,
`apps/{model,focus,launch}.rs`, `apps/hook/tracker.rs`, `apps/admin/`, `app/switch.rs`.

Legend: **[V]** verified on Microsoft Learn, **[U]** unverified (field knowledge or inference; the check named in the
text settles it), **[E]** estimated by arithmetic.

Clean room: no Seelen UI source was read for this document. Other launchers (PowerToys Run, Flow Launcher, the Windows
Run dialog) were studied for behaviour only; §11 lists what to credit.

---

## 0. Recommendation

| # | Topic | Decision |
|---|---|---|
| 1 | Window source | The window model the dock and the switcher already keep (`apps::model`). Titles: the model's cached titles, read again once at each panel open with `Tracker::refresh_titles` (the switcher's and the window list's way). No new hook, no new thread. |
| 2 | Windows against apps | A separate **Windows** section (cap 4) after Apps, plus one rule: **a top hit that is an app with an open window becomes that app's most recent window**. "discord" gives the Discord app when it is not running and its window when it is; the app row stays in Apps (Enter there starts it, as today). |
| 3 | Window rows | App icon, the title, then "App · Monitor 2 · Minimised · Administrator" (the parts that apply). No live thumbnail in v1 (§2.6). |
| 4 | Window actions | Enter: switch, with the dock's and switcher's ladder, minimised windows restored. Shift+Enter: start a new window of that app. Ctrl+W or the menu: close the window (`WM_CLOSE`), the panel stays open. No "move to this monitor" in v1. |
| 5 | Prefixes | `>` run a command line, `kill ` end a program, `?` search the web, `=` calculate. Only at the very start of the query. `>` and `?` cannot start a file name in Windows; `=` is filtered out of file queries anyway; `kill ` is a word, so it has one narrow collision (apps whose name starts "Kill "), handled in §3.1. |
| 6 | Run (`>`) | `ShellExecuteExW` with Win+R's split of the line, environment variables expanded, the user's profile as working folder. Ctrl+Shift+Enter runs it as administrator through the existing `runas` path. History of lines that started (50, local, only with `launcher.history`). Completion rows from the history and from the PATH and App Paths program names, read on demand on a worker. |
| 7 | Kill (`kill `) | One row per program (all processes of one image), with icon, name, process count or PID, and memory. First Enter asks the program's windows to close (`WM_CLOSE`) and arms the row; a second Enter after the confirm delay (SL §8.3) ends the processes with `TerminateProcess`. A program with no window arms on the first Enter. Never listed: other sessions, critical processes, dbb's own, and a fixed deny list (§3.3). Elevated programs: "Needs administrator"; Ctrl+Shift+Enter ends them through a UAC prompt (`runas taskkill`). The admin helper gets no new command. |
| 8 | Web (`?`) | Opens the default browser on a search URL built locally. Engine: `launcher.web_engine`, default DuckDuckGo. dbb makes no request itself; no suggestions while typing (they need the network): **out**. |
| 9 | Discoverability | One dim note line: in the empty state ("Type > to run, ? to search the web, kill to end a program, = to calculate"), and a help line when a prefix is typed alone. |
| 10 | Safety | Commands act only on an explicit Enter or click. A held Enter never acts (as today). **An Enter replayed by the type-ahead buffer never runs a command, ends a program or opens the web**: the panel tells it by its `REPLAY_TAG` and shows "Press Enter to run it". |
| 11 | Settings | `launcher.windows` (bool, on), `launcher.commands` (bool, on: all four prefixes), `launcher.web_engine` (choice, `duckduckgo`). All local, never in presets. The run history follows `launcher.history`. |
| 12 | Idle cost | None while the panel is closed: no hook, no thread, no timer. Workers run only on demand while the panel is open. |
| 13 | Build | 7 packages in 4 waves (§9). |

---

## 1. Requirements and constraints

| Source | Requirement |
|---|---|
| Owner (brief, 2026-12-10) | Search open windows by title or app; Enter switches; reuse the activation ladder and the minimised restore; "discord" gives the app as top hit when not running and the window when running; rows show icon, title, app, monitor or desktop; close as a secondary action. Commands: run a line like Win+R (env vars, paths, URLs, `shell:`, `ms-settings:`), run as admin, history, autocomplete; kill with icon, name, PID, memory, graceful first then forced with the confirm delay, elevated handled, dbb and critical processes never listed; web search in the default browser with an engine setting, no network from dbb, no suggestions; a hint row; a held Enter never acts; nothing runs without an explicit Enter; type-ahead replay never runs a command. |
| `AGENTS.md` | Event-driven, no polling, near-zero idle CPU; never kill or restart `explorer.exe`; files ≤ 500 non-blank lines, functions ≤ 80 (tests ≤ 120), tests in sibling files; clean room; credits. |
| SL §4.1 | Pure ranking on the UI thread, ≤ 5 ms per keystroke in release (a debug test fails above 30 ms). Only `app:`, `set:`, `cpl:`, `place:` keys are recorded; titles and paths never are. |
| SL §8.2.2 | The glass does not change while typing: only rows, field, selection and height change. |
| SL §8.3 | Arming: an armed row acts on a second Enter or click no sooner than `min(max(600 ms, double-click + 100 ms), 2 s)` after the arming, within 3 s; any other key disarms; a repeated Enter is ignored; an armed row that vanishes makes the next Enter be ignored. |
| SL §2.4, §2.2 | Keys typed while the panel opens are held by the hook and replayed into the panel with `SendInput`, tagged `REPLAY_TAG` ("DBRP"). Only a `FLUSH` to a panel that took the foreground replays. |
| `window-switching.md` §6.2, the code | Tracked windows pass the taskbar-button rule: visible, not cloaked (so this virtual desktop only), not ours, not a shell window. `EVENT_OBJECT_NAMECHANGE` is hooked only on the threads of the front windows; other titles come from `HSHELL_REDRAW` and from `refresh_titles` (`apps/hook/tracker.rs`). |
| `window-switching.md` §2.8 | The admin helper does two things, activate and minimise a window; its accepted risk is "window control, never run or end anything". Widening that is an owner decision. |
| The code | `launcher/mod.rs` is at 487 non-blank lines: new shell code goes into new modules. `layout.rs` (458) and `session/mod.rs` (348) are close to the limit too. |

---

## 2. Search open windows

### 2.1 Data source and its cost

**Source: the live window model** (`apps::model::Model::switch_list`): every tracked window, most recently active first,
minimised ones in place, with its `AppId`, title, monitor device and minimised state. Nothing new is enumerated.

| When | What the app does | Cost |
|---|---|---|
| Panel opens | `tracker.sync_foreground()`, `tracker.refresh_titles()` (as `App::switch_entries` does for Alt+Tab), then builds the window list (§2.1.1) and gives it to the launcher | `InternalGetWindowText` per tracked window: it reads the stored caption and never sends `WM_GETTEXT` [V: InternalGetWindowText], so a hung app cannot stall it. About 1 µs per window [U]; 50 windows ≈ 0.05 ms [E] |
| Panel open, a tracker turn (`dock_wm::APPS`: a window appeared, went, moved, was minimised, a front window's title changed, `HSHELL_REDRAW`) | Builds the list again and gives it to the launcher only when it differs from the last one sent | One `switch_list` copy and a compare, ≤ 100 entries: microseconds. Only while the panel is open |
| Panel closed | Nothing | Zero |

**Why the cached titles are enough.** `EVENT_OBJECT_NAMECHANGE` for every thread would wake dbb for every name change of
every object of every app (browsers send tens a second); the tracker hooks it only for the front windows on purpose.
Other titles come from `HSHELL_REDRAW` [U: the shell sends it when a taskbar window's title changes; the tracker relies on
it today], and the refresh at open covers what was missed. A title that changes while the panel is open and the window
is not in front may show its old text until the next open. Accepted: the user rarely waits in the panel for a background
title to change.

#### 2.1.1 The list the launcher gets (shell, `launcher/windows.rs`)

Per tracked window, in model order:

| Field | From |
|---|---|
| `hwnd` | the model |
| `title` | the model's title; empty → the app name (`popover::window_list::snapshot::title_or`, the window list's rule) |
| `app` | the app's display name, from the shared names cache (`apps::names::Names::name(id, hwnd)`) |
| `app_key` | the catalog app it belongs to (§2.1.2), `None` when not found |
| `icon` | the app's icon target (`apps::targets::running_target(id, Some(hwnd))`, mapped to `intent::Target`) |
| `place` | `"Monitor N"` when more than one monitor is in use, else `""`. N counts the monitors left to right (top to bottom on a tie), from 1 |
| `minimized` | the model |
| `elevated` | `apps::admin::party_of(hwnd).is_some()` (cached per process by creation time) |

Windows' titles are the user's data: never logged, never stored, never in the history file.

#### 2.1.2 Linking a window to its catalog app

Needed for the top-hit rule (§2.2) and for Shift+Enter. Built once per catalog rebuild, as a map `AppId → "app:<id>"`:

1. for each catalog app entry: `AppId::from_aumid(id)` of its `Target::AppsFolder(id)`, and `AppId::from_path(p)` of its
   `admin_path` (the program file), both mapped to the entry's key;
2. when a window's `AppId` is in neither, a second rule: the app's display name equals the display name of exactly one
   catalog app (folded compare).

The second rule covers apps whose shortcut starts a launcher stub and whose window has another identity (Squirrel apps
such as Discord: the shortcut runs `Update.exe` [U]). Hand check H2 confirms Discord, Chrome, Notepad, Terminal, Settings.

### 2.2 Ranking against apps

**Options.**

| | A. Separate "Windows" section + top-hit rule (recommended) | B. Merged: the app row with "n windows" sub-rows |
|---|---|---|
| What the user sees for "discord", running | Top hit: Discord's window ("#general - Discord", detail "Discord", hint "Switch"). Apps: Discord. Windows: its other windows | Top hit: Discord, detail "2 windows", Enter switches to the latest; two indented sub-rows |
| Matching a title alone ("general") | A window row, like any result | A sub-row needs its parent app row shown, even when the app name does not match |
| Code | One new kind and section in the existing list; one rule in `results::sections` | A second row level: layout, hit testing, the selection (`nav`), Tab stops, caps per parent; every row consumer changes |
| Enter on an app row | Unchanged everywhere (starts the app; a single-instance app brings itself up) | Changes meaning when the app runs (switch instead of start); no plain way left to start a second window |
| Rules out | Nothing that B gives, except the visual grouping | Simple caps and the flat list `nav` and `layout` are built on |

**Recommendation: A.** It meets the owner's "discord" rule exactly, keeps the flat list every part of the launcher is
built on (`nav`, `layout`, paint), keeps Enter on an app meaning "start it", and costs one kind, one section and one rule.

**The rules** (pure, in `dbb-launcher`):

- A window is an item with name = its title and one keyword = its app's display name.
- **Title folding**: before `fold::fold`, every character of the title that is not a letter or a digit becomes a space
  (`windows::fold_title`), so "#general | Server - Discord" has the words "general", "server", "discord". Only for
  titles; `fold` itself is unchanged.
- Tiers: exact to substring; **no fuzzy** (long titles make subsequence matches noise). A keyword (app name) match loses
  150 as in SL §4.1.
- Windows match only a query of **2 or more** folded characters that are not separators (the actions' rule), so one
  letter stays an app search.
- Kind bonus **−30** (below apps +30, settings 0, Control Panel and places −20; above actions −50). No usage bonus, no
  learned bonus on the window itself (a window key is a handle, it means nothing tomorrow).
- Ties: more recently active first (model order), then the shorter title.
- **Top hit**: the best of the catalog items and the windows, score ≥ 500 (SL §4.1); a tie goes to the catalog item.
- **Top-hit rule**: when the top hit is an app entry and at least one window has that `app_key`, the TopHit row is that
  app's most recently active window instead. The app row then shows in the Apps section (it is no longer the top hit).
  Learned picks and usage keep working through the app: "dis" learned → Discord → its window.
- **Windows section**: after Apps, at most **4** rows, the top-hit window excluded.
- Selecting a window that came through the top-hit rule records a pick for its **app key** (`Intent::Picked`, history
  on). Window keys are never recorded.

Worked examples (scores before usage):

| Query | Running | Result |
|---|---|---|
| `discord` | no | Top hit Discord app (1000 + 30). Enter starts it |
| `discord` | yes, 2 windows | App 1030 is the best → top-hit rule → TopHit = latest Discord window; Apps: Discord; Windows: the other window (keyword exact 1000 − 150 − 30 = 820) |
| `general` | Discord on "#general" | The cleaned title starts with "general": prefix tier 900 − 50 (long title) − 30 = 820, no app matches → top hit, Enter switches |
| `chrome` | 6 windows | TopHit = latest Chrome window; Apps: Chrome; Windows: 4 more |
| `d` | anything | No windows (one character): apps as today |

### 2.3 Rows

| Part | Window row (40 px, SL §8.1) | As top hit (52 px) |
|---|---|---|
| Icon | the app's icon (icon worker, as the dock) | 32 px |
| Title | the window title (one line, ellipsis) | the same, semibold |
| Second text | `App · Monitor 2 · Minimised · Administrator`, the parts that apply, joined with " · " | the same; the right-hand kind text says "Window" and the hint "Switch" |

Virtual desktop: not shown, because only the current desktop's windows are listed (§2.5).

### 2.4 Actions

| Input | Window row |
|---|---|
| Enter, click | Switch: `focus::bring_to_front_as(hwnd, Entitlement::Foreground, "launcher")` called **in the panel's event handler, before it closes**, as the switcher's overlay does (the panel holds the foreground, which entitles the plain call; a minimised window is restored; its modal dialog is shown when it has one; an elevated window goes to the admin helper when `apps.admin_windows` is on, else Windows refuses what it refuses, `window-switching.md` §2.8). The panel then closes with `gives_foreground`. |
| Shift+Enter | Start a new window of the linked app (`Intent::Open` of its catalog entry). Nothing when `app_key` is `None`. |
| Ctrl+W | Close: `apps::focus::close(hwnd)` (`PostMessageW WM_CLOSE`). The panel **stays open**; the row goes when the model drops the window. An app that asks "Save changes?" shows its dialog without the foreground (the panel keeps it); Enter on the row then brings the dialog up (the ladder picks the last active popup). Elevated window: nothing, note "Needs administrator" (UIPI blocks the post [V: Windows Integrity Mechanism Design]). |
| Menu (right click, Shift+F10, Menu key) | Switch to · Close window (Ctrl+W; disabled "Close window (needs administrator)" for an elevated window) · Open a new window (only with `app_key`) |
| Ctrl+Enter, Ctrl+Shift+Enter | Nothing (a window has no file of its own) |

Why Ctrl+W and not Shift+Delete: the focus is always in the query field, where Delete edits the text and Shift+Delete
is "cut" in Windows edit controls; Ctrl+W is free in the field and means "close" in browsers and editors.

**Move to this monitor: not in v1.** Moving a maximised, snapped or fullscreen window across monitors of different DPI
needs restore-move-maximise and fails for elevated windows; Win+Shift+Left/Right does it after the switch.

### 2.5 Edge cases

| Case | Behaviour |
|---|---|
| Window on another virtual desktop | Cloaked, so not tracked: not listed, as in the dock and Alt+Tab. Listing them would need `IVirtualDesktopManager::GetWindowDesktopId` [V] and switching desktops has no documented API [U]. Not in v1 |
| UWP app | The tracked window is its `ApplicationFrameWindow`; identity is the app's AUMID; activation grants both processes (`focus::grant`). A suspended app's frame is cloaked and not listed |
| Elevated (admin) window | Listed (its title is read without a message). Switch through the helper when on; otherwise the ladder's plain call and Windows' refusal rules. Close: disabled (§2.4). Detail says "Administrator" |
| Our own windows (bars, dock, popups, the panel) | Never tracked (`Candidate::ours`) |
| Window gone between the list and Enter | The ladder probes it first; a dead window does nothing (one `info` line). The panel closes as for any switch |
| Window with an empty title | Shows the app name |
| Browser tabs | Only the active tab, through the window title. Searching every tab needs UI Automation of each tab strip: not in v1 |
| `launcher.windows` off | No list is built, no section, no top-hit rule |
| Tracker failed to start (`App::apps` is `None`) | No Windows section; apps as today |

### 2.6 Live thumbnail of the selected window: not in v1

What it would cost: one `DwmRegisterThumbnail` per selection change, drawn by DWM into a click-through topmost layer
window of ours (`dbb_win::thumbnail::ThumbLayer`, the switcher's recipe) [V: DwmRegisterThumbnail]. CPU on our side is
small (a registration per selection move); DWM composes the live source in its own GPU time. The real cost is elsewhere:
a preview pane changes the panel's layout (680 px wide), the layer must follow the open and close motion and the move
to another monitor (SL §8.1), and a DWM thumbnail is not clipped by the glass's rounded corners. About 300 lines and its
own desktop checks. A row already says the title, app and monitor; the switcher remains the visual picker.

---

## 3. Commands

### 3.1 Prefixes

| Prefix | Mode | Why it does not collide |
|---|---|---|
| `>` | Run a command line | `>` cannot appear in a Windows file name [V: Naming Files]; no app name starts with it |
| `?` | Web search | `?` cannot appear in a file name [V]; only a **leading** `?` counts, so "what is x?" is a search |
| `=` | Calculator only | The index query sanitiser already drops `=` (SL §4.2), so no file search is lost; a name starting with `=` is very rare |
| `kill ` (the word, case-insensitive, then a space or tab) | End a program | "kill" alone and "killer" are normal searches. Collision: an app whose name starts "Kill " (a game such as "Kill It With Fire"). Mitigation below |

Parsing rules (pure, `dbb_launcher::prefix::parse(raw, commands_on) -> Mode`):

- Only the first character of the raw query counts (no leading spaces: " >x" is a search).
- The full-width forms an IME types (`＞` U+FF1E, `？` U+FF1F, `＝` U+FF1D) count as their ASCII forms.
- With `launcher.commands` off, every query is a search (and `=` keeps today's automatic calculator only).
- The rest after the prefix is the argument: `>` keeps it as typed (trimmed at the start only); `?`, `=` and `kill `
  trim both ends.

Rejected alternatives: PowerToys Run's `??` for the web (one more key for the most common command), `<` for windows
(windows are in the normal search, §2), `!` for kill (`!` is legal in file names, and a word reads better).

**The "Kill " collision.** In kill mode the panel also shows, under the program rows, at most 2 app rows whose folded
name starts with the whole folded query (tier exact or prefix), in an "Apps" section; they are never the default
selection. So "kill it" still offers the game one Down away.

### 3.2 Run (`>`)

**Rows** (section "Run"):

1. `>` + text: the **Run row**, "Run `<line>`", second text "Command · Ctrl+Shift+Enter as administrator". Default
   selection.
2. Completion rows, at most 6: history lines that start with the typed line (case-insensitive, newest first, up to 3),
   then program names that start with the line's first word (only while no space was typed, up to 3), from the PATH and
   App Paths list (§3.2.3). Completions never run anything by being shown or selected.

`>` alone: the help note (§3.5) and the 6 newest history lines; **nothing selected**, so Enter does nothing.

**Keys.** Enter or a click runs the selected row (the Run row runs the typed line, a completion row runs its text).
Ctrl+Shift+Enter runs it as administrator (SL §8.3's admin key; the Run dialog's too). Tab on a completion row puts its
text in the field (`>` + text, plus a space after a program name) instead of moving to the next section. A program name
that holds whitespace is quoted (`"my tool"`) when Enter, the menu or Tab takes it, so the split below never runs its first
word with the rest as arguments. Menu on a history row: Run · Run as administrator · Remove from history.

#### 3.2.1 What runs, and how (Win+R's semantics)

The UI thread only hands over the line. On the launch thread (the existing `dbb-launch` STA worker, `apps::launch`):

1. `ExpandEnvironmentStringsW` on the whole line [V] (`%appdata%\x`, `%windir%`).
2. Split (pure, `run::split(line, exists)`):
   - starts with `"`: the file is up to the closing quote, the rest is the arguments;
   - else, the whole line names an existing file or folder (`GetFileAttributesW`; a relative path is read against the
     profile folder the line runs in, not dbb-shell's own working directory) → the file is the whole line, no
     arguments (`C:\Program Files\App\app.exe` without quotes);
   - else, a URL or a shell scheme (`scheme:` of two or more letters, digits, `+`, `-`, `.`; a drive letter `C:` is not
     one): the whole line is the file (`https://…`, `shell:startup`, `ms-settings:display`, `mailto:…`);
   - else the file is the first word and the rest the arguments (`notepad notes.txt`, `cmd /k ver`).
3. `ShellExecuteExW` with `SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI`, `nShow = SW_SHOWNORMAL`, `lpDirectory` = the user's
   profile folder (`FOLDERID_Profile`) [U: the folder Win+R gives; H5 checks `>cmd`], verb `runas` for admin. The shell
   resolves App Paths and the PATH [V: "Application Registration"], `shell:` folders and protocols [U for `shell:` through
   `ShellExecuteExW`; the apps folder launch already uses `shell:AppsFolder\…`]. `allow_foreground()` before, on the UI
   thread, as every launch.

Not a shell: there is no `cmd /c`, so built-ins such as `dir` fail exactly as they do in Win+R. `>cmd /k dir` works.

A new function `apps::launch::run_line(file, args, dir, elevated, done)` reuses `shell_execute` with the folder added;
`done` gets `Result<(), u32>` (the Win32 error), not the text, so the launcher can map it (§3.2.4).

**The environment is dbb-shell's**, fixed when it started: a PATH changed since (a new install) is not seen by a launch
until dbb restarts. The same holds for every launch of the dock and the launcher today [U: explorer refreshes its own
environment on `WM_SETTINGCHANGE "Environment"`]. Recorded as a risk (§10), not solved here. Only the **completions**
(§3.2.3) read the PATH from the registry, so the names follow a change.

#### 3.2.2 History

- Stored in the existing usage file (`launcher-history.json`, SL §4.1) as a new top-level key `"runs": ["line", …]`,
  oldest first, version stays 1 (an older dbb reads the file and ignores the key; its next write drops it).
- A line is recorded **only after it started** (`ShellExecuteExW` succeeded; the answer comes back through the mailbox)
  and only with `launcher.history` on. Duplicates (case-insensitive) move to the end. At most **50** lines, each at most
  256 characters (the field's limit). A line that failed or was cancelled at the UAC prompt is never recorded.
- `launcher.history` off deletes the file (existing rule), so the runs go with it. "Remove from history" drops one line.
- Lines are never logged. Command lines can hold secrets (a password typed as an argument); the settings text says the
  history keeps them (§6).
- Win+R's own list (`RunMRU`) is not imported: an undocumented registry format [U].

#### 3.2.3 Completions from the PATH and App Paths: recommended, with this cost

| Part | Decision |
|---|---|
| Names | File names in each PATH folder whose extension is in `PATHEXT`, shown without the extension; plus the subkey names of `App Paths` under HKLM and HKCU (`chrome`, `excel`…) [V: Application Registration]. Deduplicated case-insensitively, folded once on the worker |
| PATH and PATHEXT | Read **from the registry**, not from dbb-shell's own (stale) environment: `Path` of `HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment`, then `Path` of `HKCU\Environment`, each `REG_EXPAND_SZ` expanded and joined with `;` machine first, as Windows builds it. `PATHEXT`: the user's value when set, else the machine's. The process's own variables only when the registry gives none |
| When | At **every entry into `>`** the session emits `Intent::Need(Need::RunWords)`; the shell's cache starts a read only when the list is missing or older than 10 minutes (and none is on its way), and after `WM_SETTINGCHANGE` with "Environment" (the cache is dropped, so the next entry reads the new PATH). Never on a timer, never while the panel is closed |
| Thread | `dbb-launcher-path`, short-lived, one read at a time. `FindFirstFileExW(FindExInfoBasic, FIND_FIRST_EX_LARGE_FETCH)` per folder. Folders skipped: UNC paths, drives where `GetDriveTypeW` is `DRIVE_REMOTE` [V], missing folders, paths over 32,767 characters |
| Cost | 15 to 40 folders, System32 has about 5,000 entries: 10 to 30 ms warm, up to about 200 ms cold [U, E]; about 1,500 to 3,000 names, 100 to 200 KB with their folded forms [E]. Typing: a prefix scan of ≤ 3,000 names, well under 1 ms [E] |
| Until it arrives | History completions only; program names join when the list comes (`Nav::rows_changed` keeps the selection) |

Without it, completion would be history only: the PATH list costs one short read per ten minutes of use, on demand.
Recommended.

#### 3.2.4 Failure

| Result of `ShellExecuteExW` | What the user gets |
|---|---|
| OK | Nothing more; the line goes to the history |
| `ERROR_CANCELLED` (1223, the UAC prompt was declined) | Nothing |
| `ERROR_FILE_NOT_FOUND` (2), `ERROR_PATH_NOT_FOUND` (3) | The launcher **reopens** with `>line` in the field and the note "Windows cannot find 'file'." |
| `ERROR_NO_ASSOCIATION` (1155) | Reopens: "No app is set to open 'file'." |
| `ERROR_ACCESS_DENIED` (5) | Reopens: "Access denied. Try Ctrl+Shift+Enter to run it as administrator." |
| anything else | Reopens: "Could not run it (error N)." |

The reopen follows the power refusal's path (`AppRequest::PowerRefused` → `Reaction::Reopen` in `app/launch.rs`) as a
new `AppRequest::RunFailed { line, note }`, **only when the user gave no input since the Enter** (`GetLastInputInfo`
against the Enter's tick, `pending::input_after_click`'s rule); otherwise one `info` line and nothing on screen. The
note names the file (the user's text, shown to the user); the log line says only `run failed: error N`. A failure that
arrives while the panel that ran the line is **still closing** (its 90 ms close motion; opening then would do nothing) is
kept, and the reopen happens when that panel's `Closed` runs. The reopened panel's `>line` asks for the program names
like any entry into `>`.

### 3.3 Kill (`kill `)

#### 3.3.1 What is listed

From `dbb_win::process::list()` (§9 E2), on a short-lived worker, when the session enters kill mode
(`Intent::Need(Need::Processes)`) and again after each end action. A snapshot, not live: memory numbers are "as of the
listing". No refresh on a timer.

| Step | API |
|---|---|
| All processes | `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS)` + `Process32FirstW/NextW` [V]: pid, parent, image file name |
| Same session only | `ProcessIdToSessionId(pid)` [V] equals ours. This alone drops every service and session-0 process (System, `smss`, `services`, `lsass`, `svchost`, …) |
| Per process | `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` [V]: `QueryFullProcessImageNameW` (path, for the icon and grouping) [V], `GetProcessTimes` (creation time: the process's identity with its pid) [V], `IsProcessCritical` [V], the token's integrity level (`OpenProcessToken(TOKEN_QUERY)`, `TokenIntegrityLevel`: the reading `apps::admin::elevation` does today), `GetProcessMemoryInfo` with `PROCESS_MEMORY_COUNTERS_EX2` → `PrivateWorkingSetSize` (Task Manager's "Memory" column), else `WorkingSetSize` [U: the access right it needs with a limited handle, and the `EX2` structure on build 26300; E2's live test prints both] |
| Name | The display name of the program's tracked window when it has one (the names cache, joined in the shell: "Discord"); else the file's `FileDescription` (`GetFileVersionInfoW`, cached per path for the process's life) [V]; else the file name without `.exe` |
| Cost | About 250 to 400 processes; the snapshot about 1 to 3 ms, the per-process reads about 20 µs each: 5 to 15 ms in all, on the worker [U, E] |

**Never listed** (`dbb_win::process`, applied when listing **and checked again before ending**):

- pids 0 and 4, and dbb-shell's own pid;
- processes of another session (above);
- processes `IsProcessCritical` says are critical, or for which it cannot answer;
- these image names, case-insensitive, wherever the file is:

  `System`, `Idle`, `Registry`, `Memory Compression`, `Secure System`, `smss.exe`, `csrss.exe`, `wininit.exe`,
  `winlogon.exe`, `services.exe`, `lsass.exe`, `LsaIso.exe`, `svchost.exe`, `fontdrvhost.exe`, `dwm.exe`, `LogonUI.exe`,
  `userinit.exe`, `sihost.exe`, `ctfmon.exe`, `conhost.exe`, `ApplicationFrameHost.exe`, `TextInputHost.exe`,
  `ShellExperienceHost.exe`, `StartMenuExperienceHost.exe`, `SearchHost.exe`, **`explorer.exe`**, `dbb.exe`,
  `dbb-shell.exe`, `dbb-admin-helper.exe`, `dbb-settings.exe`.

  Why each kind: the session's critical system processes (ending them logs off or stops the machine); `dwm`, `sihost`,
  `ctfmon`, `fontdrvhost` break the desktop, the shell or typing; `TextInputHost` (touch keyboard, emoji panel, IME
  candidates), `ShellExperienceHost`, `StartMenuExperienceHost` and `SearchHost` are shell surfaces whose end breaks
  typing or the shell; `conhost` and `ApplicationFrameHost` host other apps'
  windows (ending them closes every console or every UWP window); **`explorer.exe` by `AGENTS.md`** (never killed
  without the owner's OK for that run; the launcher must not offer it); dbb's own four programs (the guard restores the
  taskbar; ending the shell from its own panel makes no sense). A program of the user named like one of these is hidden
  too; Task Manager remains for it.

#### 3.3.2 Rows

- **One row per program**: the processes of one image path grouped (Chrome's 30 processes are one row). Title: the name;
  second text: `chrome.exe · 31 processes · 2.1 GB` or `notepad.exe · PID 4312 · 24 MB`, plus ` · Administrator` when
  elevated. Icon: the image path's icon (`Target::Path`, the icon worker).
- `kill 4312` (digits only): the one process with that pid, as its own row.
- Matching: tiers exact to substring on the name and the file name without `.exe` (a keyword, −150), **no fuzzy**; ties:
  more memory first; at most **8** rows.
- `kill ` alone: the 8 programs using the most memory, **nothing selected**. Default selection otherwise: the first
  row, once the argument has 2 or more characters that are not separators (one letter selects nothing).
- While the list is on its way: the note "Reading the running programs…"; Enter does nothing.

#### 3.3.3 Ending

| Step | What happens |
|---|---|
| First Enter or click, the program has tracked windows | `Intent::EndProcesses { procs, force: false }`: `WM_CLOSE` to each tracked top-level window of those processes (`focus::close`; for a UWP app, the frame whose `CoreWindow` belongs to it). Apps ask about unsaved work as on a click on X. The row **arms**: "Asked to close. Press Enter again to end it now." The panel stays open |
| First Enter or click, no tracked window (a background or tray program) | Arms only: "Press Enter again to end it. Unsaved work is lost." |
| Second Enter or click, after the confirm delay (SL §8.3), within 3 s | `Intent::EndProcesses { procs, force: true }`: for each `(pid, creation time)`: `OpenProcess(PROCESS_TERMINATE \| PROCESS_QUERY_LIMITED_INFORMATION)`, the creation time compared (a reused pid is never ended), the deny rules checked again, `TerminateProcess(h, 1)` [V: asynchronous]. Then a new listing |
| The program exits | It is gone from the next listing; the armed row vanishes, so the next Enter is ignored (SL §8.3's existing rule) |
| A held Enter | Ignored (existing) |
| The 3 s arming ends | The row disarms; the next Enter asks to close again (harmless) and arms again |
| Menu | End (graceful) · End now (one pick forces: the menu is the confirmation, as the power menu) · Open file location |

The panel stays open after a kill so several can be ended; Esc closes it.

**Elevated programs.** A medium process cannot open them with `PROCESS_TERMINATE`, and UIPI blocks `WM_CLOSE` to their
windows [V: Windows Integrity Mechanism Design]. The row shows "Administrator", never arms; Enter shows the note
"Needs administrator: Ctrl+Shift+Enter ends it after a Windows prompt." **Ctrl+Shift+Enter** runs
`<System32>\taskkill.exe /F /PID a [/PID b …]` with the `runas` verb, hidden (`SW_HIDE`), through the existing elevated
launch (`apps::launch`, with `nShow` added). The UAC prompt is the confirmation.
**A program with both normal and elevated processes** (Chrome's helpers under a normal and an elevated start) is ended
for its normal processes by Enter and the menu (the same two steps; the tracked windows asked to close are the normal
processes' only), and the second Enter shows the note "Ended the normal processes. The administrator ones:
Ctrl+Shift+Enter, after a Windows prompt." Ctrl+Shift+Enter and the menu item "End the administrator processes" send
only its elevated processes to `taskkill`. Only a row of which **every** process is elevated shows "Needs administrator"
and never arms. The path comes from
`GetSystemDirectoryW`, never from the environment. Risk: between the listing and the prompt's approval the pid could be
reused [U: rare in seconds]; `taskkill` cannot check the creation time. Recorded in §10.

Not chosen: a `Terminate` command in the admin helper. It would end elevated processes with no prompt, and the helper's
accepted risk (`window-switching.md` §2.8: any program of the user can drive it) would grow from "bring a window to the
front" to "end any elevated program". Owner decision D3.

### 3.4 Web search (`?`)

- Row (section "Web"): "Search DuckDuckGo for “<text>”", second text "Opens in your browser". Default selection when
  there is text. `?` alone: the note "Type to search the web with DuckDuckGo in your browser", nothing selected.
- Enter or click: `Intent::OpenUrl { url }`; the shell checks the URL starts with one of the engine templates below and
  opens it with `ShellExecuteExW`, which hands it to the default browser [V: ShellExecute of a URL uses its protocol
  handler]. The panel closes; `allow_foreground` first.
- The URL is built locally (pure, `web::url(engine, text)`): the template plus the text percent-encoded as UTF-8, every
  byte outside `A–Z a–z 0–9 - . _ ~` encoded, a space as `%20`. Text is at most 256 characters (the field's limit).
- dbb makes no network request; the browser does, for the user. **No suggestions while typing: out** (they need the
  network).
- No fallback "search the web" row under a query without results: a typo and Enter must not open a browser (SL §8.5
  keeps "No results").

| `launcher.web_engine` | Name | Template [U: each engine's public search URL, checked in H8] |
|---|---|---|
| `duckduckgo` (default) | DuckDuckGo | `https://duckduckgo.com/?q=` |
| `google` | Google | `https://www.google.com/search?q=` |
| `bing` | Bing | `https://www.bing.com/search?q=` |
| `brave` | Brave Search | `https://search.brave.com/search?q=` |
| `startpage` | Startpage | `https://www.startpage.com/do/search?q=` |

Default recommendation: **DuckDuckGo**, the engine whose defaults match dbb's "nothing leaves this PC unless you ask"
stance (no account, no personalised tracking). Bing would match Windows' own Start. Owner decision D5.

### 3.5 Calculator (`=`)

`=` forces the calculator: only the calc row (SL §4.4), and a bare number is allowed (`=2024` copies 2024). An argument
that does not parse shows the note "Type an expression, for example =2^10 or =5 km in mi". The automatic calculator of
normal search is unchanged.

### 3.6 Discoverability

A **note**: one dim line, 24 px, 12 px text at 60 % (the section header's style), never selectable, painted above the
rows. `View.note: Option<Note>`:

| When | Note |
|---|---|
| Empty query, commands on | Under the Recent rows: "Type > to run · ? to search the web · kill to end a program · = to calculate" |
| `>` alone | "Run a program, folder, URL or command line. Ctrl+Shift+Enter runs it as administrator." |
| `kill` (no space yet) | Under the normal results: "kill <name> ends a program" |
| `kill ` alone | "Type a program's name. Enter asks it to close; Enter again ends it." (with the top-8 rows) |
| `?` alone | "Type to search the web with <engine> in your browser" |
| `=` alone or not parsing | "Type an expression, for example =2^10 or =5 km in mi" |
| Kill list on its way | "Reading the running programs…" |
| Enter on an elevated program or window close | "Needs administrator…" (§2.4, §3.3.3) |
| A replayed Enter on a command row | "Press Enter to run it" (§3.7) |
| Reopened after a failed run | The failure text (§3.2.4) |

The placeholder text of the field stays "Search apps, files and settings" (SL §8.1); the empty-state note is the
alternative to a longer placeholder, which would not fit 680 px at 20 px text. Owner decision D7.

### 3.7 Safety

1. **Only an explicit Enter or click acts.** Typing, selecting, completing (Tab) and new rows arriving never run, end or
   open anything. Learned picks never apply in command modes. The default selection of `>` alone, `?` alone and
   `kill ` alone is nothing.
2. **A held Enter never acts**: `Session::key` already ignores a repeated Enter (bit 30 of `WM_KEYDOWN`); this covers
   every new row, including the second Enter of a kill.
3. **The confirm delay** (SL §8.3) guards the forced kill: a double-click or a second Enter right after the first only
   arms.
4. **Type-ahead.** The hook replays the held keys with `SendInput`, each tagged `REPLAY_TAG` (SL §2.2, §2.4). The panel
   reads `GetMessageExtraInfo()` while it handles each `WM_KEYDOWN` [U: that it returns the `dwExtraInfo` of the injected
   key being handled; KEYBDINPUT's documentation points to it; H6 checks]. For a replayed Enter it calls the new
   `Session::replayed_enter` instead of `key`: on a row of kind `Command`, `Process` or `Web` (and any menu item of those
   rows) it does nothing but show the note "Press Enter to run it"; on any other row it is a normal Enter, so "Win, chr,
   Enter" typed fast still starts Chrome as today. A paste turns line breaks into spaces (SL §8.3), so no Enter comes
   from a paste.
5. **Over a fullscreen game** nothing changes: replays there go only to a panel with the foreground (SL §2.4), and rule 4
   still holds.
6. **Kill re-checks** the deny rules and the creation time at the moment of ending, never trusting the listing.
7. **Explorer** is on the deny list (`AGENTS.md` "Safety").

---

## 4. Changes to ranking, caps and recorded keys (SL §4.1)

| Item | Today | New |
|---|---|---|
| Kinds | App, Setting, ControlPanel, Place, Action, Recent, File, Calc | + `Window`, `Command`, `Process`, `Web` |
| Kind bonus | app +30, setting 0, cpl −20, place −20, action −50 | + window −30 (others not ranked against the catalog) |
| Window matching | — | name = title (folded with non-alphanumerics as spaces), keyword = app name; tiers exact to substring, no fuzzy; query ≥ 2 non-separator characters |
| Top hit | best catalog item ≥ 500 | best of catalog items and windows ≥ 500 (tie: catalog); then the top-hit rule (§2.2) |
| Section order | Calc, TopHit, Apps, Places, Settings, Actions, Files | Calc, TopHit, Apps, **Windows**, Places, Settings, Actions, Files |
| Caps | apps 6, places 3, settings 4, actions 3, files 6 | + windows **4**; kill mode: programs **8**, apps 2; run mode: 1 run row + **6** completions |
| Modes | one | `prefix::parse` picks search (as above), run, kill, web or calc; in a command mode only that mode's rows (and kill's 2 app rows) show |
| Recorded keys | `app:`, `set:`, `cpl:`, `place:` | unchanged; a window from the top-hit rule records its **app** key; `win:`, `proc:`, `pid:`, `run:`, `web:` keys never; run lines go to `"runs"` (§3.2.2) |
| Usage file | `{"version":1,"items":…,"picks":…}` | + `"runs": [..]`, at most 50 × 256 characters; version 1 |
| Latency test | ≤ 30 ms in debug over 3,000 items | the same test also with 100 windows; a new one for run mode over 3,000 program names |

Row keys: `win:<hwnd decimal>`, `proc:<lower-case image path, or file name when the path is unknown>`, `pid:<pid>`,
`run:` (the typed line), `run:h:<n>` (history line n), `run:p:<name>` (program name), `web:`.

---

## 5. Shared types (additions to SL §10)

E0 writes them; builders may refine names, not shapes.

```rust
// dbb-launcher::catalog
pub enum Kind { App, Setting, ControlPanel, Place, Action, Recent, File, Calc, Window, Command, Process, Web }

/// The web search engine (`launcher.web_engine`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Engine { #[default] DuckDuckGo, Google, Bing, Brave, Startpage }

/// One open window (built by the shell from the window model, §2.1.1).
#[derive(Clone, Debug, PartialEq)]
pub struct WinItem {
    pub hwnd: i64,
    pub title: String,           // the app name when the window has no title
    pub app: String,             // the app's display name
    pub app_key: Option<String>, // "app:<id>" of the catalog app (§2.1.2)
    pub icon: Option<Target>,
    pub place: String,           // "Monitor 2"; "" with one monitor
    pub minimized: bool,
    pub elevated: bool,
}

/// One program (its processes grouped by image) or one process (`kill <pid>`), §3.3.2.
#[derive(Clone, Debug, PartialEq)]
pub struct ProcItem {
    pub key: String,             // "proc:<image path lower-case>" or "pid:<pid>"
    pub name: String,
    pub image: String,           // "chrome.exe"
    pub path: Option<String>,
    pub procs: Vec<ProcRef>,
    pub memory: Option<u64>,     // bytes, summed
    pub windows: usize,          // tracked top-level windows of these processes
    pub elevated: bool,
}

pub struct Facts { /* … as today … */ pub windows: bool, pub commands: bool, pub engine: Engine }

// dbb-launcher::intent
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcRef { pub pid: u32, pub created: u64 /* FILETIME */ }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need { Processes, RunWords }
pub enum Intent {
    /* … as today … */
    Switch { hwnd: i64 },                              // the panel runs it in its handler (§2.4), never the link
    CloseWindow { hwnd: i64 },
    Run { line: String, admin: bool },
    ForgetRun { line: String },
    EndProcesses { procs: Vec<ProcRef>, force: bool },
    EndElevated { procs: Vec<ProcRef> },               // runas taskkill (§3.3.3)
    OpenUrl { url: String },                           // only from web::url
    Need(Need),                                        // at most once per mode entry
}

// dbb-launcher::view
pub enum Section { TopHit, Calc, Apps, Windows, Places, Settings, Actions, Files, Pinned, Recent, Run, Processes, Web }
#[derive(Clone, Debug, PartialEq)]
pub enum Note { Prefixes, KillWord, Run, Kill, Web(Engine), Calc, ReadingProcesses, NeedsAdmin,
                PressEnterToRun, RunFailed(String), EndFailed(String) }
pub struct View { /* … as today … */ pub note: Option<Note> }
```

New `Session` calls (pure; each returns an `Outcome`): `set_windows(Vec<WinItem>)`, `set_procs(Vec<ProcItem>)`,
`set_run_words(Arc<RunWords>)` (folded program names), `replayed_enter(ctrl, shift, now_ms)`,
`with_run_failure(line, note, now_ms)` (the reopen, like `with_refusal`), `end_failed(key, text)`. Run history is read
from the `Usage` the session already gets (`set_usage`).

`Nav` change: a row of kind `Process` that is not elevated arms like a power action (`needs_arming`); everything else in
`nav` stays.

`Outcome` handling in the panel (`panel/outcome.rs`): `Run`, `OpenUrl` and `EndElevated` count as launches
(`allow_foreground`, `gives_foreground`); `Switch` is taken out of the intents and run through a new port
`switch_to(hwnd)` before the close (`gives_foreground` when the ladder did not fail). `CloseWindow`, `EndProcesses`,
`ForgetRun` and `Need` keep the panel open.

---

## 6. Settings

| Key | Code default | Release default | Meaning | Settings window (page "Launcher") |
|---|---|---|---|---|
| `launcher.windows` | true | true | Windows in the search (§2) | "Search open windows". Description: "Find a window by its title or its app, and switch to it." |
| `launcher.commands` | true | true | The four prefixes (§3) | "Commands". Description: "Type > to run a command line, kill to end a program, ? to search the web in your browser, = to calculate. dbb itself sends nothing over the network." |
| `launcher.web_engine` | `duckduckgo` | `duckduckgo` | Engine of `?` | "Web search engine", a choice of the five names of §3.4; shut while `launcher.commands` is off (`when`) |
| `launcher.history` | (unchanged) | (unchanged) | Now also keeps the run history | Description becomes: "Kept on this PC, with the command lines you run. Switching it off deletes what was learned." |

- One bool per feature (D2): the user who does not want commands turns off one switch; `kill` needs a deliberate word,
  a space and two Enters, so it does not need its own switch.
- Parsing, writing, diff and clamping in `dbb-config` as for the other `launcher.*` keys; an unknown engine name loads as
  the default with one `warn` line.
- All three keys in `preset::keys::LOCAL_KEYS`.
- The shell applies a change at once (`settings_watch`): `Facts` change (`Session::set_facts`), the window list stops or
  starts being built, cached program names are dropped when commands go off.

---

## 7. Cost

| State | Windows | Commands |
|---|---|---|
| Panel closed | nothing (the tracker runs for the dock already) | nothing; the program-name cache (≤ 200 KB) and the run history stay in memory |
| Panel opens | one `refresh_titles` (≈ 0.05 ms for 50 windows) and one list | nothing until a prefix is typed |
| Typing (search) | ranking over ≤ 100 windows: tens of µs [E] | `prefix::parse`: a few character compares |
| Typing (`>`) | — | a prefix scan of ≤ 3,000 names, < 1 ms [E] |
| Entering a mode | — | `>`: at most one PATH read per 10 min (10 to 200 ms on a worker); `kill `: one listing (5 to 15 ms on a worker) |
| Frames | 1 per keystroke or data change (SL §8.2.3) | the same |

No hook, no thread that waits, no timer is added. Workers are spawned per request and end.

---

## 8. Failure handling

| Failure | What the user gets |
|---|---|
| The window to switch to is gone | Nothing happens beyond the panel closing; one `info` line from the ladder |
| Switch refused by Windows (elevated window, helper off) | The ladder's existing fallbacks; one `info` line |
| `WM_CLOSE` refused (elevated) | The action is disabled up front; a refused post anyway is one `debug` line |
| Run fails | §3.2.4 |
| Program list worker cannot start or fails | Note "Could not read the running programs." (as `EndFailed`); one `warn` line; the next entry into kill mode tries again |
| `TerminateProcess` refused (access denied, protected) | The row stays after the new listing, note "Windows refused to end <name>." (`EndFailed`); one `info` line naming the image file only |
| Creation time differs (pid reused) | That pid is skipped silently; the new listing shows the truth |
| `taskkill` declined at the UAC prompt | Nothing |
| PATH read fails or a folder is slow | That folder is skipped; history completions still work |
| Browser fails to open (no handler) | One `warn` line; nothing on screen (the panel is closed) |
| History file damaged | SL §4.1's rules; runs start empty |

---

## 9. Work packages

Rules of SL §11.0 apply (worktree per package, branch from the integration branch, `cargo test -p` and `cargo clippy -p`
on the crates touched, `tools\style\check.ps1` on the files touched, commit with `git commit -- <paths>`). Tests marked
**[P]** are pure (no Windows call, run anywhere); **[L]** are live tests on the build PC that open no window, move no
mouse and end only processes the test itself started.

| Wave | Package | Crate | Size |
|---|---|---|---|
| 0 | E0 shared types | dbb-launcher | S, ~180 lines |
| 1 | E1 pure helpers | dbb-launcher (new files only) | M, ~550 |
| 1 | E2 process and run reads | dbb-win | M, ~450 |
| 1 | E3 settings | dbb-config, dbb-settings | S, ~200 |
| 2 | E4 session integration | dbb-launcher | M to L, ~600 |
| 2 | E5 shell sources and actions | dbb-shell | L, ~700 |
| 3 | E6 panel, wiring, credits | dbb-shell, `CREDITS.md` | M, ~400 |

### E0 shared types (wave 0)

Files: `dbb-launcher/src/{catalog,intent,view}.rs` and their tests; the arms the new variants need in
`rank.rs` (`kind_bonus`), `results.rs` (`section_of`), `session/act.rs` (`act_row`), `session/menu.rs`, so the crate
compiles with the new kinds doing nothing yet; `Facts` users in the session tests (`..Default::default()` where
possible).

Acceptance: `cargo test -p dbb-launcher` green with no behaviour change [P]; the types of §5 exist with doc comments.

### E1 pure helpers (wave 1)

New files, each with a sibling test file: `prefix.rs`, `web.rs`, `run.rs` (split, completions, `RunWords`),
`procs.rs` (rank, memory text, default selection rule), `windows.rs` (`fold_title`, `rank_windows`, detail text, the
top-hit rule as a pure function over ranked entries and windows); `usage.rs` gains `runs` (record, forget, caps, JSON);
`lib.rs`.

Acceptance [P]:
- `prefix`: `>x`, `＞x`, `?x`, `=1+1`, `kill x`, `KILL\tx`, `kill` alone (search), `killer` (search), ` >x` (search), `c++`
  (search), `what?` (search), commands off → always search.
- `web`: each engine's URL; `a b&c=d/é` encodes to `a%20b%26c%3Dd%2F%C3%A9`; `is_search_url` refuses `http://`, `file:`,
  another host, a template with extra text.
- `run::split` with a fake `exists`: quoted path with arguments, unquoted existing path with spaces, `https://x y`,
  `shell:startup`, `ms-settings:display`, `C:\x y.txt` not existing (splits), `notepad a.txt`, empty line, a line of
  spaces.
- completions: history prefix first, newest first, case-insensitive, capped at 3; program names only before the first
  space; total ≤ 6; `>` alone gives the 6 newest.
- `procs`: grouping by path; `kill 4312`; no fuzzy; ties by memory; cap 8; `kill ` alone → top 8 by memory, no default;
  one letter → no default; memory text with `,` decimal.
- `windows`: "#general | Server - Discord" matches "general" at prefix tier; one-letter query gives none; no fuzzy;
  the "discord" table of §2.2 row by row (running / not running); the top-hit window is not repeated in the section;
  cap 4.
- `usage`: runs round-trip; 51st line drops the oldest; duplicate moves to the end; a line over 256 characters is not
  recorded; a version-1 file without `runs` loads; an old reader's view (no `runs`) is unchanged.

### E2 dbb-win: process listing and run reads (wave 1)

New `dbb-win/src/process/{mod.rs, deny.rs, tests.rs}` and `run.rs` (+ `run/tests.rs`); `lib.rs`; new `windows` crate
features in the root `Cargo.toml` `[workspace.dependencies]` if missing (`Win32_System_Diagnostics_ToolHelp`,
`Win32_System_ProcessStatus`, `Win32_Storage_FileSystem` for version info).

API:
```rust
pub struct ProcInfo { pub pid: u32, pub created: u64, pub image: String, pub path: Option<String>,
                      pub description: Option<String>, pub memory: Option<u64>, pub elevated: bool }
pub fn list() -> Vec<ProcInfo>;                         // this session, deny rules applied
pub fn end(pid: u32, created: u64) -> Result<(), EndError>;   // rules re-checked
pub enum EndError { Gone, Denied, AccessDenied, Other(u32) }
pub fn is_denied(image: &str) -> bool;                  // the §3.3.1 name list (pure)
// run.rs
pub fn expand_env(s: &str) -> String;
pub fn exists(path: &str) -> bool;
pub fn program_names(path_var: &str, pathext: &str) -> Vec<String>;
pub fn app_paths() -> Vec<String>;
pub fn profile_dir() -> Option<String>;
pub fn system_dir() -> Option<String>;
```

Acceptance:
- [P] `is_denied` for every name of §3.3.1 in mixed case; `notepad.exe`, `chrome.exe` allowed.
- [L] `list()` holds no pid 0 or 4, no `explorer.exe`, `csrss.exe`, `winlogon.exe`, no process of another session, not the
  test's own pid; prints the count, the time taken, and whether `PrivateWorkingSetSize` was read (settles the [U] of
  §3.3.1).
- [L] the test starts its own hidden child (`ping -n 30 127.0.0.1` with `CREATE_NO_WINDOW`), finds it in `list()`, calls
  `end` with a wrong creation time (refused, child alive), then the right one (child gone within 2 s, waited on its
  handle, not polled). Never any other process.
- [L] `program_names` over the real PATH: contains `notepad`, `cmd`; no `.dll`; prints the count and time.
- [P/L] `expand_env("%windir%")` is the Windows directory.

### E3 settings (wave 1)

Files: `dbb-config/src/launcher.rs`, `json/{mod,write}.rs` (+ `json/diff.rs` if needed), `preset/keys.rs`, the release
defaults file, their tests; `dbb-settings/src/rows/{table,access}.rs` and `rows/tests/launcher.rs`.

Acceptance [P]: defaults of §6 (code and release); JSON round trip; unknown engine → default + warning; diff names each
key; the three keys are local; the settings rows exist with the texts of §6 and the engine row is shut while commands
are off.

### E4 session integration (wave 2, after E0 and E1)

Files: `dbb-launcher/src/{rank,results,nav,layout}.rs`, `session/` (new `session/modes.rs`, `session/windows.rs` for the
setters, so `mod.rs` stays under 450), their tests. `layout.rs` is at 458 lines: the note's geometry goes into
`layout/note.rs` (a pure move of whatever the split needs first).

Acceptance [P], one test each:
- window search end to end: `set_windows` then "discord" (running and not) gives the rows of §2.2; Enter on the top-hit
  window → `[Picked{app key}, Switch]` and close; Shift+Enter → `Open` of the app; Ctrl+W → `CloseWindow`, panel open;
  elevated window → Ctrl+W gives the note and no intent.
- `set_windows` while open keeps the selection on its row (`rows_changed`); a vanished selected window moves it.
- run: `>notepad` Enter → `Run{admin:false}` + close; Ctrl+Shift+Enter → `Run{admin:true}`; `>` alone selects nothing
  and Enter emits nothing; Tab on a completion fills the field; `Need(RunWords)` emitted once per entry into run mode,
  also when the session holds names (the shell's cache decides about the age).
- kill: first Enter on a row with windows → `EndProcesses{force:false}` + armed; Enter before the confirm delay → nothing;
  after → `EndProcesses{force:true}`; repeated Enter → nothing; no-window row arms without an intent; elevated row:
  Enter → note only, Ctrl+Shift+Enter → `EndElevated`; the armed row vanishing after `set_procs` → next Enter ignored;
  "kill it" shows the "Kill It With Fire" app row unselected.
- web: `?a b` Enter → `OpenUrl` with the encoded URL; `?` alone selects nothing.
- `=`: `=2024` copies; `=x` shows the note.
- **type-ahead**: `replayed_enter` on a Run, Process and Web row emits nothing and sets `PressEnterToRun`; on an app row
  it opens as `key(Enter)` does.
- notes: each row of §3.6's table.
- commands off: `>x` searches; windows off: no Windows section and no top-hit rule.
- latency: the debug ranking test with 3,000 entries + 100 windows stays under 30 ms; run mode over 3,000 names too.

### E5 shell sources and actions (wave 2, after E0, E1, E2)

Files (new): `dbb-shell/src/launcher/windows.rs` (+tests: the list from a fake model, the app link of §2.1.2 with fake
catalogs, `place` numbering, empty-title rule), `launcher/commands/{mod.rs, run.rs, procs.rs, words.rs}` (+tests).
Changed: `launcher/act.rs` and `act/real.rs` (the new intents; `Runner` gains `run_line`, `open_url`, `close_window`,
`end_processes`, `end_elevated`), `launcher/sources/{mod.rs, system.rs}` (`Msg::Procs`, `Msg::Ended`, `Msg::RunWords`,
`Msg::Ran`; `Os` gains the three readers), `launcher/history.rs` (runs, written with the picks),
`launcher/receive.rs`, `apps/launch.rs` (`run_line` with folder and `nShow`, `Result<(), u32>`).

Acceptance (all with the fake `Os` and `Runner` of `launcher/testutil.rs`, [P] in the sense that nothing real runs):
- each new intent reaches the right `Runner` call; `OpenUrl` with a non-template URL is refused; `EndElevated` builds
  `taskkill.exe /F /PID a /PID b` with the System32 path from the fake.
- a run's `Ok` records the line (history on), `Err(2)` gives `AppRequest::RunFailed` with the note, `Err(1223)` gives
  nothing, history off records nothing.
- the process join: a group's `windows` count and name come from the fake model; a UWP frame counts for its content
  process.
- `Need(RunWords)` starts one read; a second while one runs starts none; a list younger than 10 minutes is reused;
  `environment_changed()` drops it.
- the mailbox drops a stale process list (token) like the other workers.
- `launcher/mod.rs` stays under 500 lines (the new state lives in `windows.rs` and `commands/`).

### E6 panel, wiring, credits (wave 3)

Files: `launcher/panel/{events.rs, outcome.rs, ports.rs, paint/list.rs, texts.rs}` (+tests), `launcher/mod.rs` (only
the calls into the new modules), `app/launch.rs` (`RunFailed` reopen, the window list at open and on tracker turns
while open), `app/proc.rs` (`WM_SETTINGCHANGE "Environment"` → `commands::words::environment_changed`), `CREDITS.md`.

Acceptance:
- [P] events: a `WM_KEYDOWN` Enter with the fake `replayed` port true calls `replayed_enter`; false calls `key`.
- [P] outcome: `Switch` calls the `switch_to` port before the close and sets `gives_foreground`; it never reaches the
  link; `Run`/`OpenUrl`/`EndElevated` call `allow_foreground`.
- [P] paint: window, process, run and web rows and the note line lay out in the existing row heights (snapshot of the
  layout values, not pixels).
- [P] app: `RunFailed` reopens only with no input since the Enter; with input, it logs.
- `CREDITS.md`: the entries of §11.
- No desktop test by the agent (SL §11.0); the owner's checks follow.

### Owner's hand checks (after E6, once, owner present)

| # | Check |
|---|---|
| H1 | Minimise Notepad; type "notepad"'s window title words; Enter: it comes back restored and focused. Two monitors: the row says the right monitor |
| H2 | "discord" with Discord closed: the app is the top hit. Started: its window is the top hit, Enter switches; the Apps row still starts it. Same for Chrome, Terminal, Settings, Explorer (link of §2.1.2) |
| H3 | Task Manager open (elevated): its row says "Administrator"; Enter switches with `apps.admin_windows` on, and does what Windows allows with it off; Ctrl+W shows "Needs administrator" |
| H4 | Notepad with unsaved text: Ctrl+W on its row → panel stays, the save dialog appears behind; Enter on the row brings the dialog up |
| H5 | `>cmd` opens in the profile folder; `>%appdata%`, `>shell:startup`, `>ms-settings:display`, `>https://example.com`, `>"C:\Windows\notepad.exe" x.txt`, `>notepad x.txt`; Ctrl+Shift+Enter on `>cmd` shows UAC and an admin console; `>nosuchthing` reopens with "Windows cannot find"; Cancel at UAC does nothing |
| H6 | Win, type `>notepad`, Enter in one fast burst: the panel shows "Press Enter to run it" and Notepad does **not** start; Enter again starts it. Win, "chr", Enter fast still starts Chrome |
| H7 | `kill notepad` (Notepad with unsaved text): Enter → the save prompt; Enter again within 600 ms → nothing; after → Notepad ends. Holding Enter does nothing. `kill ` lists the top memory users with nothing selected. `kill explorer`, `kill csrss`, `kill dbb` list nothing. An elevated program: "Needs administrator"; Ctrl+Shift+Enter → UAC → it ends |
| H8 | `?hello world` opens the default browser on DuckDuckGo with the query; each engine in the settings opens its own results page |
| H9 | Settings: commands off → `>x` is a search; windows off → no Windows section |
| H10 | After using all of it, close the panel; Process Explorer shows no new dbb-shell thread and no CPU after 10 s |

---

## 10. Risks and open questions

### Risks

| Risk | Mitigation |
|---|---|
| A window's identity does not match its catalog app (launcher stubs, Electron apps) | Second link rule by display name (§2.1.2); H2; without a link the window still shows in the Windows section |
| `GetMessageExtraInfo` does not carry `REPLAY_TAG` for the handled key [U] | H6 settles it. Fallback if it fails: the hook already knows when it replays; it can post "replay ends at tick T" with the `FLUSH`, and the panel treats an Enter whose message time is ≤ T as replayed |
| The PID of an elevated program is reused between the listing and the UAC approval (`taskkill` has no creation-time check) | Rare [U]; the prompt names `taskkill`, not the program. D3 lets the owner choose "needs admin" only instead |
| dbb-shell's environment is stale after a PATH change (affects Run and every launch) | Out of scope here; a follow-up can rebuild the process environment from the registry on `WM_SETTINGCHANGE "Environment"` (`CreateEnvironmentBlock` [V]) |
| Command lines in the history may hold secrets | Only lines that started; `launcher.history` off deletes them; never logged; the settings text says so |
| `WM_CLOSE` to a console window ends its shell at once (no prompt) | Same as clicking its X; the user asked for the close |
| A user program named like a denied system process is hidden from `kill` | Task Manager remains; the list is short and fixed |
| The PATH read on a slow disk delays completions | Worker only, history completions first, remote drives skipped |

### Decisions for the owner

**Answered (owner, 2026-12-10):** every recommendation is taken (D1–D9; D5 DuckDuckGo).

| # | Question | Recommendation |
|---|---|---|
| D1 | Windows against apps: separate "Windows" section with the top-hit rule, or app rows with window sub-rows? | **Separate section + top-hit rule** (§2.2) |
| D2 | Settings: one `launcher.commands` bool, or one per command (`run`, `kill`, `web`)? | **One bool** for commands, one for windows |
| D3 | Elevated programs in `kill`: (a) "Needs administrator" only; (b) plus Ctrl+Shift+Enter → UAC `taskkill`; (c) a new `Terminate` command in the admin helper | **(b)**. (c) widens the helper's accepted risk to ending elevated programs with no prompt |
| D4 | Closing elevated windows: disabled in v1, or a new `Close` command in the admin helper (protocol version 5)? | **Disabled in v1** (helper unchanged) |
| D5 | Default web engine | **DuckDuckGo** (Bing would match Windows) |
| D6 | Kill rows: one per program (grouped), or one per process? | **One per program**, plus `kill <pid>` for one process |
| D7 | Empty-state hint: a note line under Recent, or nothing (the placeholder stays)? | **The note line** |
| D8 | The prefix for ending programs: the word `kill ` or a symbol (`!`)? | **`kill `**, with the app rows of §3.1 against the "Kill …" collision |
| D9 | Not in v1: live thumbnail, move to this monitor, other virtual desktops, every browser tab, web suggestions, a web fallback row, importing Win+R's history. Agree? | **Agree** |

---

## 11. Sources and credits

Microsoft Learn [V]: InternalGetWindowText; SetWinEventHook and `EVENT_OBJECT_NAMECHANGE`; Windows Integrity Mechanism
Design (UIPI); DwmRegisterThumbnail; IVirtualDesktopManager; ShellExecuteExW and SHELLEXECUTEINFOW
(`SEE_MASK_FLAG_NO_UI`, `SEE_MASK_NOASYNC`, `runas`); Application Registration (App Paths); ExpandEnvironmentStringsW;
Naming Files, Paths, and Namespaces (reserved characters); GetDriveTypeW; CreateToolhelp32Snapshot, Process32FirstW;
ProcessIdToSessionId; OpenProcess and process access rights; QueryFullProcessImageNameW; GetProcessTimes;
IsProcessCritical; GetProcessMemoryInfo and PROCESS_MEMORY_COUNTERS_EX2; TerminateProcess; GetFileVersionInfoW;
GetMessageExtraInfo and KEYBDINPUT; CreateEnvironmentBlock; the PowerToys Run documentation
(learn.microsoft.com/windows/powertoys/run).

For `CREDITS.md` (behaviour only, described in our own words; no code was read or copied):

- **PowerToys Run** (Microsoft, MIT): one-character "activation commands" at the start of the query that switch the
  launcher to one source, the warning that such characters must not collide with paths and arithmetic, and hints of the
  available prefixes when the box is empty. Its Window Walker searches open windows by title and by the owning
  process's name, and closes them.
- **Flow Launcher** (MIT) Process Killer plugin: the word `kill` as the keyword for ending processes, offering one action
  for every instance of the same program, and listing again after a kill.
- **Windows' Run dialog (Win+R)**: the command-line semantics the `>` mode copies: environment variables, a quoted or
  unquoted program path, URLs and `shell:` folders, Ctrl+Shift+Enter to run as administrator, a list of past commands.
- **Task Manager**: the "Memory" figure (private working set) shown per program, and ending a program as a group.
