# Three more status items: keyboard layout, Bluetooth, system stats

Spec, 2026-12-10. Owner's request: all three ("Do it"). Owner's PC: desktop, RTX 5080, two monitors, Windows 11 build
26300, gamer. dbb swallows Win+Space for its launcher (`start-launcher.md` §2.2), so the layout switch on Win+Space is
gone (Alt+Shift, Win+Ctrl+Space and Win+Shift+Space still reach Windows). Nothing here sends anything over the network.

`[U]` marks an API behaviour that is not verified on the owner's machine. Each `[U]` names the spike or package check
that settles it (§8). Clean room: no Seelen UI code was read; other tools are cited for behaviour only (§10).

Builds on: `shell-design.md` §6.4 (top bar items), §7.2/§7.3 (keys, release defaults), `visual-design.md` §4 (status
items and popovers), the network item (`dbb_win::network`, worker pattern), the battery item (window notifications,
no thread), the popup host (`dbb-shell/src/popup/`), the fullscreen rule (`dbb-shell/src/fullscreen.rs`).

---

## 1. Recommendation

| Item | In the bar | Click | Source of truth | Idle cost |
|---|---|---|---|---|
| **Keyboard layout** | The input language as a short code (`FR`, `EN`), text only | Glass popover: every installed layout and input method, a check on the current one; a pick switches **the app the user came from** | `GetKeyboardLayout` of the foreground window's input thread, re-read on events (foreground change, `HSHELL_LANGUAGE` or TSF language bar sink, whichever the spike shows to work across processes); the list from TSF `ITfInputProcessorProfileMgr::EnumProfiles` | No timer. One STA thread asleep in `MsgWaitForMultipleObjects`. One `GetKeyboardLayout` per foreground change |
| **Bluetooth** | Our rune glyph: off, on, connected | Popover: on/off switch, paired devices with connection state and battery, Connect/Disconnect for audio devices, "Bluetooth settings…" | WinRT `Windows.Devices.Radios` (state, on/off) and an `AssociationEndpoint` `DeviceWatcher` on paired devices (`System.Devices.Aep.IsConnected`) | No timer. One MTA worker blocked on a channel. Events only on real changes |
| **System stats** | Compact text with a glyph per component, default `[chip] 12%  [card] 40% ¦ [thermometer] 62°` (§6.4); optional mini graphs | Popover: CPU, memory, GPU, GPU temperature, network, each with a 60-second graph; "Task Manager…" | `GetSystemTimes`, `GlobalMemoryStatusEx`, `D3DKMTQueryStatistics` (GPU engine running time), `D3DKMTQueryAdapterInfo(KMTQAITYPE_ADAPTERPERFDATA)` (GPU temperature), `GetIfTable2` (network) | **Polling (owner accepted)**: one coalescable timer, 2 s, only while a bar shows the item on a visible monitor; 1 s while the popover is shown; off when the setting is off, the display sleeps, the session is locked, or every bar that shows it is behind a fullscreen game. **Off by default** |

Decisions for the owner are in §11; each has a recommendation, so the build can start with them.

---

## 2. Requirements and constraints

From the brief and the repo rules:

- Event-driven, no polling, near-zero idle CPU (`AGENTS.md`). The one exception is system stats, where the owner accepted
  a timer. It must be as cheap as possible and must stop whenever nobody can see it.
- Documented APIs. Earlier decisions refused undocumented calls (`IPolicyConfig` for the volume, `PowerSetActiveOverlayScheme`
  for the power mode). The one undocumented item here is a **read-only device property** for headset battery (§5.3).
  It needs an owner decision (§11 D5).
- No kernel driver, no admin rights, no extra install. No `nvml.dll` dependency is needed (§6.1).
- The same patterns as the built items: a `dbb_win::<item>` OS module with a worker and a `notify` callback that
  posts one `WM_APP_*` (coalesced with `post_once`), a `dbb-shell/src/<item>.rs` with glyph and text rules, a
  `popover/<item>/` `Content`, settings keys in `dbb-config`, and rows in `dbb-settings/src/rows/table.rs`.
- Code size rules (500 lines a file, 80 lines a function, tests in sibling files). The packages in §9 are cut so that
  no file needs more.
- Our own glyphs only (`dbb_win::glyph`). No Microsoft or Apple assets.
- Privacy: device names, layout names and stats are never sent anywhere. Device names are logged at `debug` only, because they
  often hold a person's name ("Alex's AirPods").
- The bars hide behind a fullscreen app per monitor (`shell-design.md` §4.4). A pinned popover hides with them
  (`Content::visibility`).

---

## 3. Shared parts

### 3.1 Placement and order

The right group, left to right (new items in bold):

`[media] [tray row] [chevron] [stats] [volume] [bluetooth] [network] [battery] [keyboard] [bell]`

- **Stats** is innermost among the status items. It is the widest item and the least needed one, so a narrow bar gives it
  up first (`compose/status.rs` places from the edge inwards; an item that does not fit, and every item after it, is
  left out). The tray chevron then sits next to stats instead of the speaker. The chevron keeps the property that
  matters: it never moves when the tray row opens or closes, because everything right of it is fixed.
- **Bluetooth** sits left of the network item, as on macOS.
- **Keyboard** sits right of the battery and left of the bell, near the edge. It survives longer on a narrow bar,
  which matters now that Win+Space no longer switches the layout.
- Drop order on a narrow bar (first given up first): media, tray row, chevron, stats, volume, Bluetooth, network,
  battery, keyboard, bell.

Each new item has the usual plate, hover plate and pressed plate. A left click toggles its popover (opens it, or closes
it when it is open). The popover is centred under the item (`Anchor::BelowCentred`) and pinnable. The pin ids are
`keyboard`, `bluetooth` and `stats`, and each is accepted by `--pin-popover`. Right click: nothing. Wheel: nothing.

### 3.2 Settings keys

All are flat `top_bar.*` keys like `top_bar.media_*`. All are read live through `settings_watch`. All go into
`PRESET_KEYS` (`dbb-config/src/preset/keys.rs`): they are look and behaviour, not machine facts, like `top_bar.network`.

| Key | Code default | Release default | Range | Settings window (Top bar page) |
|---|---|---|---|---|
| `top_bar.keyboard` | true | true | bool | Items > "Keyboard layout": "The input language right of the battery (FR, EN…), shown when more than one keyboard or input method is installed. A click lists them and switches the app you were using." |
| `top_bar.keyboard_label` | `"code"` | `"code"` | `code` \| `name` | Items > "Keyboard: label" (usable only while Keyboard layout is on): "Code (FR) or the layout's name." |
| `top_bar.bluetooth` | true | true | bool | Items > "Bluetooth": "The Bluetooth icon, on a PC with Bluetooth. A click turns Bluetooth on or off, lists your paired devices with their battery, and connects or disconnects headphones." |
| `top_bar.stats` | **false** | **false** | bool | Items > "System stats": "CPU, GPU and temperature in the bar. dbb reads them every few seconds while the item is on screen; it stops while a full-screen game covers every bar that shows it, the screen is off or the PC is locked." |
| `top_bar.stats_cpu` | true | true | bool | Items > "Stats: CPU" (usable only while System stats is on) |
| `top_bar.stats_ram` | false | false | bool | Items > "Stats: memory" |
| `top_bar.stats_gpu` | true | true | bool | Items > "Stats: GPU" |
| `top_bar.stats_gpu_temp` | true | true | bool | Items > "Stats: GPU temperature" |
| `top_bar.stats_net` | false | false | bool | Items > "Stats: network speed" |
| `top_bar.stats_style` | `"text"` | `"text"` | `text` \| `graph` | Items > "Stats: show as": "Numbers, or small graphs of the last 20 seconds." |
| `top_bar.stats_interval` | 2 | 2 | 1..5 (seconds, whole) | Items > "Stats: update every" (slider, " s") |
| `top_bar.stats_temp_unit` | `"celsius"` | `"celsius"` | `celsius` \| `fahrenheit` | Items > "Temperature unit" (dropdown "Celsius (°C)", "Fahrenheit (°F)"; usable only while System stats is on): "Degrees Celsius or Fahrenheit for the temperatures of the stats item." (owner, 2026-12-10: replaces the locale-based unit) |

- Stats are **off** in both sets, so new and existing installs alike start without the timer. An existing
  `settings.json` lacks the key and gets the code default (false).
- The keyboard and Bluetooth items are **on** in both sets: they hide themselves when they have nothing to show (one
  layout, no Bluetooth radio). An existing install gets them at the next start (code default true). This is wanted:
  the owner lost Win+Space.
- `crates/dbb-config/defaults/settings.json`: no change needed (the release values equal the code values). Its test
  (`release/tests.rs`) still passes.
- The per-item backgrounds (`top_bar.item_background.*`, 2026-12-06) are gone (owner, 2026-12-10); a file that still has
  the object loads without a warning and loses it at the next write (`RETIRED_KEYS`).
- With the stats on, every value off (all five `stats_*` false): the item is not shown, and the timer stops (§6.2).

### 3.3 Messages and modules

| Item | OS module (`dbb-win`) | Shell logic (`dbb-shell`) | Popover | Message (next free `WM_APP + n` in `msgs.rs`, posted with `post_once`) |
|---|---|---|---|---|
| Keyboard | `keyboard/` | `keyboard.rs` | `popover/keyboard/` | `WM_APP_KEYBOARD` |
| Bluetooth | `bluetooth/` | `bluetooth.rs` | `popover/bluetooth/` | `WM_APP_BLUETOOTH` |
| Stats | `stats/` | `stats.rs`, `top_bar/stats_item.rs` | `popover/stats/` | `WM_APP_STATS` |

Each OS module follows `dbb_win::network`: `start(notify)`, `stop()`, `state()` (a clone of the last published state),
a `GENERATION` counter so a stopped worker never publishes again, and `stop()` that never waits for the worker.

`DBB_TRACE` gets three counters (`keyboard-posts`, `bluetooth-posts`, `stats-ticks`) for the owner's idle checks.

### 3.4 Required `windows` features (root `Cargo.toml`, `[workspace.dependencies]`)

`Win32_UI_TextServices` (TSF), `Win32_System_Registry` (`RegNotifyChangeKeyValue`, `RegLoadMUIStringW`),
`Devices_Radios`, `Devices_Bluetooth`, `Devices_Bluetooth_GenericAttributeProfile`, `Devices_Enumeration`,
`Foundation_Collections`, `Win32_Media_KernelStreaming` (`IKsControl`, `KSPROPERTY`), `Wdk_Graphics_Direct3D`
(`D3DKMTQueryStatistics`, `D3DKMTQueryAdapterInfo`, `D3DKMTOpenAdapterFromLuid`) [U: present in the pinned
`windows` 0.62.2 with these names]. Add only what the compiler asks for. The coordinator adds them in one commit
before wave 1 (§9, W0).

---

## 4. Keyboard layout

### 4.1 What the bar shows

The input language of **the app the user is typing in**, as text in the bar's text style (the battery percentage's).
No glyph and no outline.

- `keyboard_label = code` (default): the two-letter ISO 639-1 language, upper case (`GetLocaleInfoEx(locale,
  LOCALE_SISO639LANGNAME)`: `fr` → `FR`). Disambiguation (`keyboard::codes`, pure):
  1. Two installed entries share the language but not the region: language and region (`EN-US`, `EN-GB`; region from
     `LOCALE_SISO3166CTRYNAME`).
  2. Two entries share the locale (French AZERTY and French BÉPO): the code and the entry's 1-based position among
     them (`FR1`, `FR2`), in the list order of the popover.
  3. A locale without an ISO 639-1 name: `LOCALE_SABBREVLANGNAME` (three letters).
- `keyboard_label = name`: the layout's display name (§4.4), cut at 18 characters with an ellipsis.

The item width follows the text. It is measured again only when the text changes, so a switch moves the items
left of it once, like a battery percentage change.

### 4.2 Reading the current layout

`keyboard::current(fg) -> Option<Hkl>` (UI thread, a few µs [U: measure in K1]):

1. `fg` is the **last foreground window that is not ours**. The app keeps it from `WM_APP_FOREGROUND`, skipping our own
   windows, so opening our popover never shows our own thread's layout.
2. The input thread: `GetGUIThreadInfo(GetWindowThreadProcessId(fg))`. When `hwndFocus` is set, use its thread
   (`GetWindowThreadProcessId(hwndFocus)`). This covers UWP frames (`ApplicationFrameWindow`), where the focus window
   belongs to the app's process, not the frame host's [U]. Otherwise use the thread of `fg`. Pure choice:
   `keyboard::input_thread(fg_thread, focus_thread)`.
3. `GetKeyboardLayout(thread)` gives the HKL. Its low word is the LANGID.
4. Match against the list (§4.4): equal HKL first, else the first entry with the same LANGID (an IME TIP shows its
   language's HKL).

A console window (`ConsoleWindowClass`, owned by conhost) and Windows Terminal are read the same way [U: conhost's
thread reports the console's layout].

**Per-window or global input.** Windows 8 and later share one input method across all apps unless the user turned on
"Let me use a different input method for each app window"
(`SystemParametersInfoW(SPI_GETTHREADLOCALINPUTSETTINGS = 0x104E)`). It is read at start, with every read of the list (so each time the popover opens) and on `WM_SETTINGCHANGE` with
`wParam == SPI_SETTHREADLOCALINPUTSETTINGS (0x104F)` [U: that this message comes]. The reading rule is the same in both
modes. The mode only changes how a pick is applied (§4.5).

### 4.3 Knowing when it changed (event-driven)

No timer. Five sources, all [U] until the spike S1 (§8) records which ones fire:

| # | Signal | Covers | Status |
|---|---|---|---|
| 1 | `WM_APP_FOREGROUND` (the fullscreen watcher's `EVENT_SYSTEM_FOREGROUND` hook, already running) | Switching apps (per-window mode, or an app that kept another layout) | Works. Re-read on every foreground change, but only while the item is shown |
| 2 | `HSHELL_LANGUAGE` (8) on the app's existing shell hook window (`apps/hook/tracker.rs`, `RegisterShellHookWindow`); `lParam` is the HKL | Alt+Shift, Win+Ctrl+Space and the like in any app | [U]. Windows documents it as "keyboard language was changed or a new keyboard layout was loaded". The `KLF_NOTELLSHELL` note ("prior to Windows 8") suggests its delivery changed in Windows 8. S1 checks it on build 26300 for a switch in another process |
| 3 | TSF language bar manager: `CoCreateInstance(CLSID_TF_LangBarMgr)` → `ITfLangBarMgr::AdviseEventSink(ITfLangBarEventSink)`; `OnThreadItemChange(threadId)` (`OnSetFocus` is not used: it fires on every focus change in any app) | Same as 2, through TSF's cross-process language bar | [U]. This is the interface the old floating language bar listened on. Windows 8 replaced the language bar with the input indicator, so S1 checks that the sink still fires. It needs an STA thread with a message loop (§4.8) |
| 4 | `WM_INPUTLANGCHANGE` to a hidden top-level window of ours | Global mode only, if Windows tells every thread | [U]. Expected not to fire: this message goes to the focus window of the thread that changed. S1 records it anyway |
| 5 | Our own pick | The popover | Works. A one-shot 60 ms after the switch re-reads (the target thread applies it asynchronously); a second one at 250 ms if the first saw no change |

**Plan:** build with 1 and 5, and add 2 or 3, whichever S1 shows to fire for a switch in another process (2 if both
fire, since it needs no new thread). If **neither** fires, the item still updates on every app switch and every
pick of ours, and a hotkey switch inside the same app shows up at the next app switch. §11 D3 then offers one
fallback: the launcher's low-level keyboard hook, which already sees every key, posts a hint when a layout hotkey
combination ends (Alt+Shift, Ctrl+Shift, Win+Ctrl+Space, Win+Shift+Space), and the UI re-reads after 60 ms. That
change touches `dbb_launcher`'s hook, and only works while the hook is installed, so it is not part of this spec's
packages.

### 4.4 The list and the names

Read on the keyboard thread (§4.8) at start, when the list may have changed, and when the popover opens:

- **Source:** `CoCreateInstance(CLSID_TF_InputProcessorProfiles)` → `ITfInputProcessorProfileMgr::EnumProfiles(0)` →
  `IEnumTfInputProcessorProfiles::Next` → `TF_INPUTPROCESSORPROFILE` (`dwProfileType`, `langid`, `clsid`, `guidProfile`,
  `hkl`, `dwFlags`). Keep the entries with `TF_IPP_FLAG_ENABLED` and without
  `TF_IPP_FLAG_SUBSTITUTEDBYINPUTPROCESSOR`, **and** with `langid != 0` and (for a TIP) `catid ==
  GUID_TFCAT_TIP_KEYBOARD` (S1, 2026-12-10: "Touch Input Correction" is enabled with `langid 0` and a null catid; without
  this filter a one-layout PC lists two entries and the item never hides). Name only the kept entries (naming all 30
  profiles costs about 7 ms). Two kinds:
  - `TF_PROFILETYPE_KEYBOARDLAYOUT`: a plain layout, `hkl` set.
  - `TF_PROFILETYPE_INPUTPROCESSOR`: a TIP (an IME, the emoji or handwriting panels are not in this enumeration [U]).
- **Fallback** when TSF fails: `GetKeyboardLayoutList` (HKLs only, no TIPs).
- **Order:** the order TSF returns, which follows the user's order in Settings [U]. When TSF fails: the
  `GetKeyboardLayoutList` order.
- **Language name:** `LCIDToLocaleName(langid)` → `GetLocaleInfoEx(name, LOCALE_SLOCALIZEDDISPLAYNAME)` ("French
  (France)").
- **Layout name:**
  - For a layout: the KLID from the HKL (`keyboard::klid_of`, pure). If the high word is `0xFxxx`, it is a layout id:
    find the key under `HKLM\SYSTEM\CurrentControlSet\Control\Keyboard Layouts` whose `Layout Id` equals the low 12
    bits. Otherwise the KLID is the high word as 8 hex digits (`0000040C`). Then read that key's `Layout Display Name`
    with `RegLoadMUIStringW`, falling back to `Layout Text`.
  - For a TIP: `ITfInputProcessorProfiles::GetLanguageProfileDescription(clsid, langid, guidProfile)`.
- **When it changed:** `RegNotifyChangeKeyValue` (async, event, `REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET`,
  subtree) on `HKCU\Control Panel\International\User Profile` (Windows 8 and later keep the user's input methods
  there) and on `HKCU\Keyboard Layout\Preload`. The keyboard thread waits on both events. A change re-reads the list
  after 300 ms, because Settings writes several values in a row. `HSHELL_LANGUAGE` (when S1 shows it fires) also
  re-reads the list, since it is sent when "a new keyboard layout was loaded".

Untrusted input: names come from the registry and from third-party TIPs. They are trimmed, control characters dropped,
and capped at 64 characters.

### 4.5 Switching the app the user came from

The popover takes the foreground, so the pick must reach the window that was in front before it opened.

- **Target:** `fg` of §4.2 at the moment of the click on the item, kept in the popover content.
- **Order:** the pick closes the popover. The host gives the foreground back to the target. Then the app applies the
  switch (from `Content::closed`, posted to the app, the way other picks are). The re-read one-shots of §4.3 row 5
  follow.
- **Method** (`keyboard::switch(target, profile)`):

| Profile kind | Global mode (default) | Per-window mode |
|---|---|---|
| Layout (HKL) | **A:** `PostMessageW(focus, WM_INPUTLANGCHANGEREQUEST, 0, hkl)`, where `focus` is `GUITHREADINFO.hwndFocus` of the target thread, else the target. The app's `DefWindowProc` accepts and activates it. In global mode that becomes the layout of every app [U] | A, on the target only |
| TIP (IME) | **B:** `ITfInputProcessorProfileMgr::ActivateProfile(TF_PROFILETYPE_INPUTPROCESSOR, langid, clsid, guidProfile, 0, TF_IPPMF_FORSESSION \| TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE)` on the keyboard thread. Documented as "activate this profile for all threads in the current desktop" [U: a Microsoft Q&A thread reports S_OK without effect in a new process] | B cannot target one window. Use A with the TIP's HKL (the language's default TIP) [U] |

  **Recommendation: A for layouts, B for TIPs.** A has been used by layout switchers for decades and leaves the
  decision to the app. S1 tries both on Notepad, Arc, Windows Terminal, Settings (UWP), an elevated Task Manager and a
  fullscreen-capable game. If A fails in global mode for a common class of window, B becomes the layout method too.
- **Elevated target:** UIPI may drop the post from our medium-integrity process [U]. When the post is refused at once
  (`ERROR_ACCESS_DENIED`), or the re-read at 250 ms shows no change, and the target is elevated
  (`dbb_win::session::privilege` already tells), B is tried once in global mode. In per-window mode nothing more is
  tried (one `debug` line).
- **Target is ours:** cannot happen. The target is `keyboard::front`, the last foreground window that is not ours
  (§4.2), so a method for the calling thread (`ActivateKeyboardLayout` on the UI thread) was not built.
- **Target gone** (closed meanwhile): the pick is applied to the new foreground window with the same rules.

### 4.6 Visibility

The item is shown when **`top_bar.keyboard` is on and the list has two or more entries**. With one layout there is
nothing to switch to, and a lone `FR` would just take room. While the list is unknown (TSF and the fallback both
failed), the item is hidden.

### 4.7 IME mode (Japanese kana/alphanumeric, Chinese, Korean)

**Left out** (§11 D4). The bar shows the language (`JA`), and the popover lists the IME by its TSF description ("Microsoft
IME"). A pick activates it (§4.5 B). Reading another process's IME conversion mode needs `ImmGetDefaultIMEWnd` plus a
cross-process `WM_IME_CONTROL`/`IMC_GETOPENSTATUS` send: undocumented behaviour that is fragile with TSF-only IMEs.
Known gap: Windows' own あ/A indicator lives in the hidden taskbar, so an IME user loses it under dbb. The IME's own
toolbar or its key toggles still work.

### 4.8 Threads and idle cost

| Part | Thread | Wakes |
|---|---|---|
| Current layout | UI thread (`GetGUIThreadInfo` + `GetKeyboardLayout`) | On `WM_APP_FOREGROUND` (already delivered for the dock and the fullscreen rule) and `HSHELL_LANGUAGE`, only while the item is shown. A redraw only when the code changes |
| List, names, TIP activation, the TSF sink (if S1 keeps it) | `keyboard` thread: STA (`CoInitializeEx(COINIT_APARTMENTTHREADED)`), a message-only window, `MsgWaitForMultipleObjects([registry events], QS_ALLINPUT)` | Registry change, TSF callback, a job from the UI (`ListAgain`, `ActivateTip`, `Stop`). Posts `WM_APP_KEYBOARD` only when the published list differs |
| Timers | none at rest | Two one-shots after a pick (60 and 250 ms) |

The thread runs while `top_bar.keyboard` is on, also with one layout (it must notice a second one being added). Memory:
the TSF objects (msctf.dll is already loaded in every GUI process) and a list under 1 KB.

### 4.9 Popover

Width 260 at scale 1.0. Row height, insets, fonts, hover and keys as in the network popover
(`popover/network/layout.rs`).

- First row: "Keyboard" and the pin button.
- One row per entry: the code (§4.1) in a fixed 34 px column (semibold), the language name, and the layout name
  dimmed (70 %) on the same line, cut with an ellipsis. A check mark on the current one. At most 12 rows. More than
  that adds a row "More in Settings…" that opens the settings link.
- Last row: "Keyboard settings…" opens `ms-settings:regionlanguage` (ShellExecute on a thread, like
  `open_notification_centre`).
- Keys: Up/Down/Tab walk, Enter or Space picks, Esc closes. A pick on the current entry just closes.
- `external_changed`: the list or the current entry changed while it is open, so it is drawn again.
- Pinned: a pick does not close it. The target is then the foreground window outside dbb at the moment of the pick
  (a pinned popover does not hold the foreground).

### 4.10 Failures

| Case | Behaviour |
|---|---|
| TSF `CoCreateInstance` fails | `GetKeyboardLayoutList` list, no TIPs, no description for IMEs (the language name only). One `warn` |
| `GetKeyboardLayout` returns 0 (the thread is gone) | Keep the last code |
| No entry matches the HKL (a layout loaded by an app, not in the user's list) | Show the LANGID's code. No check mark in the popover |
| The switch has no effect (S1 cases, an app that refuses `WM_INPUTLANGCHANGEREQUEST`) | After the 250 ms re-read: B in global mode for an elevated target, else nothing. One `debug` line naming the window class |
| Keyboard thread cannot start | Item hidden. One `warn`. Tried again at the next `top_bar.keyboard` change |

---

## 5. Bluetooth

### 5.1 Radio

- **Find it:** `BluetoothAdapter::GetDefaultAsync()`. A null adapter means no Bluetooth, and the item is hidden.
  Otherwise `adapter.GetRadioAsync()` → `Radio`. Radio enumeration from a Win32 process works only when the process
  architecture matches the OS (dbb is x64 on x64) [U: confirm on the owner's PC in S2].
- **State:** `Radio::State()` (`RadioState::On`, `Off`, `Disabled`, `Unknown`), followed by `Radio::StateChanged`
  (handler sends `Job::Refresh`).
- **Adapter added or removed** (a USB dongle, Device Manager disable): a second `DeviceWatcher` on
  `Radio::GetDeviceSelector()` (kind `DeviceInterface`). `Added`/`Removed` → `Job::Rebind`. It runs while the item is on,
  also with no radio, so a dongle plugged later shows the item.
- **On/off:** `Radio::RequestAccessAsync()` once, when the popover first opens in a worker run (not at the start: a bar that
  nobody opens never makes the call; until it is answered the toggle counts as allowed), then `SetStateAsync(RadioState::On | Off)`.
  Permission is only needed to change state; reading is always allowed. [U: `RequestAccessAsync` returns `Allowed`
  for an unpackaged desktop app, and the privacy switch "Let apps control device radios" governs it].
  - `RadioAccessStatus::DeniedByUser` / `DeniedBySystem`: the switch is drawn disabled, with "Turn on in Bluetooth
    settings" beside it.
  - `RadioState::Disabled` (airplane mode or a hardware switch [U]): the switch is disabled, labelled "Off (airplane
    mode)".

### 5.2 Paired devices and their connection state

- **Watcher:** `DeviceInformation::CreateWatcherAqsFilterAndAdditionalProperties(aqs, props,
  DeviceInformationKind::AssociationEndpoint)`. The AQS covers paired classic and LE devices:

  ```text
  (System.Devices.Aep.ProtocolId:="{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}" OR
   System.Devices.Aep.ProtocolId:="{bb7bb05e-5972-42b5-94fc-76eaa7084d49}") AND
  System.Devices.Aep.IsPaired:=System.StructuredQueryType.Boolean#True AND
  System.Devices.Aep.Bluetooth.IssueInquiry:=System.StructuredQueryType.Boolean#False
  ```

  **The `IssueInquiry:=False` clause is required** (S2, 2026-12-10): without it the query starts a Bluetooth inquiry
  scan (a one-shot `FindAllAsync` took 30 s); with it, 16 ms. Windows' own `GetDeviceSelectorFromPairingState`
  selectors carry the same clause. A scan is what makes headset audio stutter, so this is the D6 guard.

  (the first id is classic Bluetooth, the second Bluetooth LE: the protocol ids that
  `BluetoothDevice::GetDeviceSelectorFromPairingState(true)` and `BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)`
  return; the worker may build the AQS from those two calls joined with `OR` instead of the literal).

  `props`: `System.Devices.Aep.IsConnected`, `System.Devices.Aep.ContainerId`, `System.Devices.Aep.DeviceAddress`,
  `System.Devices.Aep.Bluetooth.Cod.Major`, `System.Devices.Aep.Bluetooth.Cod.Minor`,
  `System.Devices.Aep.Bluetooth.Le.Appearance`.
- **Events:** `Added`, `Updated` (`IsConnected` flips come as an update [U]), `Removed`, `EnumerationCompleted`,
  `Stopped`. Every handler only sends a job. The worker keeps a map `id → Device` and publishes when the shown fields
  change (name, kind, connected, battery).
- **When it runs:** while `top_bar.bluetooth` is on **and the radio is on**. Radio off: the watcher stops and every
  device counts as not connected. It is not stopped while a fullscreen game runs: it has no timer and its events are
  rare.
- **[U] cost (spike S2):**
  - With the paired filter, an `AssociationEndpoint` watcher should not start an inquiry scan (inquiry can stutter
    Bluetooth audio).
  - After `EnumerationCompleted` it should send no events while nothing changes.
  - S2 counts raw events over 10 idle minutes with a headset and a mouse connected, while the owner listens for
    stutter when the watcher starts.
  - If either fails, the fallback is: `DeviceInformation::FindAllAsync(aqs, props, AssociationEndpoint)` once (start,
    radio on, popover open), plus per device `BluetoothDevice::FromIdAsync` / `BluetoothLEDevice::FromIdAsync` and
    their `ConnectionStatusChanged` events. Holding these objects does not open a connection [U]. The full watcher
    then runs only while the popover is open (to see pairing changes).
- **Kind** (`bluetooth::kind_of`, pure) from the class of device (classic) or the appearance (LE):

| Source | Value | Kind |
|---|---|---|
| CoD major 4 (audio/video) | any | `Headphones` |
| CoD major 5 (peripheral) | minor bits 6..7 = `01` | `Keyboard` |
| CoD major 5 | minor bits 6..7 = `10` | `Mouse` |
| CoD major 5 | minor bits 2..5 = `0001` or `0010` | `Gamepad` |
| CoD major 2 | any | `Phone` |
| LE appearance | `0x03C1` | `Keyboard` |
| LE appearance | `0x03C2` | `Mouse` |
| LE appearance | `0x03C3`, `0x03C4` | `Gamepad` |
| LE appearance category `0x25` (wearable audio) or `0x0941..0x0943` | | `Headphones` |
| anything else | | `Other` |

  [U: Xbox Wireless Controller over Bluetooth reports appearance `0x03C4`, S2 records it]

### 5.3 Battery

The battery is **shown in the popover only** (the bar has one glyph). It is read when the popover opens, and while it
is open on updates. Nothing reads it while the popover is closed.

1. **Device property (classic HFP headsets, maybe LE too).** Windows stores a headset's HFP battery report as the
   device property `{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2` (`DEVPROP_TYPE_BYTE`, 0..100). The property sits on the
   headset's "Hands-Free AG" devnode, not the main one. **This key is not in the SDK headers (undocumented)**; it is
   the value Windows' own Settings shows. Read it through
   `DeviceInformation::CreateWatcherAqsFilterAndAdditionalProperties("System.Devices.ContainerId:=\"{<container>}\"",
   ["{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2"], DeviceInformationKind::Device)`, one watcher per connected device
   while the popover is open. `Updated` brings a new level [U]. The first non-empty byte in 0..=100 wins. Used only
   if §11 D5 says yes.
2. **GATT Battery Service (LE: mice, keyboards, controllers)**, only when 1 has no value:
   `BluetoothLEDevice::FromIdAsync(id)` → `GetGattServicesForUuidAsync(GattServiceUuids::Battery(),
   BluetoothCacheMode::Cached)` → `GetCharacteristicsForUuidAsync(GattCharacteristicUuids::BatteryLevel(), Cached)` →
   `ReadValueAsync(Cached)` → one byte.
   - Cached reads use what Windows already read and send nothing over the air [U].
   - A HID-over-GATT device's Battery Service may be exclusive to the system's HID driver [U: S2 tries the owner's
     mouse and controller].
   - The objects are dropped when the popover closes.
3. Nothing found: no battery text for that device.

Untrusted input: a byte outside 0..=100 is ignored.

### 5.4 Connect and disconnect

- **Audio devices (headphones, speakers, headsets: A2DP and HFP): one click.** There is a documented route: the
  Bluetooth audio driver's KS property set `KSPROPSETID_BtAudio`, with `KSPROPERTY_ONESHOT_RECONNECT` (0) and
  `KSPROPERTY_ONESHOT_DISCONNECT` (1). Microsoft documents it for Bluetooth audio drivers, and Windows' own Sound
  settings use it to connect a paired headset. Steps (`dbb_win::bluetooth::audio`, on the worker, MTA):
  1. `IMMDeviceEnumerator::EnumAudioEndpoints(eAll, DEVICE_STATEMASK_ALL)`. A disconnected headset's endpoints are
     `DEVICE_STATE_UNPLUGGED`.
  2. Keep the endpoints whose `PKEY_Device_ContainerId` (property store) equals the device's
     `System.Devices.Aep.ContainerId`.
  3. For each: `Activate::<IDeviceTopology>` → `GetConnector(0)` → `GetConnectedTo()` → `IPart` →
     `GetTopologyObject()` → `GetDeviceId()`. That is the KS filter's device id. Remove duplicates (A2DP and HFP often
     have separate filters).
  4. For each filter: `IMMDeviceEnumerator::GetDevice(filter_id)` → `Activate::<IKsControl>` → `KsProperty(KSPROPERTY {
     Set: KSPROPSETID_BtAudio, Id: 0 or 1, Flags: KSPROPERTY_TYPE_GET }, null, 0)`.
     [U: the GUID value from `ksmedia.h`; that `GET` is the request type; that it works without admin rights.
     BTAudioSysTrayTool and ToothTray do this from a user app.]
  5. The popover row shows "Connecting…" / "Disconnecting…" until the watcher reports `IsConnected` flipping, or 10 s
     pass ("Couldn't connect", for 4 s). Then the row is normal again.
  - The connect button exists only for a device with at least one matching endpoint. That needs one
    `EnumAudioEndpoints` when the popover opens; there is no audio watch here.
- **Other devices (mouse, keyboard, controller, phone):** there is no documented call to connect or disconnect a
  paired non-audio device. The OS connects HID devices by itself when they wake. These rows have no button. A click
  on the row opens `ms-settings:bluetooth`.

### 5.5 Glyph and visibility

| State | Glyph |
|---|---|
| No adapter, or `top_bar.bluetooth` off | item hidden |
| Radio `Off` or `Disabled` | `BluetoothOff` (the rune crossed out) |
| Radio `On`, nothing connected | `Bluetooth` |
| Radio `On`, at least one paired device connected | `BluetoothConnected` (the rune between two dots) |
| `Unknown` (first read pending, or the service does not answer) | `Bluetooth` |

One colour like the rest of the bar. `bluetooth::glyph_for(&State) -> Option<Glyph>` (pure).

### 5.6 Threads and idle cost

| Part | Where | Wakes |
|---|---|---|
| Worker | `bluetooth` thread, MTA, blocks on `Receiver<Job>` (WinRT async calls with `.get()` on it) | A job: radio state, radio added/removed, a device event, a UI request (`SetRadio`, `Connect`, `Disconnect`, `PopoverOpen`, `PopoverClosed`, `Stop`). A burst of jobs gives one read. Publishes and posts `WM_APP_BLUETOOTH` only when the published state changed (the `network` worker's rule) |
| Radio watcher, `Radio.StateChanged` | system thread pool, handler sends a job | Adapter or radio changes only |
| Paired AEP watcher | system thread pool | Pair/unpair, connect/disconnect, name change [U: S2 counts the rest] |
| Battery watchers, GATT objects | only while the popover is open | Battery updates |
| Timers | none | The 10 s connect deadline is a `recv_timeout` on the worker, only while an attempt runs |

The thread runs while `top_bar.bluetooth` is on.

### 5.7 Popover

Width 300 at scale 1.0. Layout rules as in the network popover.

- First row: "Bluetooth", a switch (a rounded track and a round knob from two rounded quads; on = filled), and the pin
  button. A click or Space on the switch calls `SetRadio`. The switch shows the new state at once, then follows the
  radio (it snaps back if the call fails).
- Radio off: one dimmed line "Bluetooth is off".
- Radio on: up to 8 device rows, connected first, then by name. Each row has the kind glyph (§7), the name, and a
  second dimmed line: "Connected · 80 %", "Connected", "Not connected", "Connecting…". Audio devices get a text button
  "Connect" or "Disconnect" at the right end.
- Last row: "Bluetooth settings…" opens `ms-settings:bluetooth`.
- Keys: Up/Down/Tab walk the switch, the buttons and the settings row. Enter or Space presses. Esc closes.

### 5.8 Failures

| Case | Behaviour |
|---|---|
| Bluetooth service (`bthserv`) stopped or restarting | The watchers report `Stopped`/`Aborted`. The worker drops them, publishes `Unknown` (glyph `Bluetooth`), and binds again on the next radio-watcher event, at most once per 5 s. No loop without an event |
| `GetDefaultAsync` fails | Item hidden. One `warn`. The radio watcher's next `Added` tries again |
| `SetStateAsync` fails or is denied | The switch snaps back. One `debug` line with the `RadioAccessStatus` |
| KS reconnect/disconnect returns an error, or no filter is found | Row shows "Couldn't connect" for 4 s. The button then reads "Settings…", which opens `ms-settings:bluetooth` |
| Wake from sleep (`PBT_APMRESUMEAUTOMATIC`) | `Job::Rebind` (watchers may have stopped during sleep [U]) |
| A device name with control characters or 200 characters | Cleaned like media titles, capped at 64 |

---

## 6. System stats

### 6.1 Values and sources

| Value | Call | Maths | Cost per sample [U: measured by T1's example] | Notes |
|---|---|---|---|---|
| CPU % | `GetSystemTimes(&idle, &kernel, &user)` | `1 − Δidle / (Δkernel + Δuser)` (kernel time includes idle). A zero or negative denominator keeps the last value | ~1 µs | It counts time, not work. Task Manager's "% Processor Utility" also accounts for clock boost, so under turbo it reads higher than ours [U: by how much on the owner's CPU]. §11 D7 |
| Memory | `GlobalMemoryStatusEx` | used = `ullTotalPhys − ullAvailPhys`; percent = used / total | ~1 µs | Close to Task Manager's "In use" [U] |
| GPU % | `D3DKMTQueryStatistics` | Once per adapter: `Type = D3DKMT_QUERYSTATISTICS_ADAPTER` → `QueryResult.AdapterInformation.NodeCount`. Per sample, per node `i`: `Type = D3DKMT_QUERYSTATISTICS_NODE`, `QueryNode.NodeId = i` → `QueryResult.NodeInformation.GlobalInformation.RunningTime` (100 ns units). Node load = ΔRunningTime / Δwall. **GPU % = the busiest node**, clamped to 0..100 (Task Manager's overall GPU figure is the busiest engine) | (1 + nodes) kernel calls, nodes about 6 to 12 [U] | Vendor-neutral, no admin. A counter that goes backwards (driver reset) restarts the baseline. **Measured: about 90 µs per node call whatever the node, and 13 of an RTX 5080's 16 nodes stay under 0.5 % load at idle**, so only the *active* nodes are read per tick; all nodes are read at the first reads and every 20 s, and the busiest node and the nodes that ran at least 5 % of the time since the previous full scan are the next active set. A node that starts working is seen within 20 s |
| GPU temperature | `D3DKMTOpenAdapterFromLuid` once → `D3DKMTQueryAdapterInfo(hAdapter, KMTQAITYPE_ADAPTERPERFDATA = 62, &D3DKMT_ADAPTER_PERFDATA { PhysicalAdapterIndex: 0, .. })` | `Temperature / 10` °C (deci-Celsius). 0 means "not reported" | 1 call | WDDM 2.4+, filled by the driver. It is the value Task Manager shows for dedicated GPUs [U: the RTX 5080 driver reports it]. `KMTQAITYPE_ADAPTERPERFDATA_CAPS = 63` gives `TemperatureMax`, used as the top of the popover graph (else 100 °C). The enum values come from the WDK header; check them against `windows` 0.62.2 |
| Network ↓/↑ | Sum `InOctets`/`OutOctets` over interfaces where `InterfaceAndOperStatusFlags.HardwareInterface` is set, `FilterInterface` is not, and `OperStatus == IfOperStatusUp`. **`GetIfTable2` (about 0.7 ms) only builds the list of those interfaces**; each tick reads just them with `GetIfEntry2` (one per interface). The list is rebuilt on a `NotifyIpInterfaceChange` notice or when a listed interface is gone or no longer up, never on a timer. The rate is not the sum's delta: each interface's growth since its own previous read is added to a running total, so an interface that joins the list (its counters hold what it moved since the boot) or leaves it never makes a spike or a drop | Δ bytes / Δs | about 70 µs with one interface up | Only while `stats_net` is on or the popover is shown |
| CPU temperature | **out** | | | There is no clean way: real sensors need a kernel driver (WinRing0 is flagged by Defender). WMI `MSAcpi_ThermalZoneTemperature` needs admin and reports an ACPI zone that is often fixed or wrong |

- **NVML is not used.** D3DKMT gives both GPU values vendor-neutrally, without loading `nvml.dll` (several MB, about
  100 ms to initialise).
- **Which GPU:** the high-performance adapter, i.e. the first non-software adapter of
  `gpu_pick::by_preference(HighPerformance)` (the one games use). On the owner's PC that is the RTX 5080. Its LUID is
  kept. A display change re-picks it.
- **Name:** `DXGI_ADAPTER_DESC1::Description`, trimmed ("NVIDIA GeForce RTX 5080"), shown in the popover only.

### 6.2 When it samples (the gate)

One pure function, `stats::rate(&Gate) -> Rate` (`Off` | `Every(Duration)`), drives the worker:

```text
Gate { setting, any_value_on, shown_on_a_visible_bar, popover_shown, display_on, unlocked, awake, interval }
Off   if !setting or !awake or !unlocked or !display_on
Off   if !popover_shown and !(any_value_on and shown_on_a_visible_bar)
1 s   if popover_shown
interval (1..5 s, default 2) otherwise
```

- `shown_on_a_visible_bar`: some top bar placed the item (it fitted; `compose` reports it) **and** that bar's monitor
  does not run a fullscreen app (`FullscreenState`, per monitor). With a game fullscreen on the primary monitor and the
  secondary bar showing stats, sampling continues at the bar rate: the owner can watch GPU temperature on the other
  screen. With every such bar behind a fullscreen app, it stops (§11 D9).
- `popover_shown`: the stats popover is open, or pinned and not hidden by a fullscreen app (`Content::visibility`).
- `display_on`: `GUID_CONSOLE_DISPLAY_STATE` (`{6FE69556-704A-47A0-8F24-C28D936FDA47}`; 0 off, 1 on, 2 dimmed counts as
  on). Registered with `RegisterPowerSettingNotification` on the app window only while `top_bar.stats` is on. It goes
  in `refraction_triggers.rs` next to the battery registrations (`Triggers::set_display`). It is "off" only when
  every display sleeps.
- `unlocked`: `WM_WTSSESSION_CHANGE` lock (7) / unlock (8), and console or remote disconnect (2, 4) / connect (1, 3).
  These are already registered.
- `awake`: `PBT_APMSUSPEND` / `PBT_APMRESUMEAUTOMATIC` (already received).
- The app calls `dbb_win::stats::set_rate(rate, wanted)` whenever an input changes. `wanted` is the set of values to
  read: the bar's values, or all of them while the popover is shown.

### 6.3 The worker and its timer

- `stats` thread, started when `top_bar.stats` turns on and stopped when it turns off. Between those it sleeps in
  `WaitForMultipleObjects([job_event, timer])`. Jobs (`SetRate`, `Stop`) sit in a mutex queue.
- The timer is a waitable timer: `CreateWaitableTimerExW` (not high-resolution, so Windows can coalesce it).
  `SetWaitableTimerEx(due = −interval, period = interval, TolerableDelay = interval / 10)` lets Windows merge our wake
  with others. `Rate::Off` cancels it (`CancelWaitableTimer`); the thread then has no wake source but its job event.
- Resuming from `Off`: one baseline sample at once (CPU and GPU need two points; deltas over a pause would mix in the
  pause). The first shown value then comes 500 ms later, and the normal period follows.
- Each tick: read the wanted values, push a `Sample { at: Instant, cpu, ram_used, ram_total, gpu, gpu_temp_c, net_down,
  net_up }` (each `Option`) into a ring of 128 under a mutex, and call `notify` (posts `WM_APP_STATS`) **only when** the
  popover is shown or a shown bar text changed (§6.4 rounding). In graph style every tick notifies (the bars move).
- Measurement: each sample's thread CPU time (`QueryThreadCycleTime` delta, converted to µs with the
  `QueryPerformanceFrequency`-calibrated rate) and wall time go to `DBB_TRACE` (`stats-ticks`, `stats-us` p50 and max
  per minute).

**Budget:**
- One sample of CPU, memory, GPU and GPU temperature: **≤ 0.3 ms thread CPU at p95**. With the network rate: **≤ 0.5 ms**.
- The UI side of one tick that changes the bar text: **≤ 0.5 ms UI-thread CPU** (re-rasterising at most five short
  labels, one present per bar that shows the item) [U: measured in T3].
- At the default 2 s and text style that is under 0.05 % of one core. If T1 measures over budget, the costly value
  (likely the network table or the GPU node loop) is read every second tick instead, and the doc records it.

### 6.4 In the bar

- **Text style** (default): one segment per value, in this order: CPU, memory, GPU, GPU temperature, network. A glyph
  stands for the component, the value follows it at full opacity (owner, 2026-12-10: glyphs replace the `CPU`/`RAM`/`GPU`
  labels; no plate behind them):
  - `[chip] 12%`, `[memory stick] 41%`, `[card] 40%` (glyphs of §7, box 16 px);
  - the GPU temperature belongs to the GPU: after the GPU's value, a **divider** (1 px wide, 55 % of the text's line height,
    the measured image less its two paddings; ink at 28 %), a **thermometer** (box 12 px, three quarters of the others) and the value in **dimmer ink** (62 %, the
    thermometer too): `[card] 40% | [thermometer] 62°`;
  - the temperature **without the GPU's load** (the GPU does not report it, or `stats_gpu` is off) follows a GPU glyph of
    its own, with no divider, and keeps the thermometer and the dimmer ink: `[card] [thermometer] 62°`;
  - network: `↓1.2M ↑80K`, in bytes per second with K/M/G, one decimal under 10. No glyph: the arrows stay text, since they
    are part of the one string whose cell is fixed, and a glyph pair would add a second cell for nothing.
  - Gaps (scale 1.0): 8 px between segments; 2 px between a glyph and its value; 1 px between the thermometer and its value;
    5 px before the divider and 1 px after it (the thermometer's box carries about 2.8 px of empty room on each side).
    In high contrast the divider, the thermometer and the temperature are drawn at full opacity, in the bar's ink.
- **Fixed width:** each value cell is as wide as its widest form (`100%`, `100°`, `↓999M ↑999M`, measured once per
  scale), and values are right-aligned in it. The glyphs, the divider and the gaps have fixed widths, so the item's width
  changes only when the set of values changes, and a tick never moves the items around it.
- **Graph style:** the glyph, then a 29 px wide sparkline of the last 10 samples, as 10 vertical quads 2 px wide,
  1 px apart, height 14 px. The temperature and the network stay text: after the GPU's sparkline the temperature keeps
  its divider, thermometer and dimmer value. The sparkline is quads only; the glyphs are four images (slots
  `IMAGE_STATS_GLYPH`..), rasterised again only when their size or their drawing changes.
- **Rounding with hysteresis** (`stats::shown`, pure): a shown percentage changes only when the new one differs by 2
  points or more, or when the new one is 0 or 100. A temperature changes on 1 degree. This stops a 12/13/12 flicker
  from redrawing the bar every tick.
- **Units:** `top_bar.stats_temp_unit` decides: Celsius (default) or Fahrenheit (owner, 2026-12-10; the earlier
  `LOCALE_IMEASURE` detection is gone, so there is no "Auto"). The bar's widest temperature (`100°` or `212°`) follows the
  unit, and the popover reads the unit the app last heard (`stats::set_fahrenheit`).
- A value whose source failed (no GPU temperature reported) is dropped from the item at the next layout. A value not
  read yet shows `–`.
- One plate around the whole item. Click: the popover.

### 6.5 Popover

Width 300 at scale 1.0. A section per value, each two lines: the name left and the current value right, then a graph
28 px high across the width.

| Section | Value text | Graph |
|---|---|---|
| CPU | `12 %` | 0..100 % |
| Memory | `11.2 of 31.9 GB · 35 %` (GiB, labelled GB as Windows does) | 0..100 % |
| GPU, with the adapter name dimmed under it | `40 %` | 0..100 % |
| GPU temperature | `62 °C` | 20 °C..`TemperatureMax` (or 100) |
| Network | `↓ 1.2 MB/s  ↑ 80 KB/s` | both series, ↑ at half opacity; scale: the window's maximum, at least 1 MB/s |

- A section whose source is unavailable is left out. All available sections show, whatever the bar's `stats_*` keys
  say (the popover reads everything while it is shown).
- Graphs are vertical quads, one per slot, in the bar's ink colour at 60 %, on a faint track (the hover plate's
  colour). 60 slots of 1 s each: the last minute.
- **Slots** (`stats::slots(history, now, 60, 1 s)`, pure): each slot takes the newest sample inside it. An empty slot
  repeats the previous slot when that sample is at most 2.5 × the bar interval old (so 2 s bar samples fill the
  1 s slots the popover had not yet sampled); otherwise it is a gap with no quad (sampling was off).
- The first row has "System" and the pin button. The last row is "Task Manager…", which starts `taskmgr.exe`
  through the dbb menu's code (`ShellExecuteExW` on the launch thread).
- Keys: Tab/Up/Down reach the settings row, Enter or Space presses it, Esc closes. `external_changed` on every
  `WM_APP_STATS` redraws.

### 6.6 Failures

| Case | Behaviour |
|---|---|
| `D3DKMTQueryStatistics` fails, or the node count is 0 | GPU % left out. One `warn` per worker start |
| Temperature 0, or `KMTQAITYPE_ADAPTERPERFDATA` refused (driver older than WDDM 2.4, a basic display driver) | GPU temperature left out |
| A GPU counter goes backwards (driver reset, TDR) | The baseline restarts. That tick shows the last value |
| The picked adapter disappears (display change, eGPU unplug) | Re-pick at the next `WM_DISPLAYCHANGE`. Until then GPU values are left out |
| `GetIfTable2` fails | Network left out for that tick |
| The worker panics | `catch_unwind` around the sample. It publishes `available = false` (item hidden), logs `error`, and the thread ends. The next `top_bar.stats` change starts it again. No restart loop |
| Every value unavailable | Item hidden, timer off |

---

## 7. Glyphs

All of them drawn by us on the 24-unit grid (`glyph/set/`), at least 1.5 units from the edge, and rasterised at 11..48 px
by the existing tests. A new file `glyph/set/peripherals.rs` keeps `set/mod.rs` under the size limit.

| Glyph | Drawing |
|---|---|
| `Bluetooth` | The rune as a stroked path (half width `HW`): a vertical from (12, 3) to (12, 21), then (7, 7.5) → (17, 16.5) → (12, 21) and (7, 16.5) → (17, 7.5) → (12, 3). A widely used indicator symbol, drawn from scratch (the Bluetooth word and figure marks belong to the Bluetooth SIG; OS status indicators use the rune) |
| `BluetoothOff` | `Bluetooth` with a slash from (4, 4) to (20, 20), the rune cut away 1 unit around the slash (`Op::Sub`) |
| `BluetoothConnected` | `Bluetooth` plus two dots, radius 1.4, at (4.5, 12) and (19.5, 12) |
| `Headphones` | A headband arc (radius 7.5 around (12, 13), from 200° to 340°), two rounded-rect cups (3.5 × 6, radius 1.5) at the arc ends |
| `Gamepad` | A rounded body (18 × 10, radius 5) as an outline, a small cross on the left, two dots on the right |
| `Mouse` | A tall rounded outline (10 × 16, radius 5), a short wheel line from the top centre |
| `KeyboardDevice` | A wide rounded outline (20 × 11, radius 2), two rows of three dots, a space bar line |
| `Phone` | A tall rounded outline (10 × 18, radius 2.5), a short bar near the bottom |
| `DeviceOther` | A rounded square outline (14 × 14, radius 3) with a dot in the middle |

The keyboard item uses text in the bar. The stats item has four glyphs of its own (owner, 2026-12-10), in `glyph/set/stats.rs`
(tests in `glyph/tests/stats.rs`), inside 2.3 to 21.7 like the table above, outline walls 1.5 units:

| Glyph | Drawing |
|---|---|
| `StatCpu` | A chip: a rounded square outline (11.2 wide, radius 1.6), a filled square inside it (4.6 wide), and two pins (half width 0.8) on each of the four sides, at ±2.6 from the middle |
| `StatGpu` | A graphics card: a wide rounded outline (18.8 × 11.2, radius 2), two fan rings (radius 2.9, hole 1.5) at x 8.2 and 15.8, and a connector bar (11 × 2.2) under the card with a gap |
| `StatMemory` | A memory stick: a long outline (18.8 × 9.6, radius 1.2), three small filled chips inside, a notch cut in the middle of the bottom wall, and two pairs of contact teeth under it |
| `StatTemp` | A thermometer: a solid tube (half width 2.3) over a bulb (radius 5), with two short ticks on its right. The bar draws it at 12 px against 16 px for the other three |

The sheet test (`target/glyph-sheet.png`) shows them at 20 and 16 px beside the speaker and the Wi-Fi fan, then as the bar
lays them out with text.

---

## 8. Unverified behaviour and the checks that settle it

The last column is the state after the builds and the audit of 2026-12-10. What a spike measured or a build now relies on is
stated plainly; `[U]` is what only the owner's PC can settle (the owner runs it; nothing here is checked by a desktop test).

| # | Claim | Settled by | State |
|---|---|---|---|
| K1 | `HSHELL_LANGUAGE` reaches a `RegisterShellHookWindow` window on build 26300 when another process switches layout, with the HKL in `lParam` | S1 | Built on: `keyboard::language_changed` re-reads the layout and refreshes the list after 300 ms (the HKL is not trusted, the layout is read). `[U]` the owner switches with Alt+Shift in Notepad and sees the bar change within 100 ms |
| K2 | `ITfLangBarEventSink::OnThreadItemChange` / `OnSetFocus` fire for another process's switch | S1 | `OnThreadItemChange` is the sink's signal. `OnSetFocus` fires on **every** focus change in any app, so the sink ignores it (it woke the UI, a layout read and a popup update, for nothing; a foreground change is followed by `WM_APP_FOREGROUND`). The app wakes the popup only while the keyboard popover is open (`keyboard::popover_open`). Tested on the sink object |
| K3 | `WM_INPUTLANGCHANGE` reaches a hidden top-level window of ours in global mode (expected: no) | S1 | Not relied on: no window of ours listens for it |
| K4 | `PostMessageW(focus, WM_INPUTLANGCHANGEREQUEST, 0, hkl)` switches Notepad, Arc, Windows Terminal, Settings (UWP), a game; in global mode the switch becomes global; it is dropped for an elevated window | S1 | Built: A for layouts. A post an elevated window refuses (`ERROR_ACCESS_DENIED`) goes to B at once in global mode (`keyboard::hand_over`, tested with a fake `apply`); a post that was accepted but had no effect gets B after the 250 ms re-read. `[U]` which classes take A (Notepad, Arc, Windows Terminal, Settings, a game, an elevated Task Manager) |
| K5 | `ActivateProfile(.., TF_IPPMF_FORSESSION)` switches the foreground app from our background thread | S1 | Built (`tsf::activate` on the keyboard thread). `[U]` the effect on a TIP in a running app |
| K6 | `GetGUIThreadInfo().hwndFocus` gives the right input thread for a UWP frame and a console | S1 | Built (`input_thread`, `focus_of_thread`). A target without a thread (the window is gone) is refused, not read as the foreground thread. `[U]` a UWP frame and a console |
| K7 | TSF list order equals Settings order; read cost (budget 5 ms) | S1 | Measured: about 2 ms cold, 0.3 ms warm, inside the budget. The list needs the filter of §4.4 ("Touch Input Correction" is enabled with `langid 0`). `[U]` that the order equals Settings' |
| K8 | `WM_SETTINGCHANGE` with `SPI_SETTHREADLOCALINPUTSETTINGS` comes when the per-window switch changes | S1 | Built on: the app reads the mode again on that message (`keyboard::input_settings_changed`, the list refresh). The mode is also read each time the popover opens, so a missed message costs at most one pick. `[U]` that Windows sends it |
| B1 | Radio enumeration, `RequestAccessAsync` = `Allowed`, `SetStateAsync` work from dbb (unpackaged x64) | S2 | Built (`bluetooth/radio.rs`). `[U]` the access status and a switch of the radio on the owner's PC |
| B2 | The paired-filter AEP watcher triggers no inquiry, no audio stutter, and fewer than 1 raw event a minute at idle | S2 | Measured: no inquiry with `IssueInquiry:=False` (16 ms against 30 s without). The radio and battery watchers have all their handlers now (`Updated` for the radio, `Removed` for the battery). `[U]` no stutter, and 0 `bluetooth-posts` in 10 idle minutes with `DBB_TRACE` |
| B3 | `IsConnected` changes arrive as `Updated` | S2 | Built on (`devices.rs`). `[U]` a headset connect and disconnect |
| B4 | The battery property exists for the owner's headset (HFP), and for LE devices | S2 | Built (`battery.rs`, the property `{104EA319-…} 2`). `[U]` the owner's headset and LE devices |
| B5 | Cached GATT battery read works on the owner's LE mouse and controller; Xbox controller appearance value | S2 | Built (cached reads only; each `GattDeviceService` is closed after its read, so no GATT session stays open). `[U]` the owner's mouse and controller |
| B6 | `KSPROPSETID_BtAudio` reconnect and disconnect work without admin rights (GUID, request type) | S2 | Built (`audio.rs`). `[U]` a headset connect and disconnect from the popover without admin rights |
| T1 | Per-sample cost of each source, and the node count, on the owner's PC | T1 example |
| T2 | D3DKMT temperature equals Task Manager's on the RTX 5080 | T1 example, owner |
| T3 | UI cost of a tick | T3 trace |
| T4 | `windows` 0.62.2 has the `Wdk_Graphics_Direct3D` items and `KMTQAITYPE_ADAPTERPERFDATA = 62` | T1 compile |

**S1 `spikes/layout-probe`** (one binary, no input sent, no foreground taken):
- `layout-probe watch` prints, with timestamps, every K1/K2/K3 signal and the foreground's layout read (§4.2), until
  Ctrl+C. The owner switches with Alt+Shift and Win+Ctrl+Space in each listed app, and toggles the per-window setting.
- `layout-probe switch --after 3 post|tsf <index>` waits 3 s (the owner clicks the target app meanwhile), then
  applies entry `<index>` of the printed list by the chosen method and prints the layout read 60 and 250 ms later.
- `layout-probe list` prints the TSF list, the fallback list, and the time each took.

**S2 `spikes/bt-probe`**:
- `radios` prints the radios, the access status and the state; `radio on|off` sets it.
- `watch` runs the AEP watcher of §5.2 for N minutes, printing every raw event and an event count per minute.
- `battery` prints, for each connected device, the property of §5.3 (1) on every devnode of its container and the
  cached GATT value.
- `connect <name>` / `disconnect <name>` run §5.4 and print each step's result.
- The owner runs `watch` with the headset playing music and listens for stutter when it starts.

Both spikes run on the owner's PC with the owner present. Neither opens a window on the primary monitor or moves the
mouse.

---

## 9. Build plan

Waves run in order. Packages inside a wave run in parallel and own disjoint files. Checks follow the ladder in
`AGENTS.md`: `cargo test -p` and `cargo clippy -p` for the touched crates once at the end,
`tools\style\check.ps1 <touched paths>` with its result line in the report, and desktop checks only where listed,
under the secondary-monitor rules.

| # | Wave | Package | Files (owned) | Acceptance |
|---|---|---|---|---|
| W0 | 0 | **Features** (coordinator) | root `Cargo.toml` (§3.4) | `cargo check --workspace` |
| S1 | 0 | **Layout spike** | `spikes/layout-probe/**`, workspace member line in the root `Cargo.toml` (after W0) | Owner runs §8 S1 and the report fills K1..K8. It decides §4.3's source (2, 3 or neither) and §4.5's method table |
| S2 | 0 | **Bluetooth spike** | `spikes/bt-probe/**` (member line as S1) | Owner runs §8 S2 and the report fills B1..B6. It decides watcher vs per-device events (§5.2) and the battery sources (§5.3) |
| C1 | 1 | **Config and settings rows** | `crates/dbb-config/src/{lib.rs, json/reader.rs, json/write.rs, json/diff.rs, preset/keys.rs}`, `crates/dbb-config/src/json/tests/items.rs`, `crates/dbb-settings/src/rows/table.rs`, `crates/dbb-settings/src/rows/tests/keys.rs` | Pure tests: every key of §3.2 parses, defaults, clamps `stats_interval` to 1..5 with a warning, takes the default with a warning for an unknown `keyboard_label`/`stats_style`, round-trips, appears in `changed_keys`; the preset key walk passes (all new keys in `PRESET_KEYS`); rows exist with the "usable only while" conditions (`when(...)`); the release defaults test passes unchanged. `cargo test -p dbb-config -p dbb-settings`, clippy |
| G1 | 1 | **Glyphs** | `crates/dbb-win/src/glyph/{mod.rs, set/mod.rs (match arms only), set/peripherals.rs}`, `crates/dbb-win/src/glyph/tests/peripherals.rs` | Pure: the nine glyphs of §7 rasterise at 11..48 px with ink inside the box and 1.5 units clear of the edge (existing harness); `BluetoothOff` has no ink on the slash's cut band. `cargo test -p dbb-win glyph`, clippy |
| K1 | 1 (after S1) | **Keyboard OS layer** | `crates/dbb-win/src/keyboard/{mod.rs, read.rs, tsf.rs, names.rs, switch.rs, watch.rs}`, `keyboard/tests.rs`, one `pub mod` in `crates/dbb-win/src/lib.rs`, `crates/dbb-win/examples/keyboard-dump.rs` | Pure: `codes` (§4.1 rules 1..3: FR/EN, EN-US/EN-GB, FR1/FR2, three-letter fallback); `klid_of` (`0x040C040C` → `0000040C`, `0xF0020409` → via a layout-id table); `input_thread` choice; HKL → entry match (exact, then LANGID); switch method choice (kind × mode × elevated); name cleaning (control characters, 64 cap). The registry-change debounce (300 ms) as a pure step. `cargo test -p dbb-win keyboard`, clippy. Owner: `cargo run -p dbb-win --example keyboard-dump` prints the list and one line per change while the owner switches layouts; idle 2 minutes prints nothing |
| B1 | 1 (after S2) | **Bluetooth OS layer** | `crates/dbb-win/src/bluetooth/{mod.rs, worker.rs, state.rs, radio.rs, devices.rs, battery.rs, audio.rs}`, `bluetooth/tests/{mod.rs, state.rs, worker.rs}`, one `pub mod` in `lib.rs`, `crates/dbb-win/examples/bt-dump.rs` | Pure: `kind_of` (table of §5.2); battery byte parse (0..=100, else `None`); device order (connected, then name); state diff (a repeat does not notify); worker loop with a fake `Backend` (the `network` test pattern): job coalescing, stop generation, `Connect` → `Connecting` → `Connected` or `Failed` after the deadline, radio off drops connected flags; AQS string equals the one in §5.2. `cargo test -p dbb-win bluetooth`, clippy. Owner: `bt-dump` prints radio and devices, follows a headset connect/disconnect and the radio switch; idle 10 minutes: no output |
| T1 | 1 | **Stats OS layer** | `crates/dbb-win/src/stats/{mod.rs, worker.rs, cpu.rs, gpu.rs, net.rs, ring.rs}`, `stats/tests.rs`, one `pub mod` in `lib.rs`, `crates/dbb-win/examples/stats-dump.rs` | Pure: CPU delta maths (zero and negative denominators); GPU node load and max with a counter that goes backwards; deci-Celsius → °C; net delta with a counter reset; ring of 128 (wrap, newest first); `Rate` change cancels/arms (a fake timer); a baseline after resume shows no value until the second sample. `cargo test -p dbb-win stats`, clippy. Owner: `stats-dump --seconds 30` prints the values once a second and the per-sample µs (p50, max) of each source, next to Task Manager; this fills T1, T2 and T4 |
| X1 | 2 | **Shared wiring** (one agent) | `crates/dbb-shell/src/{msgs.rs, app.rs (and the `app/` files it needs), refraction_triggers.rs, trace.rs, main.rs (mods)}`, `apps/hook/{mod.rs, tracker.rs}` (`HSHELL_LANGUAGE` → `Action::Language`, only if S1 chose source 2), `top_bar/compose/{mod.rs, status.rs}`, `top_bar/bars/{paint.rs, plates.rs}`, `popover/mod.rs` (`Request::{Keyboard, Bluetooth, Stats}`, pin ids, `--pin-popover`), **stubs**: `crates/dbb-shell/src/{keyboard.rs, bluetooth.rs, stats.rs}`, `top_bar/stats_item.rs`, `popover/{keyboard, bluetooth, stats}/mod.rs` (compiling `Content`s with a title row only) | Pure: compose places the right group in the order of §3.1 and drops it in that order on a ladder of widths; plates for the three items; stats item width does not change between two value sets of equal kinds; `stats::rate` gate table of §6.2 (every row); the last-foreground rule skips our own windows. `cargo test -p dbb-shell top_bar stats`, clippy. The three workers start and stop with their settings (`running()` asserted in a test of the settings-apply path where possible) |
| K2 | 3 | **Keyboard item and popover** | `crates/dbb-shell/src/keyboard.rs` (replaces the stub; text, visibility, target, re-read one-shots), `keyboard/tests.rs`, `popover/keyboard/{mod.rs, layout.rs, paint.rs}`, `popover/keyboard/tests/{mod.rs, layout.rs, keys.rs}` | Pure: visibility (one entry hidden, two shown, unknown hidden); label for `code`/`name` (18-character cut); popover layout boxes at 96 and 192 dpi; check on the current entry; 12-row cap with "More in Settings…"; keys (Up/Down/Tab/Enter/Space/Esc); a pick on the current entry closes without a switch; a pick records the target taken at open; pinned pick targets the outside foreground. Clippy. Owner (secondary monitor): Alt+Shift in Notepad updates the bar (with S1's source) within 100 ms; switching apps updates it; picking a layout in the popover and typing in Notepad types in the new layout; elevated Task Manager; one-layout PC hides the item |
| B2 | 3 | **Bluetooth item and popover** | `crates/dbb-shell/src/bluetooth.rs`, `bluetooth/tests.rs`, `popover/bluetooth/{mod.rs, layout.rs, paint.rs, switch.rs}`, `popover/bluetooth/tests/{mod.rs, layout.rs, keys.rs, rows.rs}` | Pure: `glyph_for` (table of §5.5); row texts ("Connected · 80 %", "Connecting…", "Couldn't connect"); 8-row cap and order; the switch's optimistic state and snap-back; button only for audio devices with an endpoint; keys; layout at 96 and 192 dpi. Clippy. Owner: radio off/on from the popover; headset Connect/Disconnect in one click; battery shown for headset, mouse and controller (per S2); idle 10 minutes with `DBB_TRACE`: 0 `bluetooth-posts` |
| T3 | 3 | **Stats item and popover** | `crates/dbb-shell/src/stats.rs` (gate inputs, rounding, formats, slots), `stats/tests.rs`, `top_bar/stats_item.rs` (text and graph segments, fixed cells), `top_bar/stats_item/tests.rs`, `popover/stats/{mod.rs, layout.rs, paint.rs, graph.rs}`, `popover/stats/tests/{mod.rs, layout.rs, graph.rs}` | Pure: hysteresis (12→13 no change, 12→14 change, →0 and →100 always); formats (`12%`, `62°`, °F under US measure, `↓1.2M ↑80K`, GB with one decimal); fixed cell widths from the widest strings; graph-style quads (10 bars, heights); `slots` (fill and gap rules of §6.5); popover sections left out when unavailable; graph scale for temperature and network. Clippy. Owner: values beside Task Manager (CPU within the D7 note, GPU within 5 points, temperature equal); `DBB_TRACE` checks of §9.1 |
| W4 | 4 | **Milestone check and docs** (coordinator) | `docs/status-items-extra.md` (as built), `docs/visual-design.md` §4 rows, `docs/shell-design.md` §6.4 row and §7.2 keys, `CREDITS.md` (§10) | Full suite once. Owner checks of §9.1 |

X1 is the only package that touches the app loop, compose, paint and the popover registry. K2, B2 and T3 call into their
own modules and the OS layers only.

### 9.1 Owner idle checks (`DBB_TRACE`, after W4)

| Situation | Expected |
|---|---|
| All three on, 10 minutes at the desktop, nothing touched | `keyboard-posts` 0, `bluetooth-posts` 0, `stats-ticks` = 300 (2 s), UI wakes from `WM_APP_STATS` at most 300 |
| Stats on, screen off by power settings for 5 minutes | `stats-ticks` 0 while off |
| Stats on, Win+L for 5 minutes | `stats-ticks` 0 while locked |
| Stats on, a fullscreen game on the primary monitor, the secondary bar showing stats | ticks continue at 0.5 Hz (D9) |
| Stats on, a fullscreen game on the primary, with `monitors = primary` (no bar on the secondary) or a fullscreen app on both monitors | `stats-ticks` 0 |
| Stats popover pinned on the secondary monitor | about 1 tick a second |
| Stats off | no `stats` thread (Process Explorer thread list) |

---

## 10. Credits to add (`CREDITS.md`, in W4)

Behaviour and technique only, no code:

- **ToothTray** and **BTAudioSysTrayTool**: connect or disconnect a paired Bluetooth audio device from a user app
  by walking the audio endpoint's device topology to the driver's KS filter and sending `KSPROPERTY_ONESHOT_RECONNECT`
  / `KSPROPERTY_ONESHOT_DISCONNECT` (`KSPROPSETID_BtAudio`).
- **System Informer** (and Task Manager's figures): GPU load from `D3DKMTQueryStatistics` node running times, the
  overall figure being the busiest engine.
- **Community battery tools** (PowerShell `Get-PnpDeviceProperty` recipes, bluetooth-battery-tray): a Bluetooth
  headset's HFP battery level is stored as the device property `{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2` on its
  Hands-Free devnode (only if D5 is yes).
- Layout switchers in general (Punto Switcher and others): post `WM_INPUTLANGCHANGEREQUEST` to the focus window of
  another app to change its layout.

---

## 11. Decisions for the owner

**Answered (owner, 2026-12-10):** every recommendation is taken (D1–D11 all **(a)**).

| # | Decision | Options | Recommendation |
|---|---|---|---|
| D1 | Order in the right group | (a) `… chevron, stats, volume, Bluetooth, network, battery, keyboard, bell` (§3.1); (b) keyboard next to the clock side like Windows (innermost); (c) stats left of the tray row | **(a)**: stats goes first on a narrow bar, the keyboard code stays near the edge like macOS's input menu, and the chevron still never moves |
| D2 | Keyboard label | (a) two-letter code with the §4.1 disambiguation (`FR`, `EN-US`, `FR2`); (b) Windows-style three letters (`FRA`, `ENG`); (c) the layout name | **(a)**, with (c) as the `keyboard_label = name` setting |
| D3 | If S1 finds no cross-process change signal | (a) accept: updates on app switch and on our own pick (a hotkey switch shows at the next app switch); (b) also hook the layout hotkeys in the launcher's existing keyboard hook (a change to `dbb_launcher`, works only while that hook is installed); (c) a 500 ms poll while the item is shown | **(a)** first, **(b)** as a follow-up if the lag bothers you. (c) breaks the no-polling rule |
| D4 | IME conversion mode (あ/A) | (a) leave it out: show the language, list and switch IMEs; (b) read it through IMM messages to other processes (fragile, undocumented behaviour) | **(a)** |
| D5 | Headset battery through the undocumented device property `{104EA319-…} 2` | (a) read it (read-only, changes nothing, a missing value just shows no battery); (b) documented sources only: no battery for classic headsets, GATT for LE devices | **(a)**: it is the only source for HFP headsets and is what Windows' own Settings shows. Earlier refusals were for calls that change system state |
| D6 | How Bluetooth follows connections | (a) one paired-device watcher while the item is on and the radio is on; (b) per-device `ConnectionStatusChanged` events, with the watcher only while the popover is open | **(a)** if S2 shows no inquiry, no audio stutter and a quiet idle; otherwise (b) |
| D7 | CPU % source | (a) `GetSystemTimes` ("time busy", cheapest; reads lower than Task Manager under boost); (b) PDH `\Processor Information(_Total)\% Processor Utility` (matches Task Manager, loads `pdh.dll`, a few hundred µs a sample [U]) | **(a)**. Revisit if the difference bothers you in the T3 owner check |
| D8 | Stats default values in the bar | (a) CPU, GPU, GPU temperature as text; (b) CPU and memory; (c) all five | **(a)**: a gamer's three; memory and network are one switch away and always in the popover |
| D9 | Stats while a fullscreen game runs on one monitor | (a) keep sampling while another monitor's bar shows the item (you can watch GPU temperature while playing); (b) stop whenever any fullscreen app runs | **(a)**: about 0.3 ms every 2 s, and only when a bar is visible |
| D10 | Hysteresis on the bar numbers | (a) a change of 2 points or more (fewer redraws, ±1 point error); (b) every change | **(a)** |
| D11 | Keyboard and Bluetooth on for existing installs | (a) on (code default true; each hides itself when it has nothing to show); (b) off until turned on | **(a)** |
