# Visual design decisions (top bar and dock)

Owner choices from interactive mockups (coordinator session, 2026-12-04). The mockups are CSS approximations; the
renderer is `dbb-glass` (see `liquid-glass-look.md`). Layout and behaviour background: `shell-design.md` (§6, §12a).
Sizes below are base sizes (scale 1.0, monitor at 100 %). Two keys scale them at layout time, on top of the monitor's
DPI (owner, 2026-12-05): `top_bar.scale` (default **0.75**, 0.5..1.5) for the top bar and `dock.scale` (default
**0.6**, 0.4..1.5) for the dock; Settings > Appearance > Size has one slider each ("Top bar size", "Dock size"). Scales,
not new defaults for each `*_px` key, so a `settings.json` that already holds the old pixel values shrinks too. A file
from before the split has one `ui.scale`: it is read as `top_bar.scale` only.

At the default scales, 100 % DPI (each part rounded on its own): top-bar strip 28 (text 13 px design size, floor 12 px;
Windows glyph box 14, bell 12); dock glass 48 tall (the layout DPI 57.6 rounds to 58), icons 34, gap 5, padding 7, 4 px
(52 with the strip) above the bottom edge; label floor 11 px.

## Overall (see `shell-design.md` §12a)

- Top bar: **macOS style, no backgrounds** (owner, 2026-12-05). A full-width strip reserved at the top edge with no
  glass and no island: only monochrome glyphs and text directly over the wallpaper. Left: Windows glyph, app name
  (semibold), window title (regular, about 70 %). Middle: the clock "Sat 5 Dec 12:05", centred on the bar. Right: the
  status items (M3), then the notification bell at the far edge. Hovering an item shows a subtle rounded translucent
  plate behind it. Text and glyph colour adapt to the wallpaper under the strip (see §2). Optional: one glass strip
  behind the whole bar (`top_bar.background`, §2).
- Dock: floating, centred, 6 px above the bottom edge, 79 px tall, 56 px icons, 8 px gap, 12 px side padding.
- Running indicator: bar under the icon (18 × 3 px; foreground 30 px and opaque; attention orange).

## 1. Dock interactions

| Part | Decision | Notes |
|---|---|---|
| Hover effect | **Magnification** (default): the icon under the cursor grows most, neighbours grow less with distance, like a classic dock | Customisable alternatives: lift (3 px up), grow (8 % scale on the hovered icon only), none. Magnification is an animation that resizes the dock glass while the cursor moves: needs per-frame layout, the dock window sized for the largest magnified state, and `BlurChain::set_region` (glass-layers risk list). Scope (M1 or later) to be set when planning |
| Name label | **Plain text** above the icon, with a text shadow (`dock.label_style = plain`, default). `pill`: the text on a small **real glass pill** (DWM backdrop blur clipped to the pill's rounded shape, plus our overlay edge and tint; the dock's `glass.*` look and light/dark scheme). The pill is a second glass piece of the dock's own window: it moves in the same frame as the icon, takes no focus, is click-through and costs nothing while the label is hidden | Settings `dock.label_*` (style, weight, size, shadow, offset). The label appears and goes at once (no fade) |
| Press | **Shrink** (about 92 %) while the button is down | |
| App starting | **Bounce** (two bounces, about 0.8 s each) until the app's first window appears | |
| Click on the app in front with several windows | **Minimise all its windows** | One window: minimise it (as `shell-design.md` §6.1) |
| Pinned / running divider | **Line** (1 px, 48 px tall) | |
| Start button | **Optional** (`dock.start_button`, default off): the first item of the dock (leftmost, as in Windows 11's centred taskbar), our own Windows glyph (`Glyph::Windows`, the top bar's) at 60 % of an icon-sized tile, tinted with the dock's ink; no plate. Left click opens Start, right click opens the Win+X "power user" menu, as on the real taskbar | It magnifies, hovers, presses and shows the label "Start" like any icon. No running indicator, not in `dock.pinned`, not draggable and not a drop place for a reorder (the pinned part begins after it). No divider after it. Every dock of `dock.monitor = all` shows it. Toggle: Dock settings > Icons > "Start button", or the empty-dock menu row "Start button" (checked) |
| Reorder pinned icons | **Drag**: press on a pinned icon and move 4 px sideways (at scale) to lift it (110 %, a little up); it follows the cursor along the pinned part only; the other pinned icons slide one place aside (150 ms, ease-out) | The drop writes the new order to `dock.pinned` and the icons settle in it (150 ms). Esc, or the cursor leaving the dock, cancels and everything slides back. A drag never launches the app. Running apps after the divider cannot be dragged. Magnification and the name label pause during the drag. Esc is a global hot key that exists only while dragging (the dock never takes the keyboard focus). A single pinned icon is not draggable (a press stays a click) |

## 2. Top bar widgets

| Part | Decision | Notes |
|---|---|---|
| Windows glyph | **Left click: Windows Start. Right click: dbb menu** (About, Appearance…, Settings…, Show Windows taskbar, Restart dbb, Quit dbb). No "dbb" text on the bar | Four flat squares with a slight corner radius, SF-Symbols weight, monochrome: our own vector drawing (`dbb_win::glyph::Glyph::Windows`), not a Microsoft asset. Start via `SC_TASKLIST` post or the Win-key fallback (`shell-design.md` §6.4) |
| Left text | **App name (semibold) + window title (regular, about 70 % opacity)** | Title from `EVENT_OBJECT_NAMECHANGE`; the text is cut with an ellipsis at least 12 px (at scale 1.0) before the centred clock, so neither the name nor the title ever reaches it; a title that would be a stub is dropped first, then the name is cut |
| Text colour | **Adapts to the wallpaper**: near-white with a soft dark shadow over a dark wallpaper, near-black with a soft light shadow over a light one | Behind the reserved strip is always the wallpaper (windows cannot enter it, fullscreen hides the bar). `dbb_win::wallpaper` reads `IDesktopWallpaper` (picture, placement, background colour), decodes it and averages the luma under the strip (worker thread); switch at luma 0.50 with a ±0.06 hysteresis band. Re-read on `SPI_SETDESKWALLPAPER`, monitor changes and a new strip size. A wallpaper that cannot be read (slideshow between pictures, live wallpaper apps, Spotlight, HEIC/AVIF/WebP) falls back to the Windows theme colour with the shadow; high contrast always uses the theme |
| App name click | **App menu**: app name header, New window, Minimise, Hide others, Close window, Quit app | "New window" and "Quit app" need a per-app action (launch again; `WM_CLOSE` to every window); details in page 3 |
| Clock | **Centre of the bar** (the plate is centred on the window's width; owner, 2026-12-05, from the mockup), **no seconds**, "Sat 5 Dec 12:05" | Same text, hover plate and click as before. On a narrow bar the right group gives up items first, from the one nearest the clock (volume, then network, then battery, then the bell), so it never comes within 12 px of the clock; a clock that would come within 12 px of the logo is left out |
| Background | **Off by default** (`top_bar.background`): the text sits on the wallpaper. On: **one full-width glass strip behind the bar's content**, in the current `glass.mode` (Windows glass as the dock has it, or refraction); `top_bar.background_opacity` 0 to 100 % (default 70) scales the glass opacity (0 shows nothing, 100 is the dock's glass) | The strip is a glass piece of the bar window, 2 px in from the window edges (the overlay's dark line needs room), radius 10 px at scale 1.0; the reserved strip and the bar's height do not change. Text and glyph colour then follow the glass scheme (light glass: dark text; with `glass.scheme = auto` in refraction, the scheme the backdrop's luma chose) instead of the wallpaper luma. Hover plates stay above the glass. Off: no glass piece, no refraction source, no glass resources |
| Clock click | **Calendar popover** (glass, month grid, today highlighted) | |
| Notifications | **A notification icon right of the time, at the far right edge**; click opens the Windows notification centre (`ms-actioncenter:` [U]) | Owner note. An unread badge needs a source we may not have [U]: plain icon first |
| Item hover | **A subtle rounded translucent plate** behind the hovered (or pressed) item, like macOS | Light veil over light text, dark veil over dark text |

## 3. Menus

| Part | Decision | Notes |
|---|---|---|
| Style | **Our glass menus** (rounded 14 px, row radius 9 px, hover plate), for every menu, from the start | Changes `shell-design.md`: M1 planned native `TrackPopupMenuEx` menus and glass menus in M3. Glass menus need a popup window per menu, keyboard navigation (arrows, Enter, Esc, access keys), dismissal on outside click and focus loss, submenus, and UI Automation later. Planned as their own package |
| Row icons | **Yes** | Own glyph set, no Windows or Apple assets |
| Shortcut hints | **Yes**, right-aligned, dimmed | Only where the action has a real shortcut |
| Dock icon menu | **App actions only**: window list (check mark on the active one), New window, Unpin/Pin, Show in Explorer, Close all windows, Quit | Dock settings are not in this menu |
| Empty dock area | **Dock settings menu**: Magnification on/off, Appearance (submenu), Light/dark (Auto, Light, Dark), Hide automatically (M3), Dock settings… | |
| Top bar app menu | App name header, New window (Ctrl+N), Minimise (Win+↓), Hide others, Close window (Alt+F4), Quit app | From page 2 |
| dbb menu | About, Appearance…, Settings…, Show Windows taskbar, Restart dbb, Quit dbb | From page 2 (right click on the Windows glyph) |

## 4. Status items (right group, M3)

| Part | Decision | Notes |
|---|---|---|
| Items, left to right | Tray chevron, volume, network, battery (icon + percentage) | Battery only on machines with one (not for a UPS) |
| Popovers | **One small glass popover per item**, not a combined control centre | Volume: slider + output device; network: Wi-Fi list + settings link; battery: time left + power mode. **Placement** (owner, 2026-12-05): a popover of a top bar item is centred horizontally under that item and pushed into the work area (`Anchor::BelowCentred`); the dbb and app-name menus and About hang from the item's left edge like macOS menus. **Look**: the dock's glass (`bar::render::popup_look`: the same `glass.*` settings; under `scheme = auto` the scheme the dock is showing). **Hover**: every control lights up with the top bar's plate (0.17 white or 0.11 black, 1.6 times that pressed, radius 9 px), the focused one too; no fade (popups have no animation clock). **Pin** (owner, 2026-12-05, for debugging and usability): every popover has a small pin button (the `Pin` glyph, 24 px square, the same hover and pressed plate) at the right end of its first row (calendar: after the month buttons; About: end of the title row; volume: after the level; network and battery: end of the connection block), and `P` pins it too. A **pinned** popover stays open: an outside click, losing focus and a display change do not close it. It gives the foreground back to the window the user had at once, stays where it is above windows like the bars (hidden while a fullscreen app runs on its monitor), keeps updating (volume level, network list, calendar midnight, battery) and answers hover, clicks and the wheel without taking focus (`WS_EX_NOACTIVATE`). A click on it makes it take the foreground so the keyboard works (it lets go when the user goes elsewhere); Esc then unpins and closes it. A pick that would close an open popover (a link, "Settings…") leaves a pinned one open. The pin again (it shows `Unpin` while pinned) makes the popover a normal open one, closed by an outside click; its bar item closes it. Several can be pinned at once, and menus or other popovers open over them without closing them. Not saved: a restart starts with none; `--pin-popover calendar\|volume\|network\|battery\|about` (repeatable, standalone and guard) opens them pinned at start |
| Battery | **Icon + percentage** | |
| Tray icons | **Behind a chevron**: a glass popover with the background apps' icons | Only if the tray-host spike passes (`shell-design.md` §6.5); otherwise the chevron opens the "show Windows taskbar" fallback |
| Mouse wheel on the volume icon | **Changes the volume** | 2 % per notch; a high-precision wheel adds up its deltas to whole notches. The wheel goes to the item under the pointer (the system's "scroll inactive windows" setting, on by default) |
| Volume item (built) | **Speaker icon with 0, 1, 2 or 3 waves** by level (up to 33 %, 66 %, 100 %), crossed when muted; left of the network item, in the right group. Setting `top_bar.volume` (default on); hidden when there is no output device | Our own glyphs (`Glyph::Speaker0` to `Speaker3`, `SpeakerMuted`). `dbb_win::audio`: one worker thread (MTA) that blocks until `IMMNotificationClient` (default device, devices added or removed) or `IAudioEndpointVolumeCallback` (volume, mute) reports a change; no timer, no polling; the worker only runs while the setting is on |
| Volume popover (built) | **Mute button, slider with the level in percent, list of output devices, "Sound settings…"** | Slider: press or drag (the popup captures the mouse), arrows 2 %, Page Up/Down 10 %, Home/End 0/100 %; M mutes; Tab moves between slider, mute and settings; raising the volume of a muted device unmutes it. **The device list is read-only**: the default device is checked, but switching it needs the undocumented `IPolicyConfig`, which we do not use. "Sound settings…" opens `ms-settings:sound`, where the user switches. At most 8 devices are listed. A device row lights up under the pointer like the others but has no action. The calendar's day cells do the same. The popover follows changes made elsewhere (keyboard keys, other programs, a device plugged in) while it is open |
| Network item (built) | **Wi-Fi fan with 0, 1, 2 or 3 arcs** by signal (under 20 %: a dot only; then thirds), **Ethernet** (a wired or any non-Wi-Fi connection), **a globe with an exclamation badge** when the network reaches no internet, **the fan crossed out** without a connection; right of the speaker, left of the battery. Setting `top_bar.network` (default on); hidden when the network list manager does not answer | Our own glyphs (`Glyph::Wifi0` to `Wifi3`, `Ethernet`, `NoInternet`, `NetworkOff`, `Lock`). `dbb_win::network`: one worker thread (MTA) that blocks until `INetworkListManagerEvents` / `INetworkConnectionEvents` (connectivity or a connection's properties) or a WLAN notification (`WlanRegisterNotification`: connected, disconnected, signal quality, radio, adapter arrival and removal) reports a change; no timer, no polling; it only runs while the setting is on. The connection shown is the one that reaches farthest, then a physical adapter over a virtual one, then wired over Wi-Fi; the adapter type comes from `GetAdaptersAddresses` (`IfType` 71 is Wi-Fi). The signal and the SSID come from `WlanQueryInterface` (current connection); the bars change the icon only when the bucket changes |
| Network popover (built) | **The current connection (name, kind, internet or not), the Wi-Fi networks in range, "Network settings…"** | The list is `WlanGetAvailableNetworkList`: one entry per name, strongest first, at most 10, a check on the connected one, a padlock on a secured one, the signal as the fan; the connected one is kept even when it is not among the strongest. **A scan (`WlanScan`) is requested only when the popover opens** and the list is read and followed only while it is open (the scan notifications do not wake the worker otherwise). A click on a network **with a saved profile connects** (`WlanConnect`, the profile's own key); a network without one opens `ms-settings:network-wifi` (no password field here); the connected one does nothing; "Network settings…" opens `ms-settings:network`. Up/Down/Tab walk the rows, Enter or Space presses, Esc closes. A PC without a Wi-Fi adapter shows the connection and the settings row only |
| Battery item (built) | **A battery outline lying on its side with the percentage ("83%") beside it**, right of the network item, left of the bell. The fill is in fifths (up to 20 % one fifth, up to 40 % two, ... 100 % full); **charging**: the fill with a lightning bolt; **on mains power, not charging**: a full battery with a plug; **10 % and under on the battery**: an empty outline with an exclamation mark. Setting `top_bar.battery` (default on); **hidden on a PC without a battery** (`GetSystemPowerStatus` `BatteryFlag` 128, or an unknown state or level) **and not shown for a UPS** (owner, 2026-12-05: `CallNtPowerInformation(SystemPowerCapabilities)` says `SystemBatteriesPresent` false or `BatteriesAreShortTerm` true; read together with every status read) | Our own glyphs (`Glyph::Battery1` to `Battery5`, `BatteryCritical`, `BatteryPlugged`, `BatteryCharging1` to `BatteryCharging5`), one colour like the rest of the bar (no red at a low level). **No worker thread and no timer**: the level (`GUID_BATTERY_PERCENTAGE_REMAINING`) and the power source (`GUID_ACDC_POWER_SOURCE`) are `RegisterPowerSettingNotification`s of the app window, registered only while the setting is on; `PBT_APMPOWERSTATUSCHANGE` and the wake-up add the rest; the energy saver (`GUID_POWER_SAVING_STATUS`) is the registration that refraction already makes, shared (nothing is registered twice). The effective power mode has no window message: `PowerRegisterForEffectivePowerModeNotifications` calls back on a system thread (a generation counter makes a late callback of a stopped registration harmless), only while the setting is on. Every event reads `GetSystemPowerStatus` again and redraws only when the glyph or the percentage differs |
| Battery popover (built) | **The level with its icon, the state ("Charging", "On battery · 3 h 12 min left", "Plugged in · Not charging", "Fully charged"), the power mode, the energy saver, "Power settings…"** | **The power mode and the energy saver are shown, not changed**: Windows has no documented call that sets the power mode (`PowerSetActiveOverlayScheme` is undocumented, and we use no undocumented API), so "Power settings…" opens `ms-settings:powersleep`, where the user changes it. The mode row appears once the system has told the mode. The time left is the one `GetSystemPowerStatus` gives while on the battery (unknown for a moment after a change, then absent in the text); **the time until full is not shown** (the call does not give it; the battery driver's IOCTLs do, and we do not use them), so a charging battery says "Charging". The state is read again on every power event while the popover is open; nothing polls. Tab/Up/Down focus the settings row, Enter or Space presses it, Esc closes |
| Notification icon | At the far right edge, right of the status items (page 2) | |

## 5. Settings window

| Part | Decision | Notes |
|---|---|---|
| Style | **Our glass window** (sidebar + content, cards of rows) | Needs a real top-level window with text input, keyboard focus and scrolling: egui on `dbb-glass`/wgpu is the likely route (the preview already uses egui) [U] |
| Changes | **Apply instantly** (no Apply/Cancel) | Writes `settings.json`; the shell already reloads it on change (`shell-design.md` §7.1) |
| Live preview | **Yes**, a preview strip on the Appearance page | |
| Sections | General (start at sign-in, monitors, hide the Windows taskbar), Appearance (glass mode, clarity, light/dark, opacity, darkened edge), Top bar (show, glass background and its opacity, window title, clock format, seconds, notification icon, status items), Dock (show, size, icon size, hover effect, magnification amount, name label, space, unpinned running apps), Pinned apps, Advanced (log folder, restore Windows taskbar, reset), About | Opened from the dbb menu and the empty-dock menu |

## 6. Multi-monitor and edge cases

| Part | Decision | Notes |
|---|---|---|
| Top bar | **On every monitor** | |
| App name on each top bar | **The front app on that monitor** (the most recently active window whose monitor is this one) | Needs a per-monitor "last active" in the app model |
| Dock | **One dock that follows the cursor** to the monitor it is on | **Trigger:** the cursor stays on another monitor for **350 ms** (a dwell timer started on the monitor change, cancelled if the cursor leaves; event-driven from the low-level mouse position we already get, no polling) [U: source of cursor-monitor changes without a mouse hook: to be decided in planning]. **Transition:** an animation: the dock slides down off the old monitor and up onto the new one (about 200 ms each, ease-out) [timings to tune]. **Screen space:** the strip is **reserved only on the dock's current monitor**; maximised windows on the old and new monitor resize when it moves (accepted by the owner) |
| Apps in the dock | **All apps** (pinned + every running app, any monitor) | With `dock.monitor = "all"` (owner, 2026-12-05) there is a dock on every monitor, each with its own strip; all show the same apps |
| Fullscreen app | **Hide the bars on that monitor only** | As `shell-design.md` §4.4 |
| Dock edge | **Bottom only** | |
| First start (no pins) | **Import the Windows taskbar pins** | Pinned shortcuts are `.lnk` files in `%APPDATA%\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar` [U on Windows 11; packaged-app pins may live elsewhere] |

## Scope changes against `shell-design.md`

These choices move work into M1 or add packages; to be scheduled when M1 is planned in detail:

- Dock magnification (default hover effect) and the bounce: per-frame dock animation (M1 had no dock animations).
- Glass menus everywhere (M1 had native menus).
- Glass settings window (planned after M3).
- Calendar popover on the clock, and the notification icon.
- Top bar app menu with per-app actions (New window, Hide others, Quit).
- One dock following the cursor across monitors (M1 had one dock per monitor).
- Importing the Windows taskbar pins.
