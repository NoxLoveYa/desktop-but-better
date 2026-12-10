# Display item (top bar, right island)

Spec for a new status item: a glyph in the right island of every top bar; a click opens a glass popover with the
brightness of each monitor, HDR per monitor, the display mode (what Win+P offers) and "Display settings…". Owner request,
2026-12-10: "add a display icon in the top bar to handle luminosity + display mode extended etc + hdr".

Status: **design, not built.** `[U]` marks an API behaviour nobody has checked on a machine yet; `[V: source]` one taken
from Microsoft's documentation. Nothing here comes from another shell's code; other tools were looked at only for what
they do (see "Credits").

## 1. Recommendation

- **One item, one popover**, like volume, network and battery (`visual-design.md` §4). The glyph is a new
  `Glyph::Brightness` (a sun with a half-filled disc) and **shows no state** (no HDR badge, no level): the item then costs
  nothing at all while its popover is closed.
- **Brightness**: one slider per physical monitor. External monitors through **DDC/CI, VCP code 0x10**, with the
  low-level calls (`GetVCPFeatureAndVCPFeatureReply`, `SetVCPFeature`), on **one worker thread per monitor**, writes
  coalesced (latest value wins). Laptop panels through **WMI** (`WmiMonitorBrightness`, `WmiMonitorBrightnessMethods`,
  change event `WmiMonitorBrightnessEvent`). No "all" slider. No wheel on the glyph (owner decision D6); the wheel over
  a slider in the popover moves it 5 % a notch.
- **Display mode**: four radio rows (PC screen only, Duplicate, Extend, Second screen only) through
  `SetDisplayConfig(SDC_APPLY | SDC_TOPOLOGY_*)`. **Every** change asks "Keep these display settings?" and **reverts
  after 15 s** without an answer; Windows does not revert by itself.
- **HDR**: a toggle per monitor that supports it. On build 26100 and later (the owner's 26300)
  `DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2` / `SET_HDR_STATE`; older builds the legacy
  `GET_ADVANCED_COLOR_INFO` / `SET_ADVANCED_COLOR_STATE`. Changes made elsewhere arrive through
  `DisplayInformation.AdvancedColorInfoChanged` while the popover is open.
- **Our rendering needs no HDR work**: the bars and popovers are 8-bit sRGB composition swap chains, which DWM maps to
  the user's SDR white level like any SDR app. Refraction's capture on an HDR monitor needs one owner check (§5.5).
- **Extras**: refresh rate per monitor **in, as phase 2**; "Display settings…" **in**; Night light, main display,
  resolution and scale **out**.
- **Setting** `top_bar.display`, default **on** in the code and the release defaults; placed **left of the volume
  item** (first status item a narrow bar gives up).

## 2. Requirements and constraints

From the brief and the repo:

1. Brightness per monitor, external (DDC/CI) and laptop panel; never on the UI thread; drags coalesced.
2. Display mode with a safe revert; show the current mode; dbb's own bars survive every change (§4.3).
3. HDR per monitor: support, state, toggle, changes made elsewhere.
4. Performance first (`AGENTS.md`): event-driven, no polling, near-zero idle CPU; measure before and after.
5. Documented APIs only (the battery item's rule: `PowerSetActiveOverlayScheme` and `IPolicyConfig` are not used).
6. Clean room: no Seelen UI code; techniques credited in `CREDITS.md`.
7. Code size: files ≤ 500 non-blank lines, functions ≤ 80, tests in sibling files (`AGENTS.md`).
8. Owner's PC: desktop, RTX 5080, Windows 11 build 26300, DISPLAY1 2560×1440 at 279 Hz (primary), DISPLAY2 at
   x −2560, games, Wallpaper Engine. Laptops must work too.
9. A remote desktop session must not break anything.

Found in the code:

- Status items: `top_bar/compose/status.rs` places bell, battery, network, volume from the edge inwards; `Item` in
  `top_bar/compose/mod.rs`; the click table `action()` and `ITEMS` in `top_bar/bars/mod.rs` (475 lines: a split is
  due when this item is added).
- Popovers implement `popup::Content` (`popover/volume/` is the closest model: slider, keys, wheel, `external_changed`).
  An **active popup closes on any display, DPI or work-area change** unless `Content::expects_system_change` says the
  change is its own; this matters for HDR and mode changes (§4.5, §5.4).
- Workers follow `dbb_win::network`: a thread blocking on a channel, a generation counter so a stopped worker never
  publishes, a `notify` closure that posts a `WM_APP_*` message.
- The UI thread already has a `DispatcherQueue` (`dbb_win::comp::host`), which WinRT display events need.
- The app handles `WM_DISPLAYCHANGE` (`app/proc.rs`: monitors, GPU device debounce, wallpaper re-read).
- `windows = 0.62.2`; features live in the root `Cargo.toml`.

## 3. The item

### 3.1 Glyph

`Glyph::Brightness` (new, `dbb-win/src/glyph/set/`): a disc with its left half filled and its right half an outline, and
eight short rays; our own drawing from `shape` primitives, same stroke weight and box as the speaker. It is not
`Glyph::Sun` (the light-scheme glyph of the menus), so the two meanings never share a picture. Box: `DISPLAY_PX` =
`VOLUME_PX`.

No state on the glyph. Considered and rejected for now: an HDR badge (needs a colour-info subscription per monitor for
the item's whole life, and a badge at 18 px is hard to read); a level (there is one level per monitor). An owner decision
can add the badge later (§15, D2).

### 3.2 Place and visibility

- Order, left to right: `media, tray row, display, volume, network, battery, bell`. In `status.rs` the display item is
  taken **after** the volume item (the cursor runs from the edge inwards), so on a narrow bar it is the first status
  item left out, after the tray row.
- Shown on every top bar while `top_bar.display` is on. Never hidden for lack of features: a PC with no DDC monitor and
  no HDR still has the mode rows (two or more displays) and "Display settings…".
- Plate, hover and pressed plate, `top_bar.item_background.display` like the others.

### 3.3 Input

| Input | Does |
|---|---|
| Left click | Opens the display popover under the item (`Anchor::BelowCentred`), or closes it when open; pin id `"display"` |
| Wheel | Nothing (owner, 2026-12-10, D6: no wheel on the glyph) |
| Right click | Nothing (as the other status items) |

## 4. Brightness

### 4.1 Which path per monitor

| Monitor | Path | Why |
|---|---|---|
| Laptop or all-in-one panel | WMI `root\WMI`: `WmiMonitorBrightness` (read: `CurrentBrightness`, `Level[]`), `WmiMonitorBrightnessMethods.WmiSetBrightness(Timeout, Brightness)` | Documented [V: WmiMonitorBrightness class]; the panel has no DDC. Alternative rejected: `IOCTL_VIDEO_QUERY/SET_DISPLAY_BRIGHTNESS` on `\\.\LCD` (documented for the system's own brightness agent, no change event, needs a device handle); `BrightnessOverride` (needs a `CoreWindow`) |
| External monitor | Monitor Configuration API (`dxva2`): `GetNumberOfPhysicalMonitorsFromHMONITOR`, `GetPhysicalMonitorsFromHMONITOR`, `GetVCPFeatureAndVCPFeatureReply(h, 0x10, …)`, `SetVCPFeature(h, 0x10, v)`, `DestroyPhysicalMonitors` | The only documented route to a monitor's backlight. The high-level `GetMonitorBrightness` / `SetMonitorBrightness` are not used: they depend on `GetMonitorCapabilities`, which reads the capabilities string over I²C and takes up to seconds on some monitors [U] |

A display target with a WMI instance uses WMI; every other target uses DDC. Pairing a WMI `InstanceName`
(`DISPLAY\BOE0812\4&…&UID8388688_0`) with a target: when there is exactly one WMI instance and exactly one internal
target (`outputTechnology` `DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL`, `DISPLAYPORT_EMBEDDED` or `UDI_EMBEDDED`), they
pair; otherwise the instance name is matched against `DISPLAYCONFIG_TARGET_DEVICE_NAME.monitorDevicePath`
(`\\?\DISPLAY#BOE0812#4&…&UID8388688#{…}`: same parts, `\` for `#`, without the `_0` suffix, case-insensitive) [U].

### 4.2 DDC/CI threading

One **DDC worker per `HMONITOR`** (`dbb_win::display::ddc`), so a slow or hung monitor never delays the other. In
Duplicate mode one `HMONITOR` has several physical monitors; its worker serves them in turn.

- **Start**: when the popover opens (one worker per monitor that is not WMI), and again for a monitor whose worker a
  display change ended while the popover is open. The worker gets the physical monitor handles itself (`GetPhysicalMonitorsFromHMONITOR`), so the UI
  thread never touches dxva2.
- **End**: the worker waits for jobs with `recv_timeout`; it leaves after 5 s without a job **and** with the popover
  closed (one wake, then gone: not a polling loop), calls `DestroyPhysicalMonitors` and drops its handles. Any display
  change ends every worker (the generation counter moves; handles of a changed topology are not trusted again).
- **Writes, latest wins**: the slider and the wheel write the wanted percent into the worker's mailbox
  (`Mutex<Option<u8>>` per physical monitor) and send a `Job::Write` only when the mailbox was empty. The worker takes
  the mailbox, sends `SetVCPFeature(h, 0x10, round(percent × max / 100))` (about 50 ms [V: SetMonitorBrightness
  remarks]), keeps at least `MIN_GAP_MS = 50` from the end of one command to the next [U: some monitors want 100], then
  looks at the mailbox again. A drag of any speed therefore sends at most one command per ~100 ms per monitor and always
  ends with the last position.
- **Never on the UI thread**: the UI only fills the mailbox and posts.
- **Result**: after each read or write the worker updates the shared state and calls `notify` (posts `WM_APP_DISPLAY`);
  the open popover reads the state in `external_changed`.

The pure part is `Coalescer { pending: Option<u8>, last_end: Option<Instant> }` with `offer(percent)`,
`take(now) -> Take::{Send(u8), WaitUntil(Instant), Idle}`, unit-tested with a fake clock.

### 4.3 Capability: detect, cache, read without polling

- **Detect**: the first job of a worker reads VCP 0x10 for each physical monitor, up to 2 tries 50 ms apart [U: tune].
  Success with `max > 0` → `Level { percent, max }` (`current > max` is clamped); failure or `max == 0` →
  `Unsupported`. No capabilities string.
- **Cache**: the app keeps the last result per `monitorDevicePath` for the session (memory only). The popover opens with
  the cached value at once ("stale while revalidate") and the worker's fresh read replaces it a moment later. A monitor
  never seen shows "Checking…" until its first read.
- **Current value**: DDC has no change notification. The value is read **when the popover opens**, and again (while it
  stays open) for a monitor whose worker a display change ended, such as after an HDR switch; never on a timer. A change made on the monitor's own buttons or by another tool
  shows at the next open.
- **WMI**: `CurrentBrightness` is read at open; while the popover is open the worker subscribes to
  `SELECT * FROM WmiMonitorBrightnessEvent` with `IWbemServices::ExecNotificationQueryAsync` (an extrinsic event: no
  `WITHIN`, no polling by WMI [U]) and cancels it (`CancelAsyncCall`) when the popover closes. The event covers the
  keyboard's brightness keys, adaptive brightness and other programs. Our own `WmiSetBrightness` raises it too; an
  event equal to the value we last sent is ignored. Set values are snapped to the nearest entry of `Level[]`.
- **WMI threading**: the display control worker (§7) owns the `IWbemServices` (MTA); writes are coalesced exactly as for
  DDC (one mailbox for the panel).

### 4.4 What an unsupported or failing monitor shows

| State | Row |
|---|---|
| `Checking` | the slider dimmed at the cached value or at 50 %, "Checking…" in place of the percent |
| `Level` | the slider and the percent |
| `Unsupported` | no slider; one dim line "Brightness: use the monitor's buttons" (an external monitor may need DDC/CI switched on in its own menu) |
| `NotResponding` | the slider stays where the user put it, the percent reads "No answer"; see §9 |

### 4.5 Slider, keys, wheel in the popover

As the volume slider (`popover/volume/`): press or drag (the host captures the mouse), arrows ±5 %, Page Up/Down ±10 %,
Home/End 0/100 %, the wheel over a slider ±5 % a notch. 0 % is allowed (most backlights stay lit) [U]. Tab walks the
sliders, the HDR toggles, the mode rows and the settings row.

## 5. HDR

### 5.1 Which call, which build

| Build | Read | Write | "HDR supported" | "HDR on" |
|---|---|---|---|---|
| 26100 (24H2) and later, the owner's 26300 | `DisplayConfigGetDeviceInfo` with `DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2` (15) | `DisplayConfigSetDeviceInfo` with `DISPLAYCONFIG_DEVICE_INFO_SET_HDR_STATE` (16), `enableHdr` | `highDynamicRangeSupported` | toggle shows `highDynamicRangeUserEnabled`; "active" is `activeColorMode == DISPLAYCONFIG_ADVANCED_COLOR_MODE_HDR` |
| Older (22H2, 23H2, Windows 10) | `GET_ADVANCED_COLOR_INFO` (9) | `SET_ADVANCED_COLOR_STATE` (10), `enableAdvancedColor` | `advancedColorSupported && !wideColorEnforced` [U] | `advancedColorEnabled && !wideColorEnforced` [U] |

- **Pick by trying**, not by version: read with type 15 first; a failure (`ERROR_INVALID_PARAMETER` or
  `ERROR_NOT_SUPPORTED`) means the legacy pair for that target. On 24H2 and later the legacy write must not be used:
  the old "advanced colour" switch no longer separates HDR from automatic colour management, and enabling HDR through it
  is reported to do nothing [U: user reports, 2025].
- `advancedColorLimitedByPolicy` set (a laptop on battery or in energy saver) → the toggle is shown disabled with
  "HDR is limited by power settings" [U: wording of the cause]. `highDynamicRangeUserEnabled` on but the active mode
  not HDR → the toggle is on and the row says "Not active".
- Structures: `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2` = header, a `u32` of bits (0 `advancedColorSupported`,
  1 `advancedColorActive`, 3 `advancedColorLimitedByPolicy`, 4 `highDynamicRangeSupported`,
  5 `highDynamicRangeUserEnabled`, 6 `wideColorSupported`, 7 `wideColorUserEnabled`), `colorEncoding`,
  `bitsPerColorChannel`, `activeColorMode`. `DISPLAYCONFIG_SET_HDR_STATE` = header, a `u32` whose bit 0 is `enableHdr`.
  When `windows` 0.62 lacks them, they are local `#[repr(C)]` structs with a size test [U].
- Header: `adapterId` and `id` of the **target** (`DISPLAYCONFIG_PATH_INFO.targetInfo`), `size` the struct size.

### 5.2 Where the call runs

Reads take well under a millisecond [U: measure]; the popover's snapshot (§7.1) reads them on the UI thread. The write
can trigger a mode set on the link (a second or two, a black flash on some monitors) [U], so it runs on the display
control worker and the popover keeps its toggle in a "switching" state until the worker reports.

### 5.3 Changes made elsewhere

- **While the popover is open** (active or pinned): one `Windows.Graphics.Display.DisplayInformation` per monitor from
  `IDisplayInformationStaticsInterop::GetForMonitor(hmonitor)` (Windows 11 22621 and later [V]) on the UI thread, whose
  `DispatcherQueue` delivers `AdvancedColorInfoChanged`; the handler posts `WM_APP_DISPLAY`, and the popover reads its
  HDR state again (type 15/9 above). The event also fires for an SDR-white-level or laptop-brightness change [V: HDR
  article]; a re-read that finds nothing different draws nothing. The objects and handlers are dropped when the popover
  closes.
- **Fallback** (build < 22621, or `GetForMonitor` fails): `WM_DISPLAYCHANGE`, which the app already receives, re-reads
  the snapshot [U: whether Settings or Win+Alt+B send it on an HDR switch].
- **Popover closed**: nothing; the next open reads the state.

### 5.4 The popover and an HDR switch

An HDR switch may send display changes, which close an active popup. While a write of ours is in flight and for 3 s
after the worker reports it, the display popover answers `expects_system_change() → true` and stays open. A change made
elsewhere closes it as any display change does (the pinned popover stays and re-reads).

### 5.5 What HDR does to dbb's own rendering

- **Bars, dock, popovers** draw into composition swap chains of `Bgra8Unorm` / `Rgba8Unorm`, colour space sRGB
  (`dbb-win/src/surface.rs`). With HDR on, DWM composes in FP16 scRGB and converts each SDR surface itself, placing sRGB
  1.0 at the user's SDR white level ("SDR content brightness") [V: "Windows will automatically perform the correct
  adjustment to boost SDR content to the desired white level"]. Our UI therefore looks like every other SDR app on that
  monitor. **No code change, and no SDR-white-level handling**, unless we ever draw HDR content ourselves (we do not).
- **Option B glass** is DWM's own backdrop: DWM handles it.
- **Refraction** captures with Windows.Graphics.Capture in `B8G8R8A8` (`backdrop/capture`). On an HDR monitor the
  capture is a conversion of the FP16 composition to 8-bit sRGB; how Windows maps it (clip at SDR white, or tone map),
  and whether the refracted picture then looks brighter or darker than the real desktop around the glass, is `[U]`. The
  same holds for the wallpaper-luma read of the top bars and for the auto scheme. Owner hand check H3 (§10). If it looks
  wrong, the later fix is a capture in `R16G16B16A16Float` scaled by `SDRWhiteLevel / 1000` (`DISPLAYCONFIG_SDR_WHITE_LEVEL`,
  type 11 [V]) before the glass shader; out of scope here.

## 6. Display mode (topology)

### 6.1 The four modes

| Row | Flag | Win+P name |
|---|---|---|
| PC screen only | `SDC_TOPOLOGY_INTERNAL` | PC screen only |
| Duplicate | `SDC_TOPOLOGY_CLONE` | Duplicate |
| Extend | `SDC_TOPOLOGY_EXTEND` | Extend |
| Second screen only | `SDC_TOPOLOGY_EXTERNAL` | Second screen only |

Each applies `SetDisplayConfig(0, NULL, 0, NULL, SDC_APPLY | flag)`: the last configuration of that kind from the
system's display database, as Win+P does [V: SetDisplayConfig remarks]. On a desktop with two external monitors which
monitor counts as "PC screen" is the system's choice [U: owner check T2].

**Availability**: at popover open the worker tries `SDC_VALIDATE | flag` for the four flags and dims the rows that fail
[U: cost; a validate is expected to be cheap]. The mode block is shown only when at least two modes validate (one
display: no block).

### 6.2 Reading the current mode

Pure `topology_of(paths) -> Option<Topology>` from `QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS | QDC_VIRTUAL_MODE_AWARE)`:

- two or more active paths sharing a source id → Duplicate;
- two or more active sources → Extend;
- one active path: its target internal (`outputTechnology` above) → PC screen only, else Second screen only; when **no**
  connected target is internal (a desktop), the tie goes to the `currentTopologyId` of
  `QueryDisplayConfig(QDC_DATABASE_CURRENT, …)` (`DISPLAYCONFIG_TOPOLOGY_INTERNAL` 1, `CLONE` 2, `EXTEND` 4,
  `EXTERNAL` 8).

The current row has the check mark (`Glyph::Check`, as the volume device list).

### 6.3 Apply, confirm, revert

Windows does not revert a `SetDisplayConfig` change. dbb does it, with its own confirmation:

1. **Click** on a row that is not current and validates: the popover closes (pick), the app sends `Job::Topology(flag)`
   to the display control worker.
2. **Worker**: saves the active configuration (`QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS | QDC_VIRTUAL_MODE_AWARE)`:
   paths and modes) and the old mode, calls `SetDisplayConfig(… SDC_APPLY | flag)` (seconds; the system broadcasts
   `WM_DISPLAYCHANGE` to our UI thread meanwhile, which is free), and posts the result.
3. **Error**: no confirmation; the next popover shows "Windows could not switch to Extend (error 1610)" under the mode
   block once, and the log has the code.
4. **Success**: the app records `PendingRevert { saved, old_mode, deadline = now + 15 s }`, arms **one** 15 s one-shot
   timer on the app window (`TIMER_DISPLAY_REVERT`) and opens the **confirmation** popup (§6.4).
5. **Keep** (button, or Enter once the popup has the keyboard): the pending revert is dropped, the timer killed, and
   `Job::Keep` tells the worker to forget the saved configuration.
6. **Revert** (button, Esc, the timer, or dbb quitting normally): the worker applies the saved configuration with
   `SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_SAVE_TO_DATABASE | SDC_ALLOW_CHANGES | SDC_VIRTUAL_MODE_AWARE`; if
   that fails (a monitor left meanwhile), `SDC_APPLY | <old flag>`; if that fails too, the error is logged, the next
   popover shows "Windows could not restore the previous display mode (error 1610)" once, and nothing else is tried
   (Win+P remains).

The worker keeps the saved configuration until `Job::Keep` or `Job::Revert`, with a safety limit of 60 s counted from the
moment the mode set returned (a mode set that takes seconds must not eat into the 15 s). The deadline belongs to the app,
not to the popup: a popup that fails to open, is hidden by a fullscreen app or is closed still lets the timer revert. A
dbb crash within the 15 s leaves the new mode (as Win+P would); accepted. So does a **logoff or a shutdown**: only a
normal exit (the Quit item, `WM_APP_QUIT`) reverts a pending change first; the session end is not waited for, so the new
mode stays.

On a normal exit the quit path waits at most 6 s for the screens to be back as they were. It blocks on the worker's
wake-up event and the sent messages of the thread (no timer tick), so a quit with nothing pending waits for nothing.

While a revert is pending the mode rows of a newly opened display popover are disabled with the line "Keep or revert the
last change first".

### 6.4 The confirmation popup

- Content `popover/display/confirm.rs`: title "Keep these display settings?", line "Reverting in 15 s" (the popup's one
  timer, 1000 ms ticks while it is visible, counts down; the app's timer decides), buttons **Revert** and **Keep**
  (focus on Keep).
- Opened **active** at the centre of the primary monitor's work area after the worker's success, with
  `hands_over`-style foreground handling (`popup::open`), so Enter and Esc work at once.
- `expects_system_change() → true` while the revert is pending: the display changes that follow the switch do not close
  it. On every `on_monitors` while pending, the app closes it and opens it again when its monitor is gone (it must sit
  on a monitor that exists).
- An outside click or a focus loss closes an active popup: the app then reopens it **pinned** (`popup::open_pinned`) at
  the same place, so the question stays on screen until it is answered; a click on it gives it the keyboard
  (`Mode::Pinned { engaged }`). No popup-host change is needed.

### 6.5 How dbb's own bars react (§4.3 check)

| Change | What happens | Breaks? |
|---|---|---|
| Extend → Duplicate | One `HMONITOR` instead of two; `WM_APP_MONITORS` diff: one removed, one maybe resized; bars, dock strips and app-bar reservations follow (`EnumDisplayMonitors`) | No. Duplicate may change the resolution of both to a common mode; the relayout handles it |
| → PC screen only / Second screen only | One monitor removed; the dock moves to the primary (`dock.monitor` rules), pinned popovers of that monitor close (`sync_pinned`) | No |
| Back to Extend | Monitor added; a bar is created | No |
| Explorer's taskbars | Explorer may re-create its taskbar windows; `TaskbarCreated` and the guard's `WM_DISPLAYCHANGE` handling hide them again (`dbb-taskbar` sweep guard) | No [U: hand check T3] |
| GPU device | `glass_window::display_changed` debounces and re-picks the adapter after a quiet second | No |
| Refraction sources | Captures of a removed monitor close; the popup pool is released on a monitor change | No |
| Wallpaper Engine | Re-creates its windows; the bars' wallpaper luma is read again (posted on `WM_DISPLAYCHANGE`) | No [U] |
| Per-monitor keys (`top_bar.tray_expanded`, `motion.fps_ratio`) | Keyed by `\\.\DISPLAYn`; GDI may number the sources differently after a topology change, so a value can land on the other monitor [U] | Cosmetic; known risk, not fixed here |

No new code is needed in §4.3 for this item.

## 7. Data and threads

### 7.1 The snapshot (UI thread, at popover open)

`dbb_win::display::snapshot() -> Snapshot`, cheap calls only [U: measure; budget 5 ms on the owner's PC, else it moves
to the worker and the popover opens with the cached snapshot]:

- `QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS | QDC_VIRTUAL_MODE_AWARE)` and `QDC_DATABASE_CURRENT` (topology id);
- per path: `DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME` (`viewGdiDeviceName` = `\\.\DISPLAY1`, the key that joins
  `MONITORINFOEXW.szDevice` and the bars), `GET_TARGET_NAME` (`monitorFriendlyDeviceName` when
  `flags.friendlyNameFromEdid`, `monitorDevicePath`, `outputTechnology`), the HDR read of §5.1;
- `GetSystemMetrics(SM_REMOTESESSION)`.

```rust
pub struct TargetId { pub adapter: (u32, i32), pub id: u32 } // LUID parts + target id
pub struct Display {
    pub target: TargetId,
    pub device: String,       // "\\.\DISPLAY1" (its source)
    pub monitor: isize,       // HMONITOR, 0 when the source has none
    pub name: String,         // shown name (§7.2)
    pub path: String,         // monitorDevicePath, the cache key
    pub internal: bool,
    pub primary: bool,
    pub hdr: Hdr,
}
pub enum Hdr { Unsupported, Off, On { active: bool }, Limited }
pub enum Topology { Internal, Clone, Extend, External }
pub struct Snapshot { pub displays: Vec<Display>, pub topology: Option<Topology>, pub remote: bool }
pub enum Brightness { Checking { cached: Option<u8> }, Level { percent: u8 }, Unsupported, NotResponding }
```

### 7.2 Names

Pure `names(&[Raw]) -> Vec<String>`: the EDID friendly name; "Built-in display" for an internal target without one;
else "Display N" from the digits of the GDI name. Two equal names get " (Display N)" appended. The bar's own monitor is
listed first and the primary carries a dim "Main" after its name.

### 7.3 Threads

| Thread | Lives | Does |
|---|---|---|
| UI | always | snapshot at open, `DisplayInformation` events while open, the revert timer, layout and paint |
| `display` control worker (MTA) | from popover open (or a pending revert) until 5 s idle with the popover closed and no revert pending | `SDC_VALIDATE`, topology apply and revert, HDR writes, WMI read, write and event sink |
| `display-ddc` worker, one per `HMONITOR` | §4.2 | DDC reads and writes |

Both kinds follow `dbb_win::network`: `start(notify)`, a `Job` channel, a generation counter (`stop` never waits; a hung
I²C or mode-set call cannot block the UI or publish late), state behind a mutex, `notify` posts `WM_APP_DISPLAY`
(built: `msgs/display.rs`), which the app answers with `on_display()` → `popup::content_changed` / `external_changed`.

Built (WP6): the popover and the confirmation reach the app through `crate::display` (`display.rs`): `send(Job)`,
`notify()`, `request_mode(mode)`, `pending()`, `revert_deadline()`, `take_outcomes()` (the `Validated` and `Hdr`
outcomes; the app keeps `Applied` and `Reverted`), `take_mode_error()`, `item_on()`, `confirm_token()`, and the answers
`msgs::post_confirm(Confirm::Keep | Revert | Dismissed(token))`. The panel's brightness: `topology::panel_shared()`
(`offer`, `brightness`) and `Job::Read` / `Write` / `Watch(bool)` through `display::send`. The mode change's state is
`display::Pending`; the app turns it into jobs, `TIMER_DISPLAY_REVERT` and the popup (`app/display.rs`).

## 8. Idle cost and every event used

**Popover closed, no revert pending: zero.** No thread, no subscription, no timer, no handle. The item is a static glyph.
`WM_DISPLAYCHANGE` reaches the app for its own reasons (§4.3); this item adds nothing to it.

| Source | Registered | Wakes |
|---|---|---|
| `WM_APP_DISPLAY` (our workers, posted) | while a worker lives | after each DDC/WMI read or write, each topology or HDR result |
| `DisplayInformation.AdvancedColorInfoChanged` per monitor | popover open or pinned | HDR, SDR white level or panel brightness changed elsewhere |
| `WmiMonitorBrightnessEvent` (async WMI query) | popover open or pinned, laptop panel present | brightness keys, adaptive brightness, other programs |
| `WM_DISPLAYCHANGE` (existing) | always (app) | snapshot re-read while open; fallback for HDR on old builds |
| `TIMER_DISPLAY_REVERT` (one-shot, 15 s) | only while a revert is pending | once |
| The confirmation popup's 1 s tick | only while it is visible | once a second for at most 15 s |
| Worker `recv_timeout` (5 s) | after the last job | once, then the worker ends |

A pinned display popover keeps its subscriptions while hidden by a fullscreen app (they fire only on change); its DDC
workers end 5 s after their last job as usual.

## 9. Failure handling

| Case | Behaviour |
|---|---|
| DDC read fails or times out | 2 tries, then `Unsupported` for this open (cached; re-probed at the next open) |
| DDC write fails | Retried once with the newest mailbox value; 3 failed writes in a row → `NotResponding`, no more writes to that monitor until the next open |
| DDC call hangs | The worker is stuck; the UI never waits. When the user moves a slider and its worker has not answered a job for 2 s, the row shows "No answer" (decided on that input, no timer). The stuck thread is abandoned by generation |
| Two programs on one I²C bus (Twinkle Tray, Monitorian, a vendor tool) | Commands collide and some fail [U]; handled by the rows above |
| Monitor unplugged mid-drag | `WM_DISPLAYCHANGE` closes an active popover (pinned: re-read, its row goes); the generation moves, the worker's next call fails, it destroys its handles and ends |
| WMI connect or query fails | The panel row is `Unsupported`; logged once |
| `SetDisplayConfig` error | `ERROR_BAD_CONFIGURATION`, `ERROR_GEN_FAILURE`, `ERROR_INVALID_PARAMETER`: the one-line message of §6.3; no confirmation. `ERROR_ACCESS_DENIED`: as a remote session |
| Revert fails | Fallback flag; then a log line and "Windows could not restore the previous display mode (error N)" in the next popover, once; Win+P remains |
| HDR not supported | No toggle on that monitor |
| HDR write fails | Toggle returns to the re-read state; "Could not switch HDR" under that monitor once |
| HDR limited by policy | Toggle disabled with the reason |
| Remote desktop session (`SM_REMOTESESSION`, or `QueryDisplayConfig` → `ERROR_ACCESS_DENIED`) | The popover shows "Display controls are not available in a remote session" and "Display settings…" only; no worker starts; the wheel does nothing |
| dbb quits with a revert pending | Revert first, then quit (normal exit only: a logoff or a shutdown does not revert, the new mode stays) |

## 10. Extras: in or out

| Feature | Verdict | Cost and reason |
|---|---|---|
| **Display settings…** | **In** | One row; `ms-settings:display` through `ShellExecuteW` on a short thread (as the notification centre) |
| **Refresh rate per monitor** | **In, phase 2** (WP7) | A row of up to 5 chips per monitor ("279 · 144 · 120 · 60 Hz"): `EnumDisplaySettingsExW(device, i, …, 0)` lists the modes the monitor reports; keep the current width, height and 32 bpp, non-interlaced, distinct `dmDisplayFrequency`, highest first. Apply with `ChangeDisplaySettingsExW(device, &dm, None, CDS_TEST)` then `CDS_UPDATEREGISTRY`; the same confirm and 15 s revert (revert = the old frequency). GDI rounds 279.x Hz to 279 [U: the driver picks the matching fractional mode]. About 200 lines in `dbb-win`, one row in the popover. Useful for a gamer; not needed for the first cut |
| **Night light** | **Out** | No documented API: the state is an undocumented binary blob under the user's CloudStore registry key. The rule of this repo is documented APIs only. "Display settings…" reaches it in one click |
| **Set as main display** | **Out** | Documented (`SetDisplayConfig` with the source positions moved so the new main sits at 0,0), but it moves every coordinate on the desktop: our bars, app-bar reservations, `dock.monitor = primary` and every per-monitor key would all shift at once. Settings does it well |
| **Resolution** | **Out** | Rarely changed on a desktop; a wrong pick is a black screen; Settings has the list and its own revert |
| **Scale** | **Out** | No documented API to set a monitor's scale |
| **"All" brightness slider** | **Out** | Two monitors read better as two sliders; monitors with different ranges make one slider lie. Cheap to add later |

## 11. Popover layout

Width 300..400 px at 100 % (the volume popover's sizes, the menus' text and radius); from the top:

1. **Title row**: "Displays", the pin button at the right end (`visual-design.md` §4 pin rule).
2. **Per display** (the bar's monitor first): name row (name, dim "Main" on the primary; an **HDR pill** at the right
   end when supported: a 24 px high rounded plate with "HDR", accent fill and white text when on, outline when off,
   dimmed when limited); slider row (`Glyph::Sun` 16 px, track, percent box "100%") or the dim line of §4.4; an error
   line when there is one. A separator between displays.
3. **Mode** (when ≥ 2 modes validate): header "Mode", four radio rows with the check on the current one; dimmed rows
   that do not validate; the "Keep or revert…" line while a revert is pending.
4. **Display settings…** row.

Remote session: the title, the one line of §9, the settings row. Hover and pressed plates, high contrast and focus ring
as every popover. All boxes come from a pure `Layout::new(widths, displays, mode_rows)` (unit-tested like
`popover/volume/layout.rs`).

## 12. Settings

| Key | Code default | Release default | Range | Settings window |
|---|---|---|---|---|
| `top_bar.display` | `true` | `true` (no entry needed in `defaults/settings.json`, it equals the code default) | bool | Top bar > Items, "Display": "The display icon left of the speaker: a click opens brightness, HDR and the display mode." |
| `top_bar.item_background.display` | `false` | `false` | bool | Top bar > Backgrounds, "Display": "A plate behind the display icon." |

- Default **on** follows `volume`, `network` and `battery` (all code-default on). An existing install therefore gets the
  item on upgrade; it costs nothing while closed and acts only on the user's click (owner decision D1).
- Both keys go in the preset key list (`dbb-config/src/preset/keys.rs`, next to `top_bar.volume`) and in
  `changed_keys`; the element lists of the item backgrounds become
  `windows, app, clock, tray, display, volume, network, battery, bell, media` (tests in `dbb-config`, `dbb-settings`
  and `dbb-shell/settings_watch` list them).
- Applied live: on → the item appears at the next layout; off → it goes, an open display popover closes, workers stop,
  a pending revert **still runs** (safety beats the setting).
- `--pin-popover display` joins the debug flag's list.
- `shell-design.md` §7.2: the row `top_bar.window_title, …, top_bar.battery` gains `top_bar.display`.

## 13. Work packages

Waves follow `AGENTS.md` ("Coordinating agents"): disjoint files, one commit per package with `git commit -- <paths>`.
Every package runs `cargo check -p`, `cargo test -p`, `cargo clippy -p` for its crates, `cargo fmt -p`, and
`powershell -File tools\style\check.ps1 <touched paths>`.

### Wave 0

**WP0 — contracts** (`Cargo.toml` root, `crates/dbb-win/src/display/mod.rs`, `crates/dbb-win/src/lib.rs`)
- Adds the `windows` features: `Win32_Devices_Display` (CCD and dxva2 monitor configuration), `Win32_System_Wmi`,
  `Graphics_Display`, `Win32_System_WinRT_Display` [U: exact 0.62 feature names; check with `cargo check`].
- `display/mod.rs` with the types of §7.1, `Job`, the `notify` signature, empty submodules `snapshot`, `topology`,
  `hdr`, `ddc`, `wmi`, `colour`.
- Accept: `cargo check -p dbb-win`; no behaviour.

### Wave 1 (parallel)

**WP1 — CCD layer** (`dbb-win/src/display/{snapshot,topology,hdr}.rs` and their `tests` files)
- `snapshot()`, `names()`, `topology_of()`, `validate(flag)`, `apply(flag) -> Result<Saved>`, `revert(&Saved, old)`,
  `hdr_read(target)`, `hdr_write(target, on)` with the 15 → 9 fallback, the control worker (`start`, `stop`, jobs:
  Validate, Topology, Revert, Hdr).
- Pure tests: `topology_of` (clone, extend, single internal, single external, desktop tie via database id, empty);
  `names` (EDID, built-in, "Display N", duplicates); HDR bit decoding of both structs incl. `wideColorEnforced` and
  limited-by-policy; flag ↔ `Topology`; `#[repr(C)]` sizes (36 bytes for INFO_2 [U], 24 for SET_HDR_STATE).
- Machine test (`#[ignore]`, run once by the agent): `snapshot()` on the dev PC lists both monitors with EDID names and
  HDR states, and its time is logged (§7.1 budget).
- No desktop test, no `SetDisplayConfig` apply in tests.

**WP2 — DDC** (`dbb-win/src/display/ddc.rs`, `ddc/coalesce.rs`, tests)
- Per-`HMONITOR` worker, probe, mailbox, `Coalescer`, failure counting, idle exit, generation.
- Pure tests: coalescer (burst keeps last, min gap, idle), percent ↔ raw with odd `max` (e.g. 0, 50, 100, 255), clamp of
  `current > max`, failure state machine (2 read tries; 3 write failures → `NotResponding`).
- Machine test (`#[ignore]`): read VCP 0x10 on the dev PC's monitors, log value, max and call time. **No write in an
  automated test.**

**WP3 — WMI** (`dbb-win/src/display/wmi.rs`, tests)
- Connect `ROOT\WMI`, read `WmiMonitorBrightness`, `WmiSetBrightness` through `ExecMethod`, the async event sink
  (`#[implement(IWbemObjectSink)]`, `Indicate` posts only), cancel; mailbox as WP2.
- Pure tests: nearest `Level[]`, instance name ↔ device path matching, "ignore our own echo".
- Machine test (`#[ignore]`): on a desktop the class has no instances → `Ok(None)`, no error spam.

**WP4 — glyph** (`dbb-win/src/glyph/mod.rs`, `glyph/set/…`, glyph tests)
- `Glyph::Brightness`; added to the sheet test. Accept: `cargo test -p dbb-win glyph`, the sheet PNG looked at once.
  `glyph/set/mod.rs` is at 429 lines: put the drawing in a new `set/display.rs` (as `set/battery.rs`).

**WP5 — config and settings rows** (`dbb-config` lib, json reader/write, preset keys, their tests; `dbb-settings`
`rows/table.rs` and tests; `dbb-shell/src/settings_watch/tests.rs` list only)
- The two keys of §12. Accept: `cargo test -p dbb-config -p dbb-settings`, the background-toggle and preset-list tests
  updated, a file without the key reads `display = true`.

### Wave 2 (after wave 1)

**WP6 — item and app wiring** (`dbb-shell/src/top_bar/compose/{mod,status}.rs`, `top_bar/bars/mod.rs` (split first:
it is at 475), `top_bar/bars/paint.rs`, `top_bar/compose/plates.rs`, `msgs.rs` (486: move the new message and its
helpers into a `msgs/display.rs`), `app/proc.rs`, a new `app/display.rs`, `display.rs` (item logic like `volume.rs`))
- `Item::Display`, placement after volume, `Action::DisplayPopover` (no wheel on the glyph, D6),
  `WM_APP_DISPLAY` → `on_display`, start and stop with the setting, `PendingRevert`, `TIMER_DISPLAY_REVERT`, revert on
  quit, reopen of the confirmation on dismissal and on `on_monitors`, `--pin-popover display`.
- Pure tests: placement and drop order on a narrow bar (`compose/tests`), click table, the revert state
  machine (`PendingRevert`: keep, revert, timeout, quit, a second request while pending refused, setting off keeps the
  revert).

**WP7a — popover** (`dbb-shell/src/popover/display/{mod,layout,paint,keys}.rs`, `popover/display/confirm.rs`, tests;
`popover/mod.rs` registration (485 lines: move the registration list to a child module if it would pass 500))
- `Content` for the display popover and the confirmation; `expects_system_change` rules of §5.4 and §6.4;
  `DisplayInformation` subscription open/close through `dbb_win::display::colour`.
- Pure tests: layout for 1, 2 and 3 displays, unsupported rows, remote session, mode block hidden with one display;
  keys and Tab order; slider maths; HDR pill states; countdown text; `expects_system_change` window.

### Wave 3

**WP8 — refresh rate (phase 2)**: `dbb-win/src/display/refresh.rs` (list, test, apply, revert) and the chip row in the
popover. Pure tests: mode filtering and dedup, ordering, current marked. Reuses the confirmation.

**WP9 — docs**: `visual-design.md` §4 rows "Display item (built)" and "Display popover (built)", `shell-design.md` §6.4
row status and §7.2 key row, `CREDITS.md` (the note below). No build.

### Owner hand checks (once, after WP7a; on the owner's PC unless noted)

| Id | Check |
|---|---|
| B1 | Both monitors show a slider with the right name; dragging is smooth and the monitor ends at the last position; no OSD flicker or lock-up |
| B2 | The wheel over a monitor's slider in the popover moves that monitor only, 5 % a notch; the wheel on the bar's glyph does nothing |
| B3 | A monitor with DDC/CI off in its menu shows the "use the monitor's buttons" line |
| B4 (laptop) | Slider moves the panel; Fn brightness keys move the open popover's slider |
| H1 | HDR pill on DISPLAY1 switches HDR; the popover stays open |
| H2 | Win+Alt+B and Settings' HDR switch are reflected by a pinned popover |
| H3 | HDR on: bars, dock and popovers look like other SDR apps; in refraction mode the glass shows the desktop at the same brightness as around it (the `[U]` of §5.5) |
| T1 | Extend → Duplicate → Keep; Duplicate → Extend → Keep: bars, dock, tray, app-bar strips right after each |
| T2 | Extend → PC screen only → wait: revert after 15 s; note which monitor stayed on |
| T3 | Extend → Second screen only → Revert: explorer's taskbar stays hidden, Wallpaper Engine is back on both |
| T4 | A mode change with the confirmation dismissed by an outside click: it comes back pinned and still reverts |
| R1 | Remote desktop into the PC: the popover's remote line, nothing else |
| P1 | Idle CPU and handle count with the item on and the popover closed: no change against the item off (one before and one after measurement, same command) |
| F1 (WP8) | 279 → 144 Hz → Keep; 144 → 60 Hz → revert |

## 14. Risks and open questions

- **DDC on arbitrary monitors** can misbehave ("undefined monitor behaviour" [V: Monitor Configuration warning]). We only
  read and write VCP 0x10, and only on the user's action.
- Which monitor "PC screen only" keeps on a desktop, and whether `SDC_TOPOLOGY_*` saves the new mode for the next boot
  [U]; our revert saves the old configuration back explicitly.
- HDR switch messages (`WM_DISPLAYCHANGE` or not) and the 24H2 legacy-write breakage are from reports, not tests [U].
- The refraction capture under HDR (§5.5) [U].
- GDI device names after a topology change (§6.5) [U].
- `windows` 0.62 may lack the newest structs and features [U]; local definitions are the fallback.

## 15. Owner decisions

**Answered (owner, 2026-12-10):** D1 on for everyone; D2 plain sun; D3 every change, 15 s; **D4 no refresh rate (WP8
dropped)**; D5 no "all" slider; **D6 no wheel on the glyph**; D7 Windows' Win+P names.

| Id | Question | Recommended |
|---|---|---|
| D1 | `top_bar.display` default for existing and new installs | **On** in both (like volume, network, battery); alternative: off in code, on in release (the tray pattern) so upgrades do not show it |
| D2 | Glyph | **Brightness sun, no state**; alternative: an HDR badge (one colour-info subscription per monitor for the item's life) |
| D3 | Confirm every mode change, or only the single-screen modes | **Every change**, 15 s |
| D4 | Refresh rate | **No** (owner, 2026-12-10: WP8 dropped) |
| D5 | "All" slider | **No** |
| D6 | Wheel on the glyph | **No** (owner, 2026-12-10): the glyph only opens the popover; the wheel works over a slider in the popover |
| D7 | Row names | **Windows' Win+P names** (users know them) |

## Credits (for `CREDITS.md`)

- Keep-or-revert countdown after a display change: Windows Settings' own behaviour, rebuilt with documented
  `SetDisplayConfig` calls.
- The four modes and their database semantics: Win+P, and Microsoft's `SetDisplayConfig` documentation.
- Splitting HDR from wide colour on Windows 11 24H2 (`GET_ADVANCED_COLOR_INFO_2` / `SET_HDR_STATE`, judging HDR by
  `activeColorMode`): the article "Windows 11 24H2 で分離した HDR API" on zenn.dev (gsnhjj), and the note in the HDRTray
  project (res2k) that `SET_HDR_STATE` behaves better with automatic colour management on.
- One brightness slider per monitor over DDC/CI, beside the laptop panel over WMI: the behaviour of Twinkle Tray and
  Monitorian (behaviour only; no code read).
- Desktop apps receiving `AdvancedColorInfoChanged` through `IDisplayInformationStaticsInterop` with a `DispatcherQueue`:
  Raymond Chen, The Old New Thing, "Using the DisplayInformation class from a desktop Win32 application".
