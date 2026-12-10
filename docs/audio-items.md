# Audio items: the Sound popover rework and the Microphone item

Design spec, 2026-12-10. Owner's words: "Sound: switch output device and per-app volume: yes + better ux rn every device is
one flat list its not very usable"; "Microphone: mute and in-use indicator: Do it". Owner's PC: desktop, gamer, Discord,
Spotify, games, two monitors, many endpoints (headset, speakers, monitor HDMI/DP audio, Steam Streaming, NVIDIA
Broadcast, Voicemeeter).

Sizes are design units at scale 1.0 and 100 % DPI, as in `visual-design.md`. The popovers use the menu style constants
(`menu/style.rs`: `PAD` 6, `ROW_H` 28, `HEADER_H` 26, `SEPARATOR_H` 11, `ROW_PAD_X` 10, `ICON` 16, `ICON_GAP` 8,
`RADIUS` 14). `[U]` marks an API behaviour nobody here has verified.

## 1. Recommendation

- **Sound popover.** Keep the master row. Replace the flat device list with one **current output row** that expands
  into a short, sorted list of the other outputs, each with a form-factor glyph. Add an **Apps** section with one slider
  per app. A click on a device switches the default output through the undocumented `IPolicyConfig`. The switch hides
  itself when the interface is missing and reports a failed switch in the popover. It never crashes.
- **Roles.** A switch sets console and multimedia. It moves communications only when communications was on the same
  device as console before the switch, so a split the user made on purpose (for example Discord calls on the headset)
  stays.
- **Per-app output device** (`IAudioPolicyConfigFactory`): **out**. The popover links to Windows' "App volume and device
  preferences" page instead.
- **Per-app volume:** the sessions of **every active output**, grouped by app. A row is tagged with its device when that
  device is not the current output, because Discord and games often pick their own device. This runs only while the
  popover is open.
- **Microphone item:** a mic glyph in the right group. A left click mutes or unmutes; a right click opens its popover,
  as the tray chevron does. An orange dot shows while an app captures.
- **In-use source:** the capture sessions of every active input (`IAudioSessionManager2`, state `Active`). **Not** the
  `ConsentStore` registry: on 26200 and later a capture no longer writes it (§5.2).
- **Visibility:** `"active"` by default. The glyph shows while an app uses the mic **or** the mic is muted. `"always"` is
  the other choice.
- **Mute hotkey:** yes, optional, unbound by default, through `RegisterHotKey`. Not through the low-level keyboard hook.

## 2. Requirements and constraints

From the brief, `AGENTS.md` and the code:

- Event-driven, no polling, near-zero idle CPU. Every callback only sends a job to a worker that blocks on a channel. That
  is the pattern of `dbb_win::audio` and `dbb_win::audio::app`.
- Fail safe: an undocumented API that is missing or fails hides its control or shows a message. It never takes the
  process down.
- Clean room: behaviour of other tools is described in our own words; code comes from Microsoft's documentation and the
  facts below.
- Code size: files at most 500 non-blank lines, functions at most 80; tests in sibling files.
- Policy change: `visual-design.md` §4 says the volume and battery popovers use no undocumented API. The owner's "yes"
  to switching reverses that for `IPolicyConfig` only. WP5 updates that row (§11).
- The bar is monochrome (`visual-design.md` §4: no red battery). The orange in-use dot is the one exception asked for
  here (decision D4).
- The settings window has `Toggle`, `Choice`, `Slider` and `Text { presets }` controls only. Lists (hidden devices,
  ignored apps) are edited in the popovers, as `dock.pinned` is edited in the dock.

## 3. The Sound popover

### 3.1 What it shows today

From `popover/volume/` and `dbb_win::audio`, top to bottom:

1. Mute button, slider, level in percent, pin (44 px row).
2. Separator, header "Output".
3. One 28 px row per **active** render endpoint (`EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)`), in the system's
   order, with the `PKEY_Device_FriendlyName` ("Speakers (Realtek(R) Audio)"). The default has a check mark. At most 8
   rows (`MAX_DEVICES`).
4. Separator, "Sound settings…".

Why it is hard to use, on a PC like the owner's:

- **It offers a choice it cannot make.** Rows light up under the pointer but a click does nothing, so every visit ends in
  Settings.
- **Every endpoint, flat, in system order.** Headset, speakers, two monitors, Steam Streaming Speakers, NVIDIA Broadcast
  and three Voicemeeter inputs is 9 rows. The list fills the popover with devices the user never picks.
- **The default can be cut off.** `capped()` keeps the first 8 in system order, so the checked device can be the ninth and
  vanish.
- **Names do not scan.** Friendly names start with the generic part ("Speakers (…)", "Headphones (…)") and the device
  only shows in the parentheses. Several monitors show as "LG ULTRAGEAR (NVIDIA High Definition Audio)" twice.
- **No kind at a glance:** no icon tells a headset from a monitor or a virtual cable.
- **What users adjust most is missing:** the game is too loud against Discord, or Spotify against the game.

### 3.2 New structure

```
┌──────────────────────────────────────────────┐
│ [🔊]  ━━━━━━━━━━━━━━●─────────   64%     [📌] │  master row (unchanged)
├──────────────────────────────────────────────┤
│ [🎧]  Headset  · Arctis Nova 7             ›  │  current output (click: expand)
│   [🔈] Speakers  · Realtek(R) Audio           │  ┐ expanded only: other outputs,
│   [🖥] LG ULTRAGEAR · NVIDIA HD Audio         │  │ physical first, virtual last
│   [≋]  Steam Streaming Speakers               │  │
│   Hidden (2)                                  │  ┘ shows hidden ones dimmed
├──────────────────────────────────────────────┤
│ Apps                                          │
│ [S]  Spotify       ━━━━━━━●──────   70%       │
│ [D]  Discord       ━━━━━━━━━━━●──  95%        │
│      on Headset                               │  tag: not on the current output
│ [G]  Game          ━━━━━━━━━━━━●   100%       │
│ [🔈] System sounds ━━━━━●───────   40%        │
├──────────────────────────────────────────────┤
│ Volume mixer…                                 │  with the Apps section; "(+n)" when apps overflow
│ Sound settings…                               │
└──────────────────────────────────────────────┘
```

Rules:

- **Current output row.** It shows the default render device (console role) with its kind glyph, its name, the adapter
  dimmed, and a chevron (`ChevronRight` collapsed, `ChevronDown` expanded). A click or Enter toggles the list. The
  popover always opens **collapsed**. The expanded state lasts until the popover closes; it is not saved.
- **Expanded list.** It holds the other active outputs, sorted by kind and then by name: headset, headphones, speakers,
  display, digital, remote, virtual, unknown. At most **6** rows; a seventh and later device go behind "More in Sound
  settings…". A click or Enter switches (§4). Devices that are not active (`DEVICE_STATE_DISABLED`, `NOTPRESENT`,
  `UNPLUGGED`) are never listed; the enumeration already leaves them out.
- **Hiding.** A device row shows a small `EyeSlash` button at its right end while the pointer is on it or it has the
  focus. `H` on a focused row does the same. The button adds the endpoint id to `top_bar.volume_hidden`. A last row
  "Hidden (n)" appears when n > 0. A click shows the hidden devices dimmed, each with an `Eye` button that removes it from
  the list. The current output is never hidden from its own row. A hidden device that becomes the default shows there
  as usual. Hiding is ours only: **`SetEndpointVisibility` is never called**, because that disables the device for the
  whole system.
- **Apps section.** One row per app (§6.1): icon 20, name, slider, percent. A click on the icon mutes or unmutes that app.
  A muted app shows its icon at 40 % and its fill in the disabled ink. A row whose sessions are on a device other than
  the current output gets a second line, "on <device short name>", dimmed. The app's slider then sets that device's
  sessions. "System sounds" is always last. Rows keep their order while the popover is open: a new app is added at the
  end, and a gone app's row is removed without the others moving up under the pointer (§6.3). At most **8** app rows;
  beyond that the "Volume mixer…" row says "Volume mixer… (+n)".
- **No apps:** the section is one dimmed row, "No app is playing sound".
- **"Volume mixer…"** opens `ms-settings:apps-volume` [U: the URI on 26300], Windows' page for per-app levels **and**
  per-app output devices. It shows when apps overflow, and always while `top_bar.volume_apps` is on. That keeps
  per-app routing one click away without our own UI (§4.4).
- **No device:** the popover closes as today when no output remains (`State::available` false).
- **Switching unavailable** (§4.3): the device rows show as today (no click action, no hover plate). The first expanded
  row is a dimmed note: "Switch in Sound settings".

### 3.3 Sizes (design units, scale 1.0)

| Part | Size |
|---|---|
| Popover width | `MIN_W` 320 (was 280), `MAX_W` 380; the width only grows for long device names up to `MAX_W`, then names are cut with an ellipsis |
| Master row | 44, unchanged (mute button 30 with a 20 glyph, track 4 high, thumb 16, percent box "100%", pin at the end) |
| Separators | `SEPARATOR_H` 11 |
| Current output row | 32 high; kind glyph 16 at `PAD + ROW_PAD_X`; name in the label style, then " · " and the adapter at 60 % opacity; chevron 12 in a 24 box at the right end, `ROW_PAD_X` from the edge |
| Expanded device row | `ROW_H` 28, indented 12 more than the current row; glyph 16; hide button 20 square at the right end, shown on hover or focus |
| "Hidden (n)" row | `ROW_H` 28, text at 60 % |
| Apps header | `HEADER_H` 26, text "Apps" in the header style |
| App row | 32 high (44 with the "on <device>" line: the second line is 12 high in the small style, under the name); icon 20 in a 28 plate (the mute target); name column 96 wide, cut with an ellipsis; gap 8; track from there to the percent, at least 100; percent box "100%" right-aligned with `ROW_PAD_X` to the edge; track 4 high, thumb 14 |
| Link rows | `ROW_H` 28 each |

Height, 4 apps, collapsed: 6 + 44 + 11 + 32 + 11 + 26 + 4×32 + 11 + 28 + 28 + 6 = **331**. Largest (6 devices, hidden
row, 8 apps with 2 tags): about 700. That fits a 1080-line work area at 100 % but not at 150 % and `top_bar.scale` 1.5.
`place::place` pushes the popover into the work area. **When the popover would be taller than the work area**, the app
rows are capped earlier (the "+n" goes up) and the device rows later (pure `fit_rows(work_h, …)`, tested).

### 3.4 Input

- **Mouse:** the master slider and mute as today. Current row: a click toggles the list. Device row: a click switches; the
  hide button hides. App icon: mute toggle. App track: press and drag, captured as the master slider is. **Wheel** over
  an app row steps that app by 2 %; elsewhere it steps the master, as today.
- **Keyboard ring (Tab):** master slider → mute → current output → (expanded) each device → each app slider → links.
  Up and Down move within the device list and within the apps. Left/Right/Page/Home/End act on the focused slider
  (master or app) with the master's steps. `M` mutes the focused app, or the master when no app has the focus. `H`
  hides the focused device. Enter or Space activates. Esc closes.
- **Pinned popover:** works as today; all sections stay live.

## 4. Output device switching

### 4.1 The interface `[U]`

Windows has no documented call that sets the default endpoint. Every known switcher (the Sound control panel's own
client, EarTrumpet, SoundSwitch, PowerShell modules) uses the policy-config COM class:

| What | Value |
|---|---|
| CLSID `CPolicyConfigClient` | `{870AF99C-171D-4F9E-AF0D-E63DF40C2BC9}` `[U]` |
| IID `IPolicyConfig` (Windows 7 to 11) | `{F8679F50-850A-41CF-9C72-430F290290C8}` `[U]` |
| Method order after `IUnknown` | `GetMixFormat`, `GetDeviceFormat`, `ResetDeviceFormat`, `SetDeviceFormat`, `GetProcessingPeriod`, `SetProcessingPeriod`, `GetShareMode`, `SetShareMode`, `GetPropertyValue`, `SetPropertyValue`, **`SetDefaultEndpoint(PCWSTR device_id, ERole role)`** (vtable slot 13, 0-based), `SetEndpointVisibility(PCWSTR, BOOL)` `[U]` |
| `IPolicyConfigVista` (Vista layout, no `ResetDeviceFormat`) | IID `{568B9108-44BF-40B4-9006-86AFE5B5A620}`, CLSID `{294935CE-F637-4E7C-A41B-AB255460B862}` `[U]`; **not used** (Windows 11 only) |
| Windows 10 variants named in third-party headers | `IPolicyConfig10` `{CA286FC3-91FD-42C3-8E9B-CAAFA66242E3}`, `IPolicyConfig10_1` `{6BE54BE8-A068-4875-A49D-0C2966473B11}` `[U]`: names and layouts are unconfirmed; **not used** |
| Device id | the `IMMDevice::GetId` string (`{0.0.0.00000000}.{guid}` render, `{0.0.1.00000000}.{guid}` capture) `[U: accepted on 26300]` |

Binding: declare the interface with `windows::core::interface` (`#[interface("F8679F50-…")] unsafe trait IPolicyConfig:
IUnknown`) and **all twelve methods in order**, because the vtable order is the contract. Methods we never call take
raw pointers. Only `SetDefaultEndpoint` is called. `windows` is pinned to `=0.62.2`; the macro is in its `windows-core`
`[U]`.

### 4.2 Risk on build 26300 and how it fails safe

- **What protects us.** A COM IID names one fixed vtable. Microsoft changes the IID when it changes a layout, as it did
  for `IAudioPolicyConfigFactory` in 21H2. A QueryInterface for `F8679F50…` that succeeds therefore means the layout
  above. If Microsoft removes or renames the interface, `CoCreateInstance` or the QueryInterface fails with
  `REGDB_E_CLASSNOTREG` or `E_NOINTERFACE`, and we hide the feature. The one way to crash is Microsoft keeping the IID
  while changing the layout. That breaks COM's own rule and has not happened since Windows 7 `[U]`.
- **Probe, no call.** At worker start: `CoCreateInstance(CLSID, CLSCTX_INPROC_SERVER)` plus the cast. Success sets
  `State::can_switch`. No method runs until the user clicks a device.
- **Only enumerated ids.** The worker passes `SetDefaultEndpoint` only an id it got from `EnumAudioEndpoints(…,
  DEVICE_STATE_ACTIVE)` on this worker, re-read right before the call. A device that went away meanwhile is not switched
  to.
- **Effect check.** After `S_OK`, the worker waits up to **1500 ms** (`recv_timeout`, only while a switch is pending,
  then back to `recv`) for `OnDefaultDeviceChanged(flow, eConsole, id)`. Success: the state publishes the new default.
  A timeout or an error HRESULT gives `SwitchStatus::Failed { id, hr }`. The popover shows a dimmed message row,
  "Couldn't switch to <name>. Sound settings…", in place of the expanded list's first row. A click on it opens
  `ms-settings:sound`.
- **Two failures in one run** set `can_switch = false` until dbb restarts. The rows go read-only (§3.2) and one `warn`
  line names the HRESULTs.
- **Kill switch:** `top_bar.volume_switch = false` (§8) skips the probe entirely.
- **Optimistic UI.** The clicked device becomes the current row at once and the list collapses. A failure puts back the
  old row with the message.
- **Option rejected for now: switching in a child process.** `dbb-shell --set-audio-default <id>` would contain even a
  vtable crash, at about 100 ms per switch and one more launch path. It is not needed given the IID rule. It is the
  fallback if a hand check ever crashes (decision D2).

### 4.3 Which roles

`ERole`: `eConsole` (0), `eMultimedia` (1), `eCommunications` (2).

- Windows' Sound control panel "Set Default Device" sets console **and** multimedia. "Default Communication Device" sets
  communications. Games, Spotify and browsers follow console/multimedia. Apps that open "the communications device",
  and Windows' call ducking, follow communications.
- **Discord** lists "Default" as its own choice. Whether that follows console or communications is `[U]`; WebRTC on
  Windows usually offers both "Default" and "Communications" `[U]`. A user who set Discord to a fixed device is not
  affected at all.
- **Rule** (pure `roles_to_set(old_console, old_comms) -> Roles`): always console and multimedia. Communications too
  when `old_comms == old_console`: the user had not split them, so everything moves together, as in Windows 11's quick
  settings `[U]`. Communications stays when it was on another device: the user split it on purpose (headset for calls,
  speakers for the rest).
- The same rule applies to the microphone (capture flow).
- No setting for this (decision D3).

### 4.4 Per-app output device: out

The Settings page "App volume and device preferences" stores a per-process default endpoint through
`IAudioPolicyConfigFactory` (activation class `Windows.Media.Internal.AudioPolicyConfig` via `RoGetActivationFactory`;
`SetPersistedDefaultAudioEndpoint(pid, EDataFlow, ERole, HSTRING)` with the device's full interface path
`\\?\SWD#MMDEVAPI#{0.0.0.00000000}.{guid}#{e6327cad-dcec-4949-ae8a-991e976a79d2}` for render) `[U]`.

Reasons to leave it out:

- **Two IIDs.** `{2A59116D-6C4F-45E0-A74F-707E3FEF9258}` before 21H2 and `{AB3D4648-E242-459F-B02F-541C70306324}` from 21H2
  `[U]`. Microsoft has changed it once and may again.
- **A long vtable of unrelated methods** that must be stubbed in order before the three we would call. A wrong count calls
  another method; EarTrumpet's maintainers describe exactly that failure.
- **The choice persists per executable across restarts** and is invisible outside Settings, so it is easy to forget.
  Many apps pick it up only after they reopen their stream `[U]`.
- **The owner's apps already choose devices themselves.** Discord, games and OBS have their own device pickers.

What we do instead: per-app rows show where an app plays ("on Headset", §3.2), and "Volume mixer…" opens Windows' page,
where the user can change it. Revisit if the owner asks.

## 5. The Microphone item

### 5.1 Item, glyphs, clicks

- **Place:** right group, **left of the speaker**. From the edge inwards: bell, battery, network, volume, **microphone**,
  then the tray row and the media item. The speaker, which the wheel targets most, never moves when the mic glyph comes
  and goes; only what is left of it shifts, as it does when the tray row changes. **Built (WP6):** the display item (the
  sun, `top_bar.display`) is left of the microphone, so the order is bell, battery, network, volume, microphone, display,
  tray row, media. The microphone is next to the speaker because it matters more on a narrow bar: the bar gives up the
  media item, the tray row and the sun before it. The sun shifts by one slot when the microphone comes and goes; it is
  the rarest click of the group. The other order (mic right of the
  speaker, `[🔊][🎤][wifi]`) is decision D6. On a narrow bar the mic is given up after the tray row and before the
  speaker.
- **Box:** `MIC_PX` 18, like `VOLUME_PX`, in a plate `2 × pad` wider. New glyphs, our own drawings: `Glyph::Mic` (capsule
  on a stand) and `Glyph::MicMuted` (the same, crossed by a diagonal like `SpeakerMuted`).
- **In-use dot:** a filled circle 6 in diameter, centred at the glyph box's top-right corner inset by 2. Colour orange
  `#FF9F0A` in both schemes; the high-contrast text colour in high contrast. It shows while at least one app that is
  not ignored captures (§5.2), muted or not. Muted and in use is the case that matters: "Discord is listening, and you
  are muted" shows as the slashed mic with the dot.
- **Visibility** (`top_bar.microphone_show`):
  - `"active"` (default): shown while in use **or** muted.
  - `"always"`: shown whenever a capture device exists.
  - Never shown without an active capture endpoint.
  - With `"active"`, a muted mic always shows, so a mute is never invisible.
  - Discord in a voice channel holds the mic for the whole call, so the glyph is there exactly when mute matters.
- **Left click:** toggle mute (§5.3). **Right click:** the Microphone popover. This is the tray chevron's split, so the
  bar keeps one rule: the fast action on the left, more on the right.
- **No wheel action.** A wheel over the bar must not change the input gain by accident.
- **Tooltip** (the bar's tip, `top_bar/tip.rs`): "Microphone · Muted" or "Microphone · 80 %", then " · in use by Discord,
  OBS Studio" while in use.
- **Plate:** `top_bar.item_background.microphone`, like the other items.
- **Explorer's microphone tray icon** duplicates ours. It has its own `uID`, observed but not recorded
  (`tray/model.rs`). Hiding it while `top_bar.microphone` is on changes the owner decision of 2026-12-06 ("hide only
  the volume"). That is decision D7. The spike (WP0) records its uid first.

### 5.2 In-use indicator: the source

**`ConsentStore` (the brief's known source).**
`HKCU\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone\` holds one subkey per
packaged app and `NonPackaged\<path with # for \>` per desktop app, with `LastUsedTimeStart` / `LastUsedTimeStop`
(FILETIME; Stop 0 means in use now) `[U]`. It is undocumented. A public report (vibe issue #1701, November 2026) says
that **on 26200 with the October 2026 updates a capture no longer writes anything there**; a comment confirms the same
on **26300**, the owner's build. A `RegNotifyChangeKeyValue` watcher would see nothing. **Not used, and no worker is
built for it.** It would also need a thread parked on registry events and a parse of path-mangled key names.

**Capture sessions (documented).** Every shared-mode capture stream through WASAPI, which DirectSound, WinMM, Media
Foundation and WebRTC all use, is an audio session on its capture endpoint:

- For each **active** capture endpoint: `Activate::<IAudioSessionManager2>`, then `GetSessionEnumerator` **first**. The
  manager sends no `OnSessionCreated` before a client has enumerated (documented remark). Then
  `RegisterSessionNotification`.
- For each session: `IAudioSessionControl2` → `GetProcessId`, `IsSystemSoundsSession` (skipped), `GetState`; and
  `RegisterAudioSessionNotification` with an `IAudioSessionEvents` that sends a job on `OnStateChanged` and
  `OnSessionDisconnected`.
- **In use** = at least one session in `AudioSessionStateActive` whose process is not ignored.
- A session that is `Inactive` (stream opened, not started) does not count. `Expired` sessions are dropped.

Reliability:

- Sessions are the mechanism the vibe fix moved to and reported working on 26200 and 26300, including while the
  endpoint is muted.
- **Missed:** exclusive-mode capture `[U: whether it makes a session]`, kernel streaming and ASIO (DAWs, some
  Voicemeeter inputs) `[U]`. That is acceptable for the owner's apps.
- **Attribution:**
  - Chrome and Edge capture in a utility process of the same `chrome.exe` / `msedge.exe`, and grouping by image path
    names the browser.
  - New Teams captures in `msedgewebview2.exe`. For that one image, walk the parent chain (`CreateToolhelp32Snapshot`,
    `PROCESSENTRY32W::th32ParentProcessID`, at most 4 steps, a parent only when its `GetProcessTimes` creation time is
    earlier than the child's, against pid reuse) to the first process that is not `msedgewebview2.exe` `[U]`.
- **Always-on capturers:**
  - NVIDIA Broadcast captures the physical mic all the time, so the dot would never go out.
  - **`top_bar.microphone_ignore`** holds image names (lower case, `nvidia broadcast.exe`) that never count. The popover
    edits it (§5.4).
  - The list is empty by default; the spike reports what the owner's PC holds open at idle.

**Combination:** sessions only. If a later build stops making sessions for some apps, the consent store can come back as
an additive source. That is a new package, not built now.

### 5.3 Mute and level

- **Which endpoint.** The default capture device for `eConsole`. When the `eCommunications` default is a **different**
  device, both are targets: a mute must silence what calls use, and Discord's "Default" may follow either `[U]`.
- **Muted** (for the glyph) = every target endpoint is muted. A click while they differ mutes all of them. A click while
  all are muted unmutes all.
- **Call:** `IAudioEndpointVolume::SetMute(muted, &EVENT_CONTEXT)` with an event context of the mic service (its own
  GUID), so the echo is recognised as in `dbb_win::audio`.
- **What the mute does:** it is the mute of Windows' Sound control panel, "Levels" tab. The audio engine delivers silence
  to every shared-mode capture client. Exclusive-mode streams get it only when the endpoint has a hardware mute `[U]`.
  Apps keep their session (the dot stays); Discord's own mute icon does not change, and its voice activity simply hears
  nothing.
- **Level** (popover slider) = `SetMasterVolumeLevelScalar` on the console capture default only.
  - An app's AGC (Chrome/WebRTC, Discord) moves this level many times a second during a call.
  - The mic worker therefore publishes level changes **only while the popover is open** (`want_level` flag). Otherwise
    it publishes only mute, users and devices.
  - With the popover closed, AGC causes a callback and a job on the mic worker and **no** message to the UI thread.

### 5.4 The Microphone popover

```
┌──────────────────────────────────────────────┐
│ [🎤]  ━━━━━━━━━━━━━●──────────   80%     [📌] │  mute button, input level, pin
├──────────────────────────────────────────────┤
│ [🎧]  Headset Microphone · Arctis Nova 7   ›  │  current input (expands like §3.2)
├──────────────────────────────────────────────┤
│ In use                                        │
│ [D]  Discord                             [⊘]  │  ⊘ on hover/focus: ignore
│ [O]  OBS Studio                          [⊘]  │
│ [N]  NVIDIA Broadcast  (ignored)         [↺]  │  dimmed; ↺ counts it again
├──────────────────────────────────────────────┤
│ Sound settings…                               │  ms-settings:sound
│ Microphone privacy…                           │  ms-settings:privacy-microphone
└──────────────────────────────────────────────┘
```

- **Sizes:** width `MIN_W` 300, `MAX_W` 380. The master row is the Sound popover's (44). The input row and list match §3.3
  (32 / 28, at most 6, the same hiding through `top_bar.microphone_hidden`, the same switching with the §4.3 rule on the
  capture flow). Header `HEADER_H`. User rows `ROW_H` 28 with icon 16. Link rows 28.
- **In use:** one row per app with an active capture session (§5.2), grouped as in §6.1, ignored ones last and dimmed.
  With none: "No app is using the microphone", dimmed.
- **Ignore:** the hover button `Ignore` (a circle with a slash) adds the image name to `top_bar.microphone_ignore`.
  `Restore` (↺) removes it. `I` on a focused row does the same.
- **Keys:** Tab ring: slider → mute → input row → (devices) → users → links. `M` toggles the mute. The rest is as in §3.4.
- **No live input meter.** `IAudioMeterInformation::GetPeakValue` has no change event, so a meter needs a timer. It is
  left out (decision D8).

### 5.5 Mute hotkey

- **Yes, optional.** `top_bar.microphone_hotkey`, a text like `"Ctrl+Alt+M"`, `"Pause"`, `"F13"`. The empty string means
  none, and none is the default.
- **`RegisterHotKey(app_hwnd, id, MOD_NOREPEAT | mods, vk)`** on the UI thread. `WM_HOTKEY` calls the same toggle as a
  click. Why not the low-level hook (`switcher/hook/`):
  - the hook exists only while the switcher or launcher wants it;
  - a hook costs a call into our process on every key press of every app;
  - `switcher.in_fullscreen` warns about anti-cheat with hooks;
  - `RegisterHotKey` costs nothing between presses and is a plain documented API.
- **Combination:** we own it system-wide; the game will not see it.
  - Good choices for a gamer: `Pause`, `ScrollLock`, `F13`–`F24`. Mouse software can map side buttons to F13–F24.
  - Win combinations are often reserved by the shell (`Win+Alt+K` is Windows' own call mute `[U]`).
  - Avoid `Ctrl+Shift+M`: Discord's default mute toggle.
- **Grammar** (pure `dbb_config::hotkey::parse`): `[Ctrl+][Alt+][Shift+][Win+]<key>`, case-insensitive. Keys are `A`–`Z`,
  `0`–`9`, `F1`–`F24`, `Pause`, `ScrollLock`, `Insert`, `Home`, `End`, `PageUp`, `PageDown`. A bad text takes the
  default (none) with a `warn`, like other text keys.
- **Registration fails** (another program owns it): one `warn` line naming the text. The settings row's help says "If
  nothing happens, another program uses this shortcut."
- **Feedback with the bar hidden** (fullscreen game): none in v1 (decision D9).

## 6. Per-app volume

### 6.1 Grouping, names, icons

- **Source:** for each **active render endpoint**, `IAudioSessionManager2` → enumerator → sessions. Each session gives
  `IAudioSessionControl2::GetProcessId`, `IsSystemSoundsSession`, `GetState`, `GetDisplayName`; `ISimpleAudioVolume`
  gives the level.
- **Process facts:** `process_of(pid)` (`OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)`, `QueryFullProcessImageNameW`,
  `GetApplicationUserModelId`), today in `audio/app/worker.rs`. It moves to `audio/process.rs`, shared. The
  `msedgewebview2.exe` parent rule of §5.2 applies here too.
- **Group key** (pure, `audio/mixer/group.rs`):
  - `aumid:<AUMID>` when the process has one;
  - else `path:<image path, lower case>`;
  - else `pid:<n>`;
  - the system sounds session is `system`.
  - One row per `(device id, group key)`, so Chrome's several processes and Discord's helpers are one row.
- **Level of a row:** the loudest session's volume, and muted only when all of its sessions are muted. This is the rule
  `audio::app::combine` already uses. Setting a row sets every session of the group on that device.
- **Name and icon (UI side):**
  - `apps::identity::resolve(aumid, image, pid, "")` gives an `AppId`;
  - the name is the dock's `name_of`;
  - the icon is the shared `IconCache` (`apps/icons`) for that target at 20 px. A placeholder disc shows until it
    arrives.
  - A session display name that is not empty and not a `@`-resource string wins over the exe's name (games sometimes
    set one). A `@`-string goes through `SHLoadIndirectString`.
  - System sounds: the name "System sounds" and `Glyph::Speaker1`.
- **Which sessions show:** state `Active` or `Inactive` whose process still answers `OpenProcess`; this matches Windows'
  mixer. `Expired` never shows. Our own process's sessions are skipped.

### 6.2 Which devices

- **Every active render endpoint**, not only the default. Discord, games and OBS often play on a device of their own
  choosing. A default-only view would hide exactly the app the user wants to turn down.
- Rows on the current output come first; rows on other devices show "on <device short name>".
- With Voicemeeter as the default output, most apps are on its input, which is the current output: no tags.

### 6.3 Order and stability

- First read: `Active` rows, then `Inactive`, each by name; system sounds last.
- While the popover is open the order is frozen. A new group goes at the end; a group that disappears leaves its row
  until the pointer is outside the apps section, then the rows close up. No row moves under the pointer. Pure
  `Order::merge(old, new, pointer_in_section)`, tested.
- At the next opening the order is computed afresh.

### 6.4 Event-driven, and when

Only while the Sound popover is open, and only while `top_bar.volume_apps` is on: `mixer::start(notify)` at open,
`mixer::stop()` at close (or when a pinned popover goes off the screen), as `audio::app` does for the media popover.
Nothing in the bar needs per-app state, so nothing runs while the popover is closed. The worker registers:

- one `IMMNotificationClient` (device added, removed, state, default changed → rebind the endpoint set);
- per active render endpoint, one `IAudioSessionNotification` (`OnSessionCreated` → rescan that endpoint);
- per session, one `IAudioSessionEvents`:
  - `OnSimpleVolumeChanged` with another context → re-read;
  - `OnStateChanged` → re-read;
  - `OnSessionDisconnected` → rescan;
  - `OnDisplayNameChanged` and `OnIconPathChanged` → re-read names.
- Callbacks never unregister anything themselves (documented deadlock); they only send a job.
- Sets coalesce per row as `coalesce` does today and carry the mixer's own `EVENT_CONTEXT`.

## 7. Services and data (`dbb-win`)

### 7.1 `dbb_win::audio` (render, existing): additions

```rust
pub enum DeviceKind { Headset, Headphones, Speakers, Display, Digital, Remote, Virtual, Unknown }

pub struct Device {
    pub id: String,
    pub name: String,            // PKEY_Device_FriendlyName, as today
    pub desc: String,            // PKEY_Device_DeviceDesc ("Headphones", "LG ULTRAGEAR"); user-renamable
    pub adapter: Option<String>, // PKEY_DeviceInterface_FriendlyName ("Arctis Nova 7", "Realtek(R) Audio")
    pub kind: DeviceKind,
    pub is_default: bool,        // console role
    pub is_comms: bool,          // communications role
}

pub enum SwitchStatus { Idle, Pending { id: String }, Failed { id: String, hr: i32 } }

pub struct State {               // existing fields kept
    pub available: bool, pub volume: f32, pub muted: bool, pub devices: Vec<Device>,
    pub can_switch: bool,
    pub switch: SwitchStatus,
}

pub fn set_default(id: &str);   // Job::SetDefault { id }: §4.2 and §4.3
```

- **`kind_of(form_factor: Option<u32>, enumerator: Option<&str>) -> DeviceKind`** (pure, in `audio/device.rs`).
  - Form factor is `PKEY_AudioEndpoint_FormFactor` (`EndpointFormFactor`):
    - `Headphones` (3) → Headphones;
    - `Headset` (5) and `Handset` (6) → Headset;
    - `Speakers` (1) and `LineLevel` (2) → Speakers;
    - `DigitalAudioDisplayDevice` (9) → Display;
    - `SPDIF` (8) and `UnknownDigitalPassthrough` (7) → Digital;
    - `RemoteNetworkDevice` (0) → Remote;
    - `UnknownFormFactor` (10) or missing → Unknown.
  - Enumerator is `PKEY_Device_EnumeratorName`: `ROOT` overrides the form factor with Virtual. VB-Audio, Steam
    Streaming and NVIDIA Broadcast are expected to be root-enumerated `[U]`; WP0 records the real values on the owner's
    PC. `BTHENUM`, `BTHHFENUM`, `BTHLEDEVICE`, `USB` and `HDAUDIO` keep the form factor.
  - The table is extended only from WP0's measurements. **WP0 corrected it (§12.3): a capture side (Microphone (4), and
    LineLevel is not a speaker there) and `SWD` → Virtual. Build WP1 from §12.3, not from the list above.**
- **`label_of(desc, adapter, friendly) -> (String, Option<String>)`** (pure): the main text is `desc`, the dimmed text
  is `adapter`. Missing parts fall back to splitting `friendly` at its last " (" pair, then to the whole friendly name.
- The device list is **not** capped in the service. The popover sorts, hides and caps (§3.2), so the default can never
  fall off.
- **`roles_to_set`** (pure): §4.3.
- **`policy.rs`**: the `IPolicyConfig` declaration, `PolicyConfig::probe() -> Option<Self>`, and `set_default(&self, id,
  roles) -> Result<()>`. Both flows use it.

### 7.2 `dbb_win::audio::mixer` (new, popover-open only)

`start(notify)`, `stop()`, `state() -> MixerState`, `set_volume(key: &RowKey, f32)`, `set_muted(key: &RowKey, bool)`.

```rust
pub struct RowKey { pub device_id: String, pub group: String }
pub struct Row { pub key: RowKey, pub pid: u32, pub image: Option<String>, pub aumid: Option<String>,
                 pub display_name: Option<String>, pub system: bool, pub active: bool,
                 pub volume: f32, pub muted: bool }
pub struct MixerState { pub rows: Vec<Row> }   // the worker's order; the popover freezes its own (§6.3)
```

The thread is `audio-mixer` (MTA). Pending-set holding, generations and `publish` follow `audio::app`.

### 7.3 `dbb_win::audio::mic` (new, runs while `top_bar.microphone` is on)

`start(notify)`, `stop()`, `state() -> MicState`, `set_muted(bool)`, `toggle_muted()`, `set_volume(f32)`,
`set_default(id)`, `want_level(bool)`, `set_ignore(Vec<String>)`.

```rust
pub struct MicUser { pub device_id: String, pub group: String, pub pid: u32,
                     pub image: Option<String>, pub aumid: Option<String>, pub ignored: bool }
pub struct MicState {
    pub available: bool,          // an active capture endpoint exists
    pub muted: bool,              // every target endpoint muted (§5.3)
    pub volume: f32,              // console capture default; refreshed live only while want_level
    pub devices: Vec<Device>,     // active capture endpoints, same Device type
    pub users: Vec<MicUser>,      // groups with an Active capture session, ignored ones flagged
    pub can_switch: bool,
    pub switch: SwitchStatus,
}
```

- **Pure (in `mic/users.rs`):**
  - `users_of(sessions, ignore) -> Vec<MicUser>`;
  - `in_use(&MicState) -> bool` (any user not ignored);
  - `mute_targets(console_id, comms_id) -> Vec<id>`;
  - `muted_of(target_mutes) -> bool`;
  - `toggle_of(target_mutes) -> bool`.
- **Pure (in `dbb-shell` `microphone.rs`):** `view(show, &MicState) -> Option<MicView { glyph, dot }>`.

### 7.4 Audio service restart

- After `Audiosrv` restarts, existing Core Audio objects fail with `AUDCLNT_E_SERVICE_NOT_RUNNING` or RPC errors, and
  their callbacks may stop `[U]`. Nothing would wake a blocked worker.
- `audio/service.rs`: `SubscribeServiceChangeNotifications(SC_EVENT_STATUS_CHANGE)` on `OpenServiceW("Audiosrv",
  SERVICE_QUERY_STATUS)` `[U: allowed for a standard user]`. The callback runs on a thread-pool thread and sends
  `Job::Rebuild` to every registered worker (`audio`, `mic`, `mixer`).
- `Rebuild` drops the worker's `Core` (unregisters everything that still answers) and builds a new one; the publish says
  `available: false` until it is back. While the service is down the items hide and an open popover closes, as for "no
  device".
- The subscription lives while any audio worker runs. It costs nothing between events.
- If the subscription itself fails, a worker still rebuilds once when any call returns a service error.

## 8. Settings keys and defaults

| Key | Code default | Release default | Range | Preset? | Settings window |
|---|---|---|---|---|---|
| `top_bar.volume` | true | (unchanged) | bool | yes (exists) | exists |
| `top_bar.volume_apps` | true | true | bool: the Apps section and its worker | yes | Top bar > Sound > "Apps in the sound popover" |
| `top_bar.volume_switch` | true | true | bool: device switching through `IPolicyConfig` (off: read-only rows, no probe) | no (local) | Top bar > Sound > "Switch the output from the popover" (help: "Uses an undocumented part of Windows; turn off if switching misbehaves.") |
| `top_bar.volume_hidden` | `[]` | absent | `[string]` render endpoint ids hidden from the popover list | no (local: ids are per PC) | no (the popover's eye buttons) |
| `top_bar.microphone` | true | true | bool: the item, its worker, its popover | yes | Top bar > Items > "Microphone" |
| `top_bar.microphone_show` | `"active"` | `"active"` | `active` \| `always` | yes | Top bar > Microphone > "Show the microphone icon": "While in use or muted" / "Always" (only while `top_bar.microphone`) |
| `top_bar.microphone_hotkey` | `""` | absent | text, §5.5 grammar; `""` none | no (local: keyboards differ) | Top bar > Microphone > "Mute shortcut", `Control::Text` with presets `""`, `"Pause"`, `"ScrollLock"`, `"F13"`, `"Ctrl+Alt+M"` |
| `top_bar.microphone_hidden` | `[]` | absent | `[string]` capture endpoint ids | no (local) | no |
| `top_bar.microphone_ignore` | `[]` | absent | `[string]` image file names, lower case | no (local) | no (the popover's ignore buttons) |
| `top_bar.item_background.microphone` | false | false | bool | yes | Top bar > Backgrounds > "Microphone" |

- Follow `top_bar.volume`: struct field in `TopBar` (and `ItemBackground.microphone`), checked read, JSON write,
  `changed_keys`, the preset include/exclude list (`preset/keys.rs`), `rows/table.rs` and `rows/access.rs`.
- Lists are written only when they change (`dbb_config::update`).
- Release defaults (`defaults/settings.json`): add `"microphone": true` and `"microphone_show": "active"` under
  `top_bar` so a fresh install states them. The others equal their code defaults and stay out of the file.
- **Pin id:** `microphone` (`--pin-popover microphone`).
- **Order:** §5.1.

## 9. Idle cost

**Popover closed, all items on:**

| Thread / registration | Owner | Wakes on |
|---|---|---|
| `audio` thread (existing), blocked on its channel | `top_bar.volume` | device events; master volume or mute changes |
| `IMMNotificationClient` (existing) | `audio` | device added, removed, state, default changed (a property change does nothing) |
| `IAudioEndpointVolumeCallback` on the default render (existing) | `audio` | volume, mute |
| `IPolicyConfig` object, probed at the first switch (not at the start), held, never called at idle | `audio` | nothing |
| `audio-mic` thread, blocked | `top_bar.microphone` | as below |
| `IMMNotificationClient` (second registration) | `audio-mic` | device events |
| `IAudioEndpointVolumeCallback` on 1 or 2 target capture endpoints | `audio-mic` | mute (published); level (published only while `want_level`) |
| `IAudioSessionNotification` per active capture endpoint (typically 2 to 4) | `audio-mic` | an app opens a capture stream |
| `IAudioSessionEvents` per capture session (a handful) | `audio-mic` | start, stop, disconnect |
| `SubscribeServiceChangeNotifications` on `Audiosrv` | `audio/service.rs` | the service changes state |
| `RegisterHotKey` (only with a hotkey set) | UI thread | the key combination |

No timer and no polling anywhere; the 1500 ms `recv_timeout` exists only while a switch is pending.

- **AGC during a call:** a callback and a job on `audio-mic`, no UI message (§5.3).
- **Idle with nobody talking:** zero wake-ups.
- **New memory:** one thread (`audio-mic`, about 64 KiB stack committed `[U]`) and a few dozen small COM objects.

**Sound popover open:** add the `audio-mixer` thread with its endpoint client, one session notification per active render
endpoint and one events object per render session. Nothing of it exists after the popover closes. **Mic popover open:**
`want_level(true)` only; no new thread.

The two `IMMNotificationClient` registrations could share one in a later refactor; the separate worker keeps packages
disjoint.

## 10. Failure handling

| Case | Behaviour |
|---|---|
| Output device unplugged | `OnDeviceStateChanged` → re-read. Its row goes; an expanded list re-lays out; focus on it moves to the current row. If it was the default, Windows picks another and `OnDefaultDeviceChanged` updates the current row. Its app rows disappear when their sessions disconnect. |
| Last output gone | `available: false` → the speaker hides and the Sound popover closes, as today. |
| Input device unplugged | The same for the mic. If no capture endpoint remains, the mic item hides and its popover closes. Users on that endpoint drop. |
| Switch target vanishes between click and call | Not in the fresh enumeration → `Failed` without a call; message row. |
| `IPolicyConfig` missing (CLSID or IID) | Found out at the first switch (the probe waits for it, 2026-12-10: no class load at the start; until then `can_switch` is true): that switch fails (`E_NOINTERFACE`) and `can_switch = false` from then on; read-only rows, "Switch in Sound settings" note; one `info` log. |
| `SetDefaultEndpoint` returns an error or no change event within 1500 ms | Message row; the old current row comes back; second failure in a run → `can_switch = false`. |
| A crash inside `SetDefaultEndpoint` | Only a vtable change under the same IID could cause it (§4.2). Not caught; the guard restores the taskbar as for any crash. Decision D2 (child process) is the remedy if it is ever seen. |
| Audio service restarts | §7.4: rebuild every worker; items hide while it is down. |
| Exclusive-mode app holds the output | Endpoint volume and mute still apply `[U: hardware volume only]`; its session's `ISimpleAudioVolume` does nothing `[U]`. The row stays (we cannot tell an exclusive stream from the session API `[U]`). Switching the default still works; the exclusive app keeps its device. |
| Exclusive or ASIO capture | Possibly no session → no dot `[U]` (§5.2). |
| Session of a gone process | `OnSessionDisconnected` or `OnStateChanged(Expired)` → rescan, the row goes (§6.3 timing). A session whose pid no longer opens at scan time is skipped. A set on a stale `ISimpleAudioVolume` returns `AUDCLNT_E_DEVICE_INVALIDATED` → rescan, the set is dropped. |
| Pid reuse | Process facts are re-read at every rescan. The webview2 parent walk checks creation times (§5.2). |
| Icon or name lookup slow | Shell calls run on the icon worker; the row shows a placeholder disc and the image name until the icon arrives. |
| Hotkey already taken | `RegisterHotKey` fails → one `warn`; nothing else. |
| Settings list with a stale id (device gone for good) | Harmless: ids not enumerated are ignored. The list is not cleaned automatically, so a device that returns stays hidden. |

## 11. Work packages

Waves: **W1** WP0, WP1, WP4, WP7 (disjoint files). **W2** WP2, WP3. **W3** WP5, WP6. Every package keeps the code-size
rules, runs `cargo fmt -p`, `cargo test -p` and `cargo clippy -p` for its crates, and runs `tools\style\check.ps1` on
its files.

### WP0: probe spike (`spikes/audio-probe/`, new crate in the workspace)

- Read-only dump for both flows and **all** states:
  - per endpoint: id, friendly name, `DeviceDesc`, interface name, form factor, enumerator name, state, roles;
  - per active endpoint: sessions with pid, image, state, system flag;
  - whether `IPolicyConfig` probes (CLSID and cast only, **no method call**).
- `--switch <id>` (owner's OK per run): calls `SetDefaultEndpoint` for console and multimedia, prints whether
  `OnDefaultDeviceChanged` arrived and in how many ms, then switches back.
- Note explorer's microphone tray icon `uID`: owner's PC, mic in use, `dbb --diag` or the tray debug log.
- **Accept:** the owner's output is pasted into §12 of this doc (ids shortened), with the `kind_of` table confirmed or
  corrected. Kills or keeps §5.2's assumptions (Discord, NVIDIA Broadcast, Voicemeeter sessions).

### WP1: `dbb-win` devices, policy, roles, service watch

- **Files:**
  - `crates/dbb-win/src/audio/device.rs` (new: property reads, `DeviceKind`, `kind_of`, `label_of`);
  - `audio/policy.rs` (new);
  - `audio/roles.rs` (new);
  - `audio/service.rs` (new);
  - `audio/process.rs` (new: `process_of` and the webview2 parent rule, moved from `audio/app/worker.rs`);
  - `audio/app/worker.rs` (use the move);
  - `audio/mod.rs` and `audio/worker.rs` (new `Device` fields, `can_switch`, `SwitchStatus`, `Job::SetDefault`,
    `Job::Rebuild`, the `recv_timeout` only while pending);
  - empty `audio/mixer/mod.rs` and `audio/mic/mod.rs` declared, for W2;
  - the root `Cargo.toml` `windows` features if needed (`Win32_System_Services`, `Win32_System_Diagnostics_ToolHelp`);
  - `CREDITS.md` (§13).
- **Pure tests:**
  - `kind_of` for every form factor and enumerator in the table;
  - `label_of` fallbacks;
  - `roles_to_set` (split and not split);
  - switch status transitions: pending → ok on the matching event, → failed on timeout or HRESULT, second failure →
    `can_switch` false, an event for another id leaves it pending;
  - `publish` keeps held volume and mute while sets are pending, with the new fields;
  - the webview2 parent decision from given process facts (creation time older or younger).
- **Accept:** `cargo test -p dbb-win`, `cargo clippy -p dbb-win`, the style check; `cargo check -p dbb-shell` still builds.

### WP2: `dbb-win` mixer (`audio/mixer/`: `mod.rs`, `worker.rs`, `events.rs`, `group.rs`, `tests.rs`)

- §6 and §7.2.
- **Pure tests:**
  - group keys (AUMID, path case, pid, system);
  - row level from sessions (loudest, all-muted);
  - filtering (expired, own pid, gone process);
  - `coalesce` per row;
  - pending holds.
- **Accept:** test, clippy, style.

### WP3: `dbb-win` microphone (`audio/mic/`: `mod.rs`, `worker.rs`, `events.rs`, `users.rs`, `tests.rs`)

- §5.2, §5.3, §7.3: capture session managers on all active capture endpoints (enumerate before registering),
  per-session events, the mute targets, `want_level`, the ignore list, switching through `policy.rs` and `roles.rs`.
- **Pure tests:**
  - `users_of` (active only, system skipped, ignored flagged, grouped);
  - `in_use`;
  - `mute_targets` (same and different comms);
  - `muted_of` and `toggle_of` (mixed → mute all, all muted → unmute all);
  - level not published while `want_level` is false, published while true.
- **Accept:** test, clippy, style.

### WP4: glyphs (`crates/dbb-win/src/glyph/`)

- `Mic`, `MicMuted`, `Headphones`, `Headset`, `SpeakerDevice`, `Display`, `Digital`, `Virtual`, `Remote`, `Eye`,
  `EyeSlash`, `Ignore`, `Restore`. Our own vector drawings in the style of the existing set (`Speaker*`, `Wifi*`).
- **Accept:** the glyph module's raster tests (every glyph rasterises non-empty at 16 and 20); a contact sheet PNG of the
  new glyphs for the owner (hand check H1).

### WP5: `dbb-shell` Sound popover (`popover/volume/`: `mod.rs`, `layout.rs`, `paint.rs`, new `devices.rs`, `apps.rs`, `keys.rs`, `tests/`)

- §3 and §6.3, using `audio::state`, `audio::set_default` and `audio::mixer` (start and stop in `Volume::new` and
  `closed`, as the media popover does with `audio::app`). The hidden list is written through the existing settings write
  path. `visual-design.md` §4: update the "Volume popover (built)" row.
- **Pure tests:**
  - sort and cap of devices; the default never dropped; hidden filtering and the "Hidden (n)" row;
  - collapsed and expanded heights; `fit_rows` against a small work area;
  - hit targets and the focus ring;
  - the optimistic switch and its revert on `Failed`; the read-only rows with `can_switch` false;
  - app row order freeze (`Order::merge`); the "on <device>" tag; wheel routing (app row vs master);
  - `M` and `H` keys.
- **Accept:** `cargo test -p dbb-shell volume`, clippy, style.

### WP6: `dbb-shell` Microphone item and popover

- **Files:**
  - `top_bar/compose/{mod.rs, status.rs}` (`Item::Microphone`, `Inputs.microphone: Option<MicView>`, `MIC_PX`, the dot
    quad, the order of §5.1);
  - `top_bar/compose/plates.rs`;
  - `top_bar/bars/top_bars.rs` (the view from `mic::state`);
  - `top_bar/bars/paint.rs` (the dot);
  - `top_bar/input.rs` (left toggles, right opens);
  - `top_bar/tip.rs`;
  - new `microphone.rs` (`view`, start/stop, hotkey register and unregister);
  - `popover/mod.rs` (`Request::Microphone`, id `microphone`);
  - new `popover/microphone/` (`mod.rs`, `layout.rs`, `paint.rs`, `tests.rs`);
  - `app/popovers.rs` (start and stop on `top_bar.microphone`);
  - `app/proc.rs` and `msgs.rs` (`WM_APP_MIC`, `WM_HOTKEY`);
  - `app/shell.rs` (setting changes);
  - `tray/model.rs`, only if the owner says yes to D7.
  - Update `visual-design.md` §4 (items row, new microphone rows) and `shell-design.md` §6.4 (items row).
- **Pure tests:**
  - `view` for every combination of show mode × muted × in use × available;
  - compose order and narrow-bar drop order;
  - plate keys;
  - popover layout, hits, ignore and restore buttons, focus ring;
  - the click split (left mute, right popover).
- **Accept:** test, clippy, style.

### WP7: config and settings rows

- **Files:**
  - `crates/dbb-config/src/lib.rs` (fields), `json/` read and write, `preset/keys.rs`;
  - new `hotkey.rs` (`parse`, `Hotkey { mods, vk }`) with `hotkey/tests.rs`;
  - `defaults/settings.json`;
  - `crates/dbb-settings/src/rows/{table.rs, access.rs}` and `rows/tests/`;
  - `docs/shell-design.md` §7.2 key table rows.
- **Pure tests:**
  - every key: default, round trip, bad value → default with a warning;
  - `changed_keys`; preset membership (local keys excluded);
  - `hotkey::parse` accepts and rejects (case, order of modifiers, F13–F24, empty, junk);
  - rows read and write the new keys; `when("top_bar.microphone", …)` hides the microphone rows while it is off.
- **Accept:** `cargo test -p dbb-config -p dbb-settings`, clippy, style.

### Owner's hand checks (after W3, one run each)

- **H1:** the glyph sheet reads well at 16 and 20 px (WP4).
- **H2:** the Sound popover on the owner's PC.
  - The current row is the headset.
  - Expanded: physical devices first and virtual last, with the right glyphs.
  - Hide Steam Streaming, check "Hidden (1)", show it again.
- **H3:** switch headset → speakers → headset from the popover.
  - Spotify and a game follow.
  - Discord set to "Default" follows or not; record which (§4.3 `[U]`).
  - A Windows communications split survives.
- **H4:** apps section during a game with Discord and Spotify.
  - Each app has one row.
  - Discord on another device shows "on Headset".
  - Sliders move what you hear; the icon click mutes; rows do not jump while you drag.
- **H5:** mic, with `microphone_show = active`.
  - No glyph at idle.
  - Join a Discord voice channel → glyph and dot. Click → muted glyph with the dot; Discord hears nothing.
  - Leave → the glyph stays (muted). Unmute → it goes.
- **H6:** NVIDIA Broadcast or Voicemeeter running: if the dot never goes out, ignore it from the popover → it goes.
- **H7:** the hotkey (for example `F13` from a mouse button) over a fullscreen game toggles the mute. Check on return to the
  desktop.
- **H8:** unplug the headset with both popovers pinned: no crash, the rows update, the default moves.
- **H9:** `Restart-Service Audiosrv` (elevated, owner runs it): items hide, then come back within a second or two, and
  the popovers work again.

## 12. Measurements (filled in by WP0)

`spikes/audio-probe`, run once on the owner's PC (Windows 11 build 26300, 2026-12-10, `audio-probe.exe` with no
arguments, read-only; `--switch` was built and **not run**). Ids are shortened to `r:` (render) or `c:` (capture) plus the
first 8 hex digits of the endpoint GUID; the full id is `{0.0.0.00000000}.{guid}` (render) or `{0.0.1.00000000}.{guid}`
(capture). Image paths are shortened to the file name.

### 12.1 Endpoints

Render: **24 endpoints, 7 active** (14 NOTPRESENT stale entries from past drivers and USB ports, 2 UNPLUGGED, 1 DISABLED).
The all-states list is more than three times the active one. Capture: **13 endpoints, 4 active**. Active ones:

| id | friendly name | DeviceDesc | interface | form factor | enumerator | roles |
|---|---|---|---|---|---|---|
| r:e28243ce | Speakers (Realtek USB Audio) | Speakers | Realtek USB Audio | Speakers (1) | USB | console, multimedia, communications |
| r:9e495df8 | Headset Earphone (SCUF OMEGA WIRELESS RECEIVER) | Headset Earphone | SCUF OMEGA WIRELESS RECEIVER | Headset (5) | USB | - |
| r:3db50970 | Realtek Digital Output (Realtek USB Audio) | Realtek Digital Output | Realtek USB Audio | SPDIF (8) | USB | - |
| r:a7af8b21 | XG27AQWMG (NVIDIA High Definition Audio) | XG27AQWMG | NVIDIA High Definition Audio | DigitalAudioDisplayDevice (9) | HDAUDIO | - |
| r:f0e023ab | XG27AQDMG (NVIDIA High Definition Audio) | XG27AQDMG | NVIDIA High Definition Audio | DigitalAudioDisplayDevice (9) | HDAUDIO | - |
| r:a0050791 | CABLE Input (VB-Audio Virtual Cable) | CABLE Input | VB-Audio Virtual Cable | Speakers (1) | **ROOT** | - |
| r:8fb72111 | CABLE In 16ch (VB-Audio Virtual Cable) | CABLE In 16ch | VB-Audio Virtual Cable | LineLevel (2) | **ROOT** | - |
| c:8fe7b982 | CABLE Output (VB-Audio Virtual Cable) | CABLE Output | VB-Audio Virtual Cable | LineLevel (2) | **ROOT** | console, multimedia, communications |
| c:7e8f6468 | Microphone (HyperX QuadCast 2 S) | Microphone | HyperX QuadCast 2 S | Microphone (4) | USB | - |
| c:73f32f69 | Headset Microphone (SCUF OMEGA WIRELESS RECEIVER) | Headset Microphone | SCUF OMEGA WIRELESS RECEIVER | Headset (5) | USB | - |
| c:1e994e01 | Microphone (W4GS) | Microphone | W4GS | Microphone (4) | USB | - |

Inactive ones worth knowing (not listed by the popover, which enumerates `DEVICE_STATE_ACTIVE`): render `r:63e885e7`
Headphones (HyperX QuadCast 2 S) UNPLUGGED, `r:1423656b` Headphones (Realtek USB Audio) UNPLUGGED, `r:db1c31af` Speakers
(**Sonic Studio Virtual Mixer**) DISABLED, enumerator **SWD**, form factor Speakers (1); capture `c:a04e62eb` Microphone
(Sonic Studio Virtual Mixer) DISABLED, SWD; `c:c315d6b3` Stereo Mix (Realtek USB Audio) DISABLED, form factor
UnknownFormFactor (10). `r:9aae130e` is NOTPRESENT with **no friendly name and no interface name** (`DeviceDesc`
"Speakers", ROOT, form factor 9).

**Not on this PC:** Steam Streaming Speakers, NVIDIA Broadcast endpoints, Voicemeeter, any Bluetooth (`BTHENUM`,
`BTHHFENUM`, `BTHLEDEVICE`) or remote-audio endpoint. The §7.1 expectations for those stay `[U]`.

### 12.2 What the facts say for the popover (§3.1, §7.1)

- **`friendly == "DeviceDesc (interface)"` for every endpoint that has all three.** So `label_of(desc, adapter, friendly)`
  can take desc and interface directly; the "split at the last ` (`" fallback is needed only for an endpoint without the
  two properties (the one NOTPRESENT ROOT entry above), which is never active.
- `DeviceDesc` alone is **generic for most USB devices** ("Speakers", "Headset Earphone", "Microphone") and the device
  shows only in the interface name ("Realtek USB Audio", "SCUF OMEGA WIRELESS RECEIVER", "HyperX QuadCast 2 S"). It is
  **specific for monitors** (the monitor's model, "XG27AQWMG") and virtual cables ("CABLE Input"). Both parts are needed
  in the row, as §3.2 draws it: "Speakers · Realtek USB Audio", "XG27AQWMG · NVIDIA High Definition Audio".
- The two monitors are told apart by `DeviceDesc` (XG27AQWMG vs XG27AQDMG); the same adapter string
  ("NVIDIA High Definition Audio") repeats, so the dimmed part must not be the only text.
- Two virtual cable endpoints share the interface name. `DeviceDesc` tells them apart ("CABLE Input", "CABLE In 16ch").
- The current default render here is **the speakers**, not a headset. The default capture is **CABLE Output**, a virtual
  cable, not a physical mic (§12.4).
- Roles are **not split** on either flow (console, multimedia and communications are on one device each), so `roles_to_set`
  moves all three here, which is its "not split" branch. The split branch cannot be checked on this PC today.

### 12.3 `kind_of` table: confirmed and corrected

| Rule in §7.1 | Result |
|---|---|
| Headset (5) → Headset | **confirmed** (SCUF, USB) |
| Headphones (3) → Headphones | **confirmed** (seen unplugged only) |
| Speakers (1) → Speakers | **confirmed** (Realtek USB) |
| SPDIF (8) → Digital | **confirmed** (Realtek Digital Output, active) |
| DigitalAudioDisplayDevice (9) → Display | **confirmed** (two monitors, HDAUDIO) |
| `ROOT` overrides the form factor with Virtual | **confirmed and needed**: VB-Audio's two render endpoints report Speakers (1) and LineLevel (2), so without the override they would read as speakers. The capture cable reports LineLevel (2) |
| LineLevel (2) → Speakers | **wrong for capture**: capture "Line In" (LineLevel) is not a speaker. Make the table flow-aware (below) |
| UnknownFormFactor (10) → Unknown | **confirmed** (capture only: "Stereo Mix", "Internal AUX Jack") |
| Remote (0), Handset (6), UnknownDigitalPassthrough (7) | **not seen**; keep as written |
| `BTHENUM`, `BTHHFENUM`, `BTHLEDEVICE`, `USB`, `HDAUDIO` keep the form factor | `USB` and `HDAUDIO` confirmed; the Bluetooth ones not seen |

Corrections to make in WP1:

1. **Add a capture side.** `Microphone (4)` appears on two of the four active capture endpoints and is missing from §7.1.
   Add `DeviceKind::Microphone` (a new glyph in WP4, or reuse `Mic`) and make `kind_of` take the flow:
   - capture: Microphone (4) → Microphone, Headset (5) and Handset (6) → Headset, LineLevel (2) → LineIn (or Unknown),
     10 → Unknown;
   - render: the table above, unchanged.
2. **ROOT-only virtual detection is not enough in general.** The Sonic Studio Virtual Mixer endpoints (disabled today, but a
   driver the owner may re-enable) are enumerated by **`SWD`** and report Speakers (1). Add `SWD` → Virtual. One sample:
   say so in a comment, and do not extend it further without another measurement.
3. `label_of` needs the "friendly name missing" branch only for endpoints that are not active; keep it (cheap, tested).

### 12.4 Sessions

Render, 7 active endpoints: **13 sessions**. Capture, 4 active endpoints: **8 sessions**.

- **Every active endpoint of both flows has exactly one system session**: pid 0, state Inactive,
  `IsSystemSoundsSession` true (`S_OK`), display name the resource string
  `@%SystemRoot%\System32\AudioSrv.Dll,-202`. So **§5.2 must skip system sessions on capture endpoints too** (it says so),
  and `GetProcessId` returns 0 for it. The `@` string appears only here; every other display name is empty except
  Spotify's ("Spotify"). The §6.1 `SHLoadIndirectString` branch is therefore only for apps that set a resource string; the
  system session never reaches it because its name is fixed.
- `GetSessionIdentifier` holds the image path in NT form (`\Device\HarddiskVolume6\...exe`), usable as a fallback group key
  if `OpenProcess` fails.
- **Render sessions** (all on r:e28243ce, the default speakers, except one):
  - Discord: pid A **Active**, pid B Inactive, both `Discord.exe` → two processes, one image path → **one row** under the
    §6.1 group key.
  - `nvcontainer.exe` (NVIDIA Container): Active.
  - Spotify: Inactive, display name "Spotify".
  - Steam: Inactive.
  - `better-mic.exe`: Active on **r:a0050791 (CABLE Input)** only.
  - The other six active endpoints carry only the system session.
- **Capture sessions:**
  - c:8fe7b982 (CABLE Output, the default for every role): `nvcontainer.exe` **Active**, `Discord.exe` **Active**,
    `steam.exe` Inactive, plus the system session.
  - c:7e8f6468 (HyperX QuadCast): `better-mic.exe` **Active** (an app of the owner's, in `E:\project\Better-Mic`) plus the
    system session.
  - c:73f32f69 and c:1e994e01 (headset mic, W4GS): system session only.

### 12.5 §5.2 assumptions: kept, killed, open

| Assumption | Verdict |
|---|---|
| Capture sessions on active capture endpoints show a running app as `Active`, with its image | **Kept.** Three apps show as Active at idle |
| Discord shows as a capture session | **Kept.** `Discord.exe` is Active on the capture cable. I did not check whether the owner was in a voice channel at the time; with an Active capture and an Active render session on the speakers, it very likely was |
| The in-use dot would be lit by an always-on capturer, so an ignore list is needed | **Kept, and worse than assumed.** Besides Discord, two other apps hold an Active capture session at idle: `nvcontainer.exe` and the owner's `better-mic.exe`. With an empty ignore list (the default) the dot never goes out |
| NVIDIA Broadcast captures the **physical** mic, image `nvidia broadcast.exe` | **Killed in both parts.** The process is `nvcontainer.exe` (NVIDIA Container, which hosts other NVIDIA services than Broadcast), and it captures **CABLE Output**, not a physical mic. There is no Broadcast endpoint on this PC. The ignore list's example image name in §5.2 and §8 is wrong for this PC; the ignore row's name is the image (`nvcontainer.exe`) |
| Voicemeeter sessions | **Open.** Voicemeeter is not installed; nothing measured |
| Chrome or Edge, Teams, WebView2 | **Open.** Not running at probe time |
| "The default capture is a physical mic" (popover's current-input row) | **Wrong here.** The default is the VB-Audio cable, which the popover shows with the Virtual glyph. Mute toggles `CABLE Output`'s endpoint mute. Inferred from the sessions (not tested): that silences what Discord and `nvcontainer` capture, not the HyperX mic that Better-Mic reads and plays into the cable |
| `ROOT` is the enumerator of VB-Audio | **Kept** (§12.3). Steam Streaming and NVIDIA Broadcast: not on this PC |

Consequence for WP3/WP6 to decide with the owner (not decided here): on this PC a default of `microphone_ignore = []`
makes the glyph's dot permanent. Either the owner adds `nvcontainer.exe` and `better-mic.exe` from the popover (H6), or the
default list ships with `nvcontainer.exe`.

### 12.6 `IPolicyConfig` probe (class creation and QueryInterface only; no method was called)

| Class | Interface | Result |
|---|---|---|
| `CPolicyConfigClient` `{870AF99C…}` | `IPolicyConfig` `{F8679F50…}` (typed `cast`, and a raw QueryInterface) | **OK** |
| `CPolicyConfigClient` | `IPolicyConfigVista` `{568B9108…}` | `E_NOINTERFACE` (0x80004002) |
| `CPolicyConfigClient` | `IPolicyConfig10` `{CA286FC3…}` | `E_NOINTERFACE` |
| `CPolicyConfigClient` | `IPolicyConfig10_1` `{6BE54BE8…}` | `E_NOINTERFACE` |
| `CPolicyConfigVistaClient` `{294935CE…}` | `IPolicyConfigVista` | OK |
| `CPolicyConfigVistaClient` | `IPolicyConfig` | `E_NOINTERFACE` |

So on build 26300 the §4.1 CLSID and IID are creatable and the interface exists; the Vista pair is a separate class, as
documented in §4.1, and the Windows 10 variant IIDs from third-party headers are not on this build (so they stay unused).
What the probe does not prove: that the vtable layout is the declared one. Only `--switch` calls a method.

### 12.7 Explorer's microphone tray icon `uID`: **not identified**

Source: the tray host's log (`dbb-shell.log.old`, the run that ended 2026-12-10 03:46; the current `dbb-shell.log` was empty)
and `HKCU\Control Panel\NotifyIconSettings`. The log carries no tooltips, so an icon is told apart only by its uid, hwnd,
callback and GUID. Explorer (`pid` 21956 then) owns four icons:

| uid | owner window | callback | GUID | what it is |
|---|---|---|---|---|
| 100 | ATL window | 0x0 (modify only) | `{…}` | volume (`EXPLORER_VOLUME_UID`, as recorded) |
| 101 | the **same ATL window** as 100 | 0x466 | yes | **unknown**; added right after 100 at every start, modified 16 times in the session |
| 1226 | its own window | 0x4ca | `{7820AE78-23E3-4229-82C1-E41CB67D5B9C}` | Safely Remove Hardware (the stored icon snapshot is the USB drive with a check) |
| 0 | its own window | 0x403 | `{6DA68F06-00F1-4E6E-8158-7F1FFD4F9DB9}` | Bluetooth (stored snapshot) |

During the probe three apps held an Active capture session, so if explorer shows its microphone icon while the mic is in
use, it was visible. **No explorer icon with a microphone snapshot exists**, and `NotifyIconSettings` has no entry for
one. Uid 101 is the only icon I could not name. It lives on the shell's system-icon ATL window with the volume icon and
changes at runtime, which fits a status icon, but nothing in the log or registry says "microphone". Decision D7 needs
the owner to hover that icon in the tray row of the bar (its tooltip) once, or WP6 to log tooltips at `debug` first. I
did not guess a uid.

**TODO (D7, found by WP6):** the tray model (`tray/model.rs`, `note_explorer_icon`) now logs every icon explorer owns at
`debug` with its uid, window, callback message and tip, once for each tip. To find the microphone icon: run the shell with
the `debug` log level, start a capture (a browser's microphone test) so that explorer shows its icon, and read the
`tray: explorer icon … uid N … tip "…"` line whose tip names the microphone (the line comes when the icon is added or its
tip changes; icons explorer already held at the start are told again by the tray host's `TaskbarCreated` broadcast). Then add the uid next to
`EXPLORER_VOLUME_UID` and extend `is_explorer_volume` (or a twin rule) to hide it while `top_bar.microphone` is on. Until
then the icon stays in the tray row, as before.

## 13. Credits to add to `CREDITS.md`

Behaviour studied, no code read or copied:

- **EarTrumpet** (File-New-Project, MIT), https://github.com/File-New-Project/EarTrumpet:
  - a volume flyout with one slider per app, grouped by app, with the app's icon;
  - a click on the icon mutes the app; system sounds as their own row;
  - switching the default device through the policy-config interface;
  - the note (discussion #1543) that `IAudioPolicyConfigFactory` changed its IID in 21H2 and needs placeholder vtable
    slots, which is why §4.4 leaves it out.
- **Windows 11 quick settings**: the output chooser that opens from the volume row instead of a permanent list, and the
  "App volume and device preferences" page as the home of per-app output.
- **macOS Control Centre and menu bar**:
  - the Sound menu's short output list with kind icons;
  - the orange microphone-in-use indicator and its rule (shown only while an app records).
- **vibe** (thewh1teagle/vibe), issue #1701 (https://github.com/thewh1teagle/vibe/issues/1701):
  - the report that the `ConsentStore` microphone keys are no longer written on 26200 and 26300;
  - capture sessions as the working source;
  - attributing a WebView2 helper to its parent app.
- Microsoft Learn: Core Audio (`IMMDeviceEnumerator`, `IAudioEndpointVolume`, `IAudioSessionManager2`,
  `IAudioSessionEvents`, `PKEY_AudioEndpoint_FormFactor`), `RegisterHotKey`, `SubscribeServiceChangeNotifications`.
- Seelen UI was not studied for this document.

## 14. Decisions for the owner

**Answered (owner, 2026-12-10):** every recommendation below is taken (D1–D11; D3 as recommended, no setting).
**D12 (owner, 2026-12-10, after WP0):** the mic ignore list defaults to `["nvcontainer.exe"]` (NVIDIA Broadcast holds the
mic all the time); other always-on capturers (the owner's `better-mic.exe`) are added from the popover's Ignore button.
**D7 follow-up:** explorer's microphone tray icon uid is unknown (WP0 found no candidate but uid 101); WP6 logs tray
tooltips at `debug` and hides the icon only once its uid is confirmed.

| # | Question | Recommended |
|---|---|---|
| D1 | Use the undocumented `IPolicyConfig` for switching (reverses "no undocumented API" in `visual-design.md` §4) | **Yes**, with the probe, the effect check and `top_bar.volume_switch` as the kill switch |
| D2 | Switch in-process or in a child process | **In-process** (the IID rule makes a crash very unlikely); the child process only if H3 ever crashes |
| D3 | Roles on a switch | **Console + multimedia always; communications only when it was not split**; no setting |
| D4 | Orange in-use dot on a monochrome bar | **Yes**, orange `#FF9F0A`; the muted glyph stays monochrome (slashed) |
| D5 | Mic glyph visibility default | **`"active"`** (in use or muted), `"always"` as the option |
| D6 | Mic position | **Left of the speaker** (the speaker never moves); the other choice is between speaker and network |
| D7 | Hide explorer's microphone tray icon while our item is on | **Yes**, after WP0 records its uid (changes the 2026-12-06 "hide only the volume" decision) |
| D8 | Live input level meter in the mic popover | **No** (needs a timer); revisit as an opt-in 20 Hz meter only while the popover is open |
| D9 | Feedback for the hotkey while the bar is hidden by a fullscreen game | **None in v1**; a later option could play a short sound |
| D10 | Per-app output device in our popover | **No**; "Volume mixer…" opens Windows' page |
| D11 | Mic click split | **Left click mutes, right click opens the popover**, like the tray chevron |
