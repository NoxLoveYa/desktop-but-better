# tab-probe

Read-only spike (2026-12-06). Question: how can the top bar show a browser's **active tab title** after the app name,
event-driven, for Arc (window title is just "Arc") and Dia; and do Chrome, Edge and Firefox already work through the
window title?

Only reads and listens: no input, no focus, no clicks, no window changes. Prints UIA structure and the name of the
active tab only; tab lists are never printed.

```
cargo build -p tab-probe
tab-probe title <exe>                                   window class and masked title tail
tab-probe tree  <exe>                                   UIA structure; TREE_PRINT=9 prints nodes down to depth 9
tab-probe find  <exe>                                   cold / warm time to find the active tab
tab-probe watch <exe> [baseline_s idle_s user_s]        events + idle cost; the last phase logs while you use the app
tab-probe watch desktop 0 <secs>                        same handlers on the desktop root (proves the plumbing)
tab-probe sweep <exe> <secs> [poll_s]                   every WinEvent + wide UIA subscription, correlated with real tab changes
tab-probe report <log>                                  the sweep report from a log file (also for a run that crashed)
tab-probe docs <exe>                                    every Document and webContentsHost: path, offscreen, rect, name len + hash
tab-probe hooktest <exe|all> [secs]                     count WinEvents the sweep's hook thread receives (no input)
```

```
tab-probe winui <exe> [--title-hash <hex>|--title <text>]   native (WinUI) layer only; never enters the web contents
tab-probe winui-watch <exe> <secs> [--title-hash <hex>]     Name + structure events on the sidebar and toolbar scopes only
```

### `winui` and `winui-watch`: reading the title without touching the web contents (2026-12-07)

**Why.** The shell's tab-title watcher reads `Document[RootWebArea].Name` under `Chrome_RenderWidgetHostHWND` and
subscribes (Name, StructureChanged, `TreeScope_Subtree`) on the whole Arc window, web contents included. On 2026-12-07
Arc crashed when the owner selected a YouTube tab while another YouTube video was playing; with dbb closed it did not.
The watcher is off since 2882d0f.

**Hypothesis.** Any UIA client that reads or subscribes inside the web contents makes Chromium switch on full renderer
accessibility, which is known to be crash-prone on media pages. Arc's own UI is WinUI in the browser process and is
reachable without that: in the first spike, tab switches and navigations raised Name changes on `Text[TextBlock]` and
`Pane[ScrollViewer]` there, with no noise at idle. So some native element may carry the active title (a toolbar or
title text, or a sidebar item marked by a state other than `IsSelected`). These two modes look for it.

- `winui <exe>`: a control-view `TreeWalker` (no `FindAll`) that **stops at any element whose AutomationId is
  `webContentsHost` or whose ClassName is `Chrome_RenderWidgetHostHWND`**. It navigates with a cache request of type,
  class and id only and fetches the rest after the stop check, so a stop element is printed and nothing else of it is
  read. Per element: depth, ControlType, ClassName, AutomationId, Name (length + 4-hex hash, `31#a1b2`, `-` when empty),
  IsOffscreen, HasKeyboardFocus, IsKeyboardFocusable, IsEnabled, ItemStatus and HelpText (hash), LegacyIAccessible state
  and role, SelectionItem (`IsSelected`, read through the typed `IUIAutomationSelectionItemPattern` getter) and Toggle
  (typed getter) support, BoundingRectangle. No VARIANT is read or dropped anywhere in the mode; no event subscription.
  Then a summary: counts per ControlType, ClassName and depth, the `winui-watch` scopes, and the 20 elements most likely to
  hold a title (score: name, ItemStatus or HelpText hash equals the title hash +100; text-like, visible, ItemStatus or
  HelpText set, keyboard focus, `IsSelected`, toggled, **odd one out**: the only element of its parent's same-type,
  same-class siblings, at least 3, with its combination of states).
- `--title-hash <hex>` marks every element whose Name, ItemStatus or HelpText has that hash. The hash is the one `sweep` and
  `docs` print (`hash=a1b2`): Rust's `DefaultHasher` over the string, cut to 16 bits, so it is not reproducible outside
  this tool. `--title <text>` hashes `text` the same way, for a title read elsewhere.
- `winui-watch <exe> <secs>`: Name (the shell's hand-written `prop_handler`, never the generated shim) and
  StructureChanged, `TreeScope_Subtree`, **only on the scopes `winui` lists as watch targets**: the lowest common ancestor
  of the `sidebarAllTabList` elements' parents, and the toolbar's (`contentToolbar*` ids and ToolBar controls). If such a
  common ancestor would contain `webContentsHost` (here it does: the toolbar row shares a parent with it), the scopes are
  that parent's clean children instead. A scope that contains a stop is never subscribed (the run refuses). Never the
  window. Per event: seconds since start, kind, sender `Type[class|id]`, name length and hash, `<== TITLE HASH` on a match;
  counts per kind and sender at the end. No input is sent.

The "shown tab" in `sweep` and `watch` is the `Document` that is not offscreen with the largest area inside the window's
client rect (`docs.rs`), not `FindFirst(Document)`. On the owner's Arc (2026-12-06) there is exactly one Document, under
`Custom > Pane[Chrome_RenderWidgetHostHWND] ` (no parent in the control view; the raw view reaches the hosting `Custom`).

`sweep` appends one flushed line per event and per real tab change to `spikes/tab-probe/out/sweep-<UTC time>.log`
(git-ignored; timestamps, kinds and ids only, no names), so a crash keeps everything up to it. The path is printed at
the start. A log without a final `Z` line is a run that died; `report` then takes the last record as its end.

### `sweep`: which signal does a tab switch emit?

The first `watch` run (owner switching tabs for 150 s) saw 0 name, structure, selection or WinEvent events from Arc.
That subscription was: UIA Name-changed, ElementSelected and StructureChanged on the **biggest top-level Arc window,
`TreeScope_Subtree`**; UIA focus changed (global, filtered to Arc's pid in the handler); WinEvent hooks for
`EVENT_OBJECT_NAMECHANGE` and `EVENT_OBJECT_SELECTION` only, on the pid of that window only (the other Arc processes
were not hooked). So the UIA scope was not narrow; the event set and the pid filter were.

`sweep` widens all of it, read-only (no input, no focus, no invoke):

```
cargo build -p tab-probe
tab-probe sweep arc 120          120 s, document re-read every 2 s
tab-probe sweep arc 120 1        re-read every 1 s (tighter timing of a change)
```

Start it, then switch tabs a few times (also a few quiet stretches without touching Arc, and some scrolling or
navigation inside a tab, to see the noise). It records, with a timestamp each:

1. **Every WinEvent** (`EVENT_MIN..=EVENT_MAX`, out of context, skip own process) from **every Arc process** (one hook
   per pid, a superset of "Arc's pid", in case the web content's accessibility lives in another process than the
   window). Location and value changes are kept and counted.
2. **UIA handlers on the top-level window, `TreeScope_Subtree`:** StructureChanged; PropertyChanged for Name,
   AutomationId, IsOffscreen, BoundingRectangle, ToggleState, IsSelected, Selection and Value; the
   `Selection_Invalidated` and `LayoutInvalidated` automation events; focus changes (global handler, stored only for
   Arc's pid). Cache request with ControlType, ClassName, AutomationId and ProcessId only, `AutomationElementMode_None`;
   the handlers read those four cached values and never a VARIANT, so no `IsSelected` read.
3. **Ground truth:** every `poll_s` seconds (default 2) it finds the active `Document` again (a held reference could
   point to a hidden tab's document) and compares its Name. A change is printed live as length and 4-char hash
   (`len=31 hash=a1b2`), never the text, and whether UIA `CompareElements` says the Document element was replaced.
   This polling is for this spike only. The real change happened somewhere between the previous read and the one that
   saw it, so each change gets a window of (previous read - 0.5 s, this read + 0.5 s).

Output, in order: events per family; WinEvents by event id with their top object ids and window class (class
`@pidN` = a window of another Arc process); the most frequent kinds (the noise); per change, the kinds inside its
window, rarest first, with the offset of the first one from the read; a **candidates** table: kinds that appear
in the most change windows, with their count inside and outside the windows and the outside rate per minute. A
`*` marks a kind present in every window. A signal worth building on is `*` with an outside rate near 0. Last, the
cost line, as in `watch`: Arc CPU, probe CPU and cycles for the whole run (this includes the re-reads: their count
and the time spent in them are printed too).

Details of a UIA event are `Type[class|automationId]` (AutomationId masked and cut to 24 chars); a name is never read
or printed.

To capture a tab switch, run `tab-probe watch arc 10 20 60` and switch tabs a few times (also navigate within a
tab, and scroll a page) during the last phase. The output groups events into bursts (one burst is roughly one action)
with per-source counts and first-event offsets.

## Results (Arc, WinUI 3 shell + Chromium, run on the owner's PC)

Machine state: Arc 19 to 20 processes, one top-level window, class `WinUIDesktopWin32WindowClass`, window title
`Arc` (3 chars). Dia, Chrome, Edge and Firefox were **not running** (the probe never starts an app).

### 1. Where the active tab is

Arc exposes **no selected tab**. The sidebar tabs are `Text[TextBlock]` under `Group[sidebarAllTabList]` with no
SelectionItem pattern (`IsSelectionItemPatternAvailable` false on every node printed down to depth 9), so there is no `TabItem` or `ListItem` with
`IsSelected`. The only `IsSelected` hit in the whole tree is a `TabItem` of the **web page** (a YouTube chip,
`TabItem[ytChipShapeButtonReset]`): a trap, it is page content.

The active tab's title is the `Name` of the page's web document:

```
Window[WinUIDesktopWin32WindowClass]                           depth 0  (Name = "Arc")
 > Pane[Microsoft.UI.Content.DesktopChildSiteBridge]           1
 > Pane[InputSiteWindowClass]                                  2
 > Group[NamedContainerAutomationPeer | AutomationId=webContentsHost]   3
 > Pane[WindowlessContentsControlAutomationPeer]               4
 > Document[AutomationId=RootWebArea]                          5   Name = "<page title> - YouTube"
```

Shortest stable path: `AutomationId == "webContentsHost"`, then its `Document` descendant (ControlType Document,
depth 5 from the window). `FindFirst(Descendants, ControlType == Document)` from the window root also finds it
first, because the sidebar and toolbar have no Document.

Not proven: that the document Name equals the sidebar's own label for the active tab. The sidebar Text nodes had no
exact match and no prefix relation with the document Name (0 of 29), so Arc's sidebar label can differ from the page
title (renamed tab, pinned tab, or a different string). The document Name is the page's `<title>`, which is what
Chrome would put in its window title. Arc's sidebar entry for the active tab was not identified.

Other structure worth knowing: the whole tree is 462 nodes at depth up to 13 (YouTube watch page); 276 to 295 ms
for a full control-view walk with a cache request (diagnostic only, never done per event). Sidebar:
`Group[sidebarContainer] > Pane[ScrollViewer] > Group[sidebarAllTabList] > Pane[PART_ScrollPresenter]`, one list per
space, with `Text[sidebarSpaceName]` headers. Toolbar buttons have AutomationIds `mainMenuButton`,
`sidebarToggleButton`, `Site Control Center`, `contentToolbarTranslateB...`.

### 2. Cost of the first read

Client-side `CUIAutomation` (MTA), cache request with ControlType, ClassName, AutomationId, Name, ProcessId,
IsSelected; 2 runs, each in a fresh process:

| step | cold | warm (median of 5) |
|---|---|---|
| `ElementFromHandleBuildCache` (first UIA call on the window) | 9.4 and 9.5 ms (14.2 on the very first run, which also made Chromium build its tree) | n/a |
| `FindFirstBuildCache(Descendants, ControlType == Document)` | 17.4 / 17.9 ms | 17.5 / 18.1 ms |
| `AutomationId == webContentsHost`, then Document below it | 22.8 / 17.6 ms | 18.4 / 18.3 ms |
| `FindFirstBuildCache(Descendants, IsSelected && TabItem)` (wrong element, for comparison) | 20.8 / 22.3 ms | 21.5 / 21.3 ms |
| `CurrentName` on a held Document reference | n/a | 0.04 to 0.08 ms median, 0.13 ms max |

So a lookup costs about 18 ms (one cross-process search, page size dependent); reading the Name from a held
reference costs under 0.1 ms. Scoping the search by AutomationId did not help (the search is dominated by the
cross-process round trip, not by the subtree size).

### 3 and 4. Events on a tab switch, and on title changes within a tab

**Not measured: unknown.** During about 5 min of watching (baseline + idle + user phases, 2 runs) the owner did not switch
tabs, navigate, or scroll in Arc: the document Name stayed the same across the whole session, and the subscription
saw **0 events** from Arc from either source (UIA SelectionItem.ElementSelected, UIA property Name changed, UIA
focus changed filtered to Arc, UIA structure changed, WinEvents `EVENT_OBJECT_NAMECHANGE` and
`EVENT_OBJECT_SELECTION` filtered to Arc's pid). No tab switch burst was captured. Run the command above while
switching tabs to fill this in. What the data already shows:

- The plumbing works. `watch desktop` with the same handlers (Name changed, focus changed, ElementSelected on the
  desktop root) delivered 36 to 62 Name events per 6 to 8 s (the taskbar tray buttons) and focus events.
- The `Sel` handler was never exercised: Arc has nothing that raises `ElementSelected` for tabs (no SelectionItem
  on tabs), so that event is **not a candidate for Arc**.
- Candidates left to measure: `PropertyChanged(Name)` on the Document (expected to fire on tab switch if the
  `webContentsHost` keeps one Document, or `StructureChanged` on `webContentsHost` if each tab has its own
  Document) and `FocusChanged` (global, noisy: every focus change in any process calls the handler).

### 5. Cost at idle

Subscription on the Arc window root (subtree scope) for Name, ElementSelected, structure and global focus, plus two
WinEvent hooks (NAMECHANGE, SELECTION; pid filter, out of context), Arc idle (YouTube tab open, no input), single
runs:

| phase | Arc CPU (all Arc processes) | probe CPU | probe cycles | callbacks |
|---|---|---|---|---|
| baseline, no subscription, 20 s | 485 ms | 0 ms | 2.2 M | 0 |
| subscribed idle, 30 s | 1078 ms | 0 ms | 7.4 M | 0 |
| subscribed, 120 s (nobody touching Arc) | 3595 ms | 16 ms | 34 M | 0 |
| (earlier run) baseline 30 s / idle 30 s / 90 s | 1361 / 1078 / 2609 ms | 0 / 16 / 15 ms | 2.3 / 22.7 / 21.6 M | 0 / 0 |

Arc's own CPU varies 24 to 45 ms/s between runs with no relation to the subscription (baseline was the highest in
one run, the lowest in the other), so the subscription cost on Arc's side is **below the measurement noise**. The
probe's own cost: 0 to 16 ms CPU (the timer tick is 15.6 ms) over 30 to 120 s, about 0.3 M cycles/s, 0 wakes at idle.
Caveat: a UIA client makes Chromium turn its accessibility tree on; the baseline phase ran after earlier probe runs had
already done so (Chromium may keep it on while any client is registered). The "no UIA client at all" baseline of Arc
was not measured, and the page-side cost of accessibility on a busy page is unknown.

### 6. Chrome, Edge, Firefox

**Not verified: none was running** and the spike never starts an app. `tab-probe title chrome|msedge|firefox` prints
the class and the masked tail. From Microsoft and browser documentation (not measured here): Chrome sets the
window text to `<tab title> - Google Chrome`, Edge to `<tab title> and N more pages - <profile> - Microsoft Edge`,
Firefox to `<tab title> — Mozilla Firefox`, and the window text changes with the active tab, which raises
`EVENT_OBJECT_NAMECHANGE` on the top-level window; the shell's per-thread NAMECHANGE hook
(`crates/dbb-shell/src/apps/hook`) already handles that. Confirm by running `tab-probe title <exe>` with each browser
open.

## Pitfall found in the binding

**The property-changed handler of `windows` 0.62.2 frees UIA's VARIANT (heap corruption, exit code 0xC0000374).** The
generated shim of `IUIAutomationPropertyChangedEventHandler` (`windows-0.62.2/src/Windows/Win32/UI/Accessibility/mod.rs`,
`HandlePropertyChangedEvent`, line 14138) declares `newvalue` as an owned `VARIANT` by value and passes our handler
`&newvalue`; when the handler returns, the shim drops it (`VariantClear`). That VARIANT is a shallow copy of UIA's own,
so the BSTR (Name), SAFEARRAY (BoundingRectangle, Selection) or interface (Selection) it holds is freed twice. Any
handler, even one that never touches the parameter, is affected: the crash comes from the binding, not from what the
handler reads. Measured: the version before the fix died with 0xC0000374 in 4 of 4 parallel `watch desktop 0 20` runs
(about 160 Name events each, nothing read from the VARIANT); with the fix, 4 of 4 and 3 of 3 runs finished. (The
earlier 1-in-4 crash that was blamed on a `GetCachedPropertyValue(IsSelected)` read was this same bug: the run rate
depends on the event count.)

Fix used here (`prop_handler.rs`): a hand-written COM object for that one interface, with a `ManuallyDrop<VARIANT>`
parameter in its vtable (same ABI as the by-value one), so nothing drops or reads UIA's VARIANT. (The first workaround,
`disown`, overwrote the shim's copy with `VT_EMPTY` through the shim's `&VARIANT`: it worked in 7 of 7 runs but is
undefined behaviour, and a release build with fat LTO may optimise it away.) The real shell has the same object
(`crates/dbb-shell/src/apps/tab_title/uia/prop_handler.rs`). The structure, automation-event and focus shims take only borrowed or raw arguments
(`Ref<IUIAutomationElement>`, `*const SAFEARRAY`) and are not affected. Handlers still read only `CachedControlType`,
`CachedClassName`, `CachedName`, `CachedAutomationId`, `CachedProcessId`. (`tree` and `find` do read IsSelected with live
full-mode elements without a crash; not proven safe.)

`#[implement]` needs `windows-core` as a direct dependency; the property-changed handler also needs the `windows`
feature `Win32_System_Ole` (added to the root `Cargo.toml`).

## Recommended design

1. **Element**: the `Document` below `AutomationId == "webContentsHost"` of the front Arc window (ControlType
   Document, depth 5). Its `Name` is the active tab title. Do not use `TabItem` or `ListItem` + `IsSelected`: Arc has
   none for its tabs, and the page's own TabItems (chips) would match.
2. **Events**: on `PropertyChanged(Name)` and `StructureChanged` under `webContentsHost` (subtree scope, snapshot
   cache request, handlers read cached values only): after each event, debounced about 50 ms, re-find the Document and
   read its Name (about 18 ms, off the UI thread). Not decided by a measurement: confirm the tab-switch burst before
   building (README section 3 and 4 is empty).
3. **Scope**: subscribe only while Arc is the front app (the existing foreground hook), remove the handlers
   (`RemoveAllEventHandlers`, or per-handler remove) when it loses the foreground, and read the title once when it
   gets it. No subscription for background apps.
4. **Thread**: one dedicated worker thread in the MTA with its own COM init and no window or message loop; UIA
   callbacks come on UIA's own threads and only enqueue to that worker (or send a message to the UI thread with a
   cheap copy of the string). Never call UIA from the top bar's UI thread: one `FindFirst` is about 18 ms, a held
   `CurrentName` under 0.1 ms but unbounded if Arc hangs.
5. **Browsers with the tab in the window title** (Chrome, Edge, Firefox): keep the current `EVENT_OBJECT_NAMECHANGE`
   path; no UIA. Use UIA only for processes known to hide the title (Arc, Dia): a small table by exe name, not by
   probing every app.
6. **Fallback** when the Document is not found (Arc UI change, accessibility off, hung browser): show the app name
   only, as today. Retry once on the next foreground change; never retry in a loop.
7. **Dia**: not measured (not running); expect a Chromium shell: run `tab-probe tree dia` and
   `tab-probe find dia`, check for `Document[RootWebArea]` and whether the tab list exposes `TabItem` + `IsSelected`.

## Still unknown

- Events on a tab switch and on navigation (counts, latency, which event, whether the Document element is replaced).
- Noise while scrolling a page.
- Dia's tree. Chrome, Edge and Firefox window title formats (from documentation only).
- Whether the document Name always equals the title Arc shows for the active tab (renamed or pinned tabs).
- Page-side cost of Chromium's accessibility tree on a busy page; the baseline with no UIA client.
