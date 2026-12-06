# Media player (top bar item and popover)

Status: **spec, not built** (2026-12-06). Owner's request: "a media player showing what media is currently playing, with
pause, previous and next buttons (showing the title and the cover too), with a bigger version and more controls when you
click on it; support browser media, VLC etc. and Spotify".

Layout and look follow `visual-design.md` §2 (top bar) and §4 (status items, popovers, pinning). Settings keys:
`shell-design.md` §7.2. Sizes are design sizes at scale 1.0 and 100 % DPI unless marked otherwise; the bar multiplies
them by `top_bar.scale` (default 0.75) and the monitor DPI, a popover by the monitor DPI only (as every popover).
`[U]` marks what is not verified on a real machine; `[V]` what a cited document states.

Clean room: Seelen UI's media module was **not** studied for this spec. Every behaviour below comes from Microsoft's
documentation, the players' own documentation and this project's existing patterns. No `CREDITS.md` line is needed.

## 1. Recommendation

- **One source of truth: Windows' global media sessions** (`Windows.Media.Control`,
  `GlobalSystemMediaTransportControlsSessionManager`, "GSMTC"): the same list the Windows media flyout and the
  hardware media keys use. One worker thread in `dbb-win` owns it and wakes only on its events. No polling, no timer
  while the popover is closed.
- **Compact item in the right group, nearest the clock**: small rounded cover, title (and artist at 70 %), then
  previous, play/pause and next. A click on the cover or the title opens the popover; the buttons act at once.
- **Popover**: large cover; title, artist, album; source app; seek bar with elapsed and remaining time (seekable when
  the app allows it); previous, play/pause, next; shuffle and repeat when the app supports them; the other players
  (switch between them); "Open <app>". Pinnable like every popover.
- **VLC 3** does not report to Windows: document the third-party SMTC plugin for VLC 3; no code of ours (§2.3).

## 2. Source of truth: GSMTC

### 2.1 API

| Piece | Use | Doc |
|---|---|---|
| `GlobalSystemMediaTransportControlsSessionManager::RequestAsync()` | Once per worker start. Windows 10 1809+ [V] | [manager](https://learn.microsoft.com/uwp/api/windows.media.control.globalsystemmediatransportcontrolssessionmanager) |
| `GetSessions()`, event `SessionsChanged` | The list of sessions (one per publishing app or browser profile) | same |
| `GetCurrentSession()`, event `CurrentSessionChanged` | "The session the system believes the user would most likely want to control" [V]; our tie-breaker (§3) | [GetCurrentSession](https://learn.microsoft.com/uwp/api/windows.media.control.globalsystemmediatransportcontrolssessionmanager.getcurrentsession) |
| Session: `SourceAppUserModelId` | The publishing app (packaged AUMID with `!`, an explicit AUMID, or an exe name such as `Spotify.exe` [U]) | [session](https://learn.microsoft.com/uwp/api/windows.media.control.globalsystemmediatransportcontrolssession) |
| Session: `TryGetMediaPropertiesAsync()`, event `MediaPropertiesChanged` | `Title`, `Artist`, `AlbumTitle`, `AlbumArtist`, `Subtitle`, `PlaybackType`, `Thumbnail` (`IRandomAccessStreamReference`) | same |
| Session: `GetPlaybackInfo()`, event `PlaybackInfoChanged` | `PlaybackStatus` (Closed, Opened, Changing, Stopped, Playing, Paused), `Controls` (`Is*Enabled`), `IsShuffleActive`, `AutoRepeatMode`, `PlaybackRate` | [controls](https://learn.microsoft.com/uwp/api/windows.media.control.globalsystemmediatransportcontrolssessionplaybackcontrols) |
| Session: `GetTimelineProperties()`, event `TimelinePropertiesChanged` | `StartTime`, `EndTime`, `Position` "current as of `LastUpdatedTime`" [V], `MinSeekTime`, `MaxSeekTime` | [timeline](https://learn.microsoft.com/uwp/api/windows.media.control.globalsystemmediatransportcontrolssessiontimelineproperties) |
| Session: `TryPlayAsync`, `TryPauseAsync`, `TryTogglePlayPauseAsync`, `TrySkipNextAsync`, `TrySkipPreviousAsync`, `TryChangePlaybackPositionAsync(ticks)`, `TryChangeShuffleActiveAsync`, `TryChangeAutoRepeatModeAsync` | Our commands | session |
| `Windows.Graphics.Imaging.BitmapDecoder` | Cover decode and scale in one step (any WIC format: JPEG, PNG, BMP, WebP and HEIC when their codecs are installed) | [BitmapDecoder](https://learn.microsoft.com/uwp/api/windows.graphics.imaging.bitmapdecoder) |

The manager is documented with the `globalMediaControl` app capability [V]. That capability applies to packaged apps;
an unpackaged full-trust process like `dbb-shell.exe` calls it without a manifest entry [U: confirmed by the existing
unpackaged tools that use it, not by a Microsoft page]. Failure handling: §8.

### 2.2 Which players publish

| Player | Publishes? | Notes |
|---|---|---|
| Spotify (desktop and Microsoft Store) | Yes | Title, artist, album, cover, timeline [U: shuffle/repeat enabled flags] |
| Chrome, Edge, Brave, Vivaldi, Opera (Chromium) | Yes, one session per browser (profile) for the tab Chromium picks | Chromium's hardware media key handling, on by default. Title, artist and artwork come from the page's [Media Session API](https://developer.mozilla.org/docs/Web/API/Media_Session_API) (YouTube, YouTube Music, SoundCloud, Spotify Web set it); a page without it gives the tab's title and no cover [U] |
| Firefox | Yes, Windows 8.1+ [V] | `media.hardwaremediakeys.enabled` (on by default; off hides Firefox from the list) [V: [Mozilla support](https://support.mozilla.org/kb/control-audio-or-video-playback-your-keyboard)]. Artwork from the Media Session API [U] |
| mpv 0.39+ | Yes, `--media-controls` (Windows only) [V: [manual](https://mpv.io/manual/stable/#options-media-controls), [PR 14338](https://github.com/mpv-player/mpv/pull/14338)] | Shows "Unknown app" and no icon unless mpv is registered with `mpv --register` [V]; our name fallback covers it (§4.6) [U: whether the option is on by default] |
| Windows Media Player (new), Movies & TV, other apps on `MediaPlayer` / `SystemMediaTransportControls` | Yes | [Microsoft: integrate with SMTC](https://learn.microsoft.com/windows/apps/develop/media-playback/integrate-with-systemmediatransportcontrols) |
| Electron players (Tidal, YouTube Music desktop wrappers) | Yes when they play through Chromium's media session [U] | |
| foobar2000 | [U] 2.x is reported to publish natively; older versions need a component | Verify on the owner's machine with the dump tool (§10, P1) |
| MusicBee, iTunes, Winamp | No without a plugin [U] | Not our problem to solve; listed so the owner knows |
| **VLC 3.0.x** | **No** | §2.3 |
| VLC 4 (development) | [U] A `win_smtc` module was proposed in [VLC MR !3010](https://code.videolan.org/videolan/vlc/-/merge_requests/3010); whether a released build ships it is not verified | Works like any app once it publishes |

### 2.3 VLC 3

VLC 3 does not register with the system media transport controls. Options:

| Option | Cost | Risk | Verdict |
|---|---|---|---|
| **A. Document the third-party plugin** [vlc-win10smtc](https://github.com/spmn/vlc-win10smtc) (GPL-3.0; VLC 3.0.x and 4 nightlies; copy `libwin10smtc_plugin.dll` to `<VLC>\plugins\misc`, enable "Windows SMTC integration" under Advanced Preferences > Interface > Control Interfaces [V: its README]) | A line in the settings row and in this doc. No code | The user installs a DLL into VLC; we ship nothing of it | **Recommended** |
| B. Our own VLC fallback: read "<file> - VLC media player" from the window title (the apps model already gets `EVENT_OBJECT_NAMECHANGE`), send `WM_APPCOMMAND` play/pause/next/previous to its window | One package (about 300 lines + tests) | Title only, no cover, no play state, no position; whether VLC 3 acts on `WM_APPCOMMAND` is [U]; a special case per player | Only if the owner wants VLC without a plugin |
| C. VLC's HTTP/Lua interface | Needs a password set by the user | Polling an HTTP endpoint breaks "no polling" | Rejected |

## 3. Session choice

The bar and the popover show **one** session, the *shown session*. Rule (pure, `media::select`, unit-tested):

1. **The user's pick** (a click on a row of "Other players" in the popover) wins while that session exists **and no
   other session started playing after the pick**. A pick is not saved.
2. Else the **Playing** session that started playing most recently (the worker stamps each session's transition into
   Playing with a monotonic tick).
3. Else (nothing plays) the session that **played most recently** (paused Spotify stays on the bar after a pause).
4. Else **GSMTC's current session**.
5. Else the first session in GSMTC's order.

Sessions in status **Closed**, and sessions in **Stopped** or **Opened** with an empty title, are not candidates. A
session that has never played and has a title (a paused tab after a reload) is a candidate under 4 and 5.

Why ours and not only `GetCurrentSession`: the system's choice is right in the common case and the rule falls back
to it, but it can lag behind a session that just started playing or be null while sessions exist [U]. The rule
differs from the system's only while two sessions play at once; the hardware media keys keep following the system's
choice (we do not intercept them).

**Sessions that go away.** When the shown session leaves the list (an app quits, a browser tab navigates and its
session is made again), the bar keeps the last shown content for a **grace of 1500 ms** (one one-shot UI timer,
`TIMER_MEDIA_GRACE`, armed only at that moment); if a session of the same AUMID comes back inside it, the switch is
seamless; otherwise the rule picks again, and with no candidate the item is removed (the right group closes up).

**Empty title.** A session whose title becomes empty while it is shown (Chromium between two videos [U]) keeps its
previous title for the same 1500 ms grace; after it, the title is the source app's name ("Spotify").

## 4. OS layer: `dbb_win::media`

### 4.1 Threads

Same shape as `dbb_win::audio` (one worker, a job channel, a generation counter, a `notify` callback):

- **Worker thread** `dbb-media`, MTA (`RoInitialize(RO_INIT_MULTITHREADED)`), started by `start(notify)` while
  `top_bar.media` is on, ended by `stop()` (generation moves on; a slow old worker never publishes). It owns the
  manager, the sessions and every event token, and blocks on `Receiver<Job>`.
- **Event handlers** (`TypedEventHandler`s on WinRT thread-pool threads, GSMTC is agile) do one thing: send a job
  (`SessionsChanged`, `Current`, `Props(id)`, `Playback(id)`, `Timeline(id)`) and return. They never read properties.
- **Async completions** (`TryGetMediaPropertiesAsync`, thumbnail `OpenReadAsync`, decoder calls, every `Try*Async`
  command) use `Completed` handlers that send a job back (`PropsReady`, `CoverReady`, `CommandDone`); **the worker
  never blocks on another process**. A player that hangs leaves its own job pending; the others keep working.
- The worker **coalesces**: after a wake it drains the channel and keeps the latest job per (kind, session).
- It publishes a `State` (below) into a mutex and calls `notify` **only when the published state differs** in a field
  the UI shows. The shell's `notify` is `msgs::post_media()` (`WM_APP_MEDIA = WM_APP + 22`, one in flight, like
  `post_audio`).

### 4.2 Published state

```rust
pub struct State {
    pub available: bool,                 // the manager answered; false: hide everything (§8)
    pub sessions: Vec<Session>,          // GSMTC order, Closed ones left out
    pub system_current: Option<u64>,     // GetCurrentSession's id
}
pub struct Session {
    pub id: u64,                         // ours, given on first sight, keyed by the session object's identity
    pub aumid: String,                   // SourceAppUserModelId (trimmed, at most 512 chars)
    pub title: String, pub artist: String, pub album: String,   // tidied, at most 512 chars each (§9)
    pub status: Status,                  // Closed | Opened | Changing | Stopped | Playing | Paused
    pub controls: Controls,              // bit set: play, pause, toggle, previous, next, seek, shuffle, repeat
    pub shuffle: Option<bool>, pub repeat: Option<Repeat>,      // None: the app does not say
    pub rate: f64,                       // PlaybackRate, 1.0 when absent
    pub playing_since: Option<u64>,      // monotonic ms of the last transition into Playing (§3)
    pub last_played: Option<u64>,        // monotonic ms when it last left Playing
    pub cover: Option<Arc<Cover>>,       // §4.4
    pub timeline: Option<Timeline>,      // only while timeline_wanted (§4.3)
}
pub struct Timeline { pub start: i64, pub end: i64, pub position: i64,          // 100 ns ticks
                      pub min_seek: i64, pub max_seek: i64, pub base_utc: i64 }  // FILETIME ticks (§4.3)
```

Calls the UI makes (all return at once; the work is a job): `start`, `stop`, `state() -> State` (a clone; covers are
`Arc`), `command(id, Command)`, `set_timeline_wanted(bool)`, `set_cover_px(small, big: Option<u32>)`,
`refresh()` (explorer restarted, §8).

`Command`: `PlayPause`, `Previous`, `Next`, `Seek(ticks)`, `Shuffle(bool)`, `Repeat(Repeat)`. `PlayPause` uses
`TryTogglePlayPauseAsync` when `IsPlayPauseToggleEnabled`, else `TryPauseAsync` while Playing and `TryPlayAsync`
otherwise. Seek clamps to `[min_seek, max_seek]`. A command that fails or answers `false` is logged at debug and
asks for a refresh of that session (some players change state without raising an event [U]). No optimistic flip of
the play glyph: the next `PlaybackInfoChanged` (typically well under 100 ms [U]) changes it.

### 4.3 Timeline without a ticking timer

- **Subscription follows the popover.** `TimelinePropertiesChanged` is registered on the shown session only while the
  popover is open or pinned and visible (`set_timeline_wanted(true)`), and removed when it closes. Then the worker
  reads `GetTimelineProperties()` once. While the popover is closed no timeline event wakes the worker, and
  `Session::timeline` is `None`.
- **Base time.** `Position` is current as of `LastUpdatedTime` [V]. On a read made for a `TimelinePropertiesChanged`
  event, a `LastUpdatedTime` older than the event's arrival by more than 2 s, or 0, or in the future, is replaced by
  the arrival time (players that update the position but not the time [U: tune with the dump tool]). On a read made
  when the popover opens, `LastUpdatedTime` is used as it is.
- **Shown position** (pure, `media::timeline`): while Playing,
  `position + (now_utc - base_utc) * rate`, clamped to `[start, end]`; otherwise `position`. `now_utc` is
  `GetSystemTimePreciseAsFileTime`.
- A timeline is shown only when `end > start`. Live streams and players without one (Arc publishes none) show no seek
  band and no times: the band collapses, the popover is shorter (6.1).

**What ticks, exactly**: only the popover's own popup timer (`popup::Timer`, the one the calendar uses), and only while
all of these hold: the popover is open (or pinned and not hidden by a fullscreen app), the shown session is Playing, it
has a timeline, and no seek drag is in progress. Each tick is a **one-shot** armed for

`min(ms until the shown elapsed time reaches its next whole second, ms for the fill to move 2 physical px)`, floored at
**100 ms** (at most 10 Hz), plus 15 ms of margin.

A 3-minute track on a 272 px bar ticks once per second; a 10-second clip ticks at 10 Hz. A tick redraws two text
images and two quads. The compact item **never** ticks and shows no progress. A pending seek (user released the knob)
shows the requested position until the next timeline event or 2 s, on the same timer.

### 4.4 Covers

- **Read and decode on the worker**, never on the UI thread: `Thumbnail.OpenReadAsync` → read at most **8 MiB**
  (`DataReader.LoadAsync`, a larger stream is "no cover") → hash the bytes (FNV-1a 64) → if the hash equals the cached
  one of that session, stop → `BitmapDecoder::CreateAsync`; reject `PixelWidth` or `PixelHeight` above 8192 →
  `GetPixelDataAsync(Bgra8, Premultiplied, BitmapTransform { ScaledWidth/Height: fit in the box, InterpolationMode:
  Fant }, RespectExifOrientation, ColorManageToSRgb)` → `DetachPixelData` → RGBA premultiplied (the bar uploads it with
  `Alpha::Premultiplied`, as `apps::icons`).
- **Two sizes, decoded once each per cover**: `small` = the larger of the bar's cover box and the popover's row
  cover box (28) at the largest DPI that has a bar; `big` = the popover's cover box (272 × popover DPI / 96), **only
  for the shown session and only while the popover is open or pinned** (decoded when it opens; a reopen with the same
  track reuses it). **No letterbox, no bars.** `small` is a square cut from the middle of the picture (the bar's 20 px
  cover and the rows' 28 px cover are squares). `big` is `size` wide (the box's width) and as tall as the picture's
  shape says, `cover_height`: height = width x h / w, held between 9:16 tall (x 16/9) and 16:9 wide (x 9/16); a picture
  beyond that is cut at the middle. Both are scaled to cover their box, then cut (`cover::plan`, `cover::crop`; the
  scaled bitmap is at most 4 x `size` a side, so a 1:1000 picture is squeezed a little rather than held in memory).
  `Image` carries `size` (the box it was made for, the cache key), `width` and `height`; `Cover::source` is the picture's
  own size, known from the small decode, so the popover sizes its cover box before the big image has arrived.
- **Cache**: per session, the last cover (`Arc<Cover { hash, small, big: Option<Image> }>`), at most 8 sessions.
  Memory: small ≤ 56 × 56 × 4 B (12.5 KiB at 200 %) per session; one big ≤ 544 × 544 × 4 B (1.13 MiB at 200 %,
  289 KiB at 100 %). Total under 1.3 MiB plus the GPU copies in the open windows. The big image is dropped when the
  track changes while the popover is closed.
- **Late artwork**: browsers often send the title first and the artwork in a second `MediaPropertiesChanged` [U];
  every properties event re-reads the thumbnail and the hash makes a repeat free. A `set_cover_px` change (DPI,
  `top_bar.scale`) re-reads the current reference.
- **No cover** (`Thumbnail` null, read or decode failed): the item and the popover show the source app's icon
  (`apps::icons`, the dock's worker) on a rounded plate; without an icon, `Glyph::MusicNote` on the plate.

### 4.4a The source app's volume (`dbb_win::audio::app`)

For the popover's volume row (6.1) and the top bar's volume slider (5.2a). **Registered only while somebody needs it**,
and there are two owners (`media::volume::Owner`): the popover (`start` on `opened`, `stop` on `closed`, `stop` while a
pinned one is hidden under a fullscreen app, `start` again when it is back) and the bar (`start` while the item and
`top_bar.media_volume` are on, pointed at the shown session's app; `stop` when either goes or the last bar goes). The
worker stops with the last owner's `stop`; with no owner nothing exists.

- One worker thread `audio-app` (MTA, the pattern of `audio`): the default output device's `IAudioSessionManager2`
  (`RegisterSessionNotification`: a browser's session appears when its audio starts), the sessions that belong to the
  app (`IAudioSessionControl2::GetProcessId`, each with an `IAudioSessionEvents`: `OnSimpleVolumeChanged` and
  `OnSessionDisconnected`), the master `IAudioEndpointVolume` callback (for the fallback) and an
  `IMMNotificationClient` (default device changed). Every callback only sends a job; the worker re-reads, keeps the level
  for `state()` and calls `notify` (`post_media`, and `media::update` reports it) when the level differs. No polling.
- **Which sessions** (`pick::matches`, pure): a session's process belongs to the app when its pid is the target's, or its
  AUMID (`GetApplicationUserModelId`, packaged apps) equals the session's AUMID, or its image path is the image path of the
  app's running window (`Source::running`), or the AUMID is an image name (`chrome.exe`) and the image has that file name.
  A browser's helper processes share the image, so all of them match.
- **One number**: the sessions are set together (`SetMasterVolume` on each; raising above 0 also unmutes) and the **loudest**
  is shown; muted only when every session is. Our own writes carry `EVENT_CONTEXT`, so their echo is not news; a read does
  not overwrite a set that is still queued (`Shared::pending`).
- **Fallback**: no session of the app (it is not playing, or not known): the level is the default device's master volume and
  says `Scope::System`; the row labels it "System 43%". A session appearing moves the row to the app at once.
- **Retarget**: `start` on a running worker points it at the new app and clears the shared level at once, so the old app's
  level is never shown for the new one; the worker publishes the new app's level when it has read it (also when it equals
  the old one).
- Calls: `start(target, notify)` (runs already: it retargets), `retarget`, `stop`, `state() -> Option<Level>`,
  `set_volume`, `set_muted`. The shell side is `media::volume` (the target from the session's AUMID and `AppId`).

### 4.5 Required `windows` features

Add to the root `[workspace.dependencies]` only (never in a member): `"Media"`, `"Media_Control"`,
`"Storage_Streams"`, `"Graphics_Imaging"`. Already there: `Foundation`, `Foundation_Collections`, `Win32_System_WinRT`,
`Win32_System_Com`, `Win32_UI_Shell`. Adjust to what the compiler asks; nothing else changes in `Cargo.toml`.

### 4.6 Source app name and icon (in `dbb-shell`, `media::source`)

From `aumid`, first match wins:

1. A running app in the apps model with that AUMID (window property store), or, for an AUMID ending in `.exe`, a
   running app whose image file name matches: its name and icon (`apps::icons`).
2. `shell:AppsFolder\<aumid>` (packaged apps, and unpackaged apps whose Start shortcut carries the AUMID): its
   display name and icon. The display name is read on the media worker (MTA, `SHCreateItemFromParsingName`), cached
   per AUMID; the icon goes through `apps::icons` with `Target { aumid }`.
3. The AUMID itself, without `.exe` and without a package suffix; no icon (`Glyph::MusicNote`).

"Open <app>" is a **left click on the app's dock icon**, decided from the window model (`media::app_of`, a copy of the
model's apps that the app refreshes on every change of the dock's view) by the dock's own rule (`apps::click::decide`),
except that nothing is minimised:

- a window of the app behind another one is activated (`apps::launch::activate`), a minimised one is restored; the most
  recently active window is the one;
- the app's window already in front: nothing happens (the dock would minimise it);
- no window of the app (not running, or hidden in the tray): launched as the dock launches a pin (`apps::launch::run`):
  through `source.icon` (the app's path target) when the source has one, else `shell:AppsFolder\<aumid>`. The launch is
  reported to the window model like a dock click's (`dock::ui::launch_done` → `Tracker::launched`): the dock icon
  bounces, and a second "Open" while the app starts finds it (`media::app_in`) and does nothing.

The popover closes (a pinned one stays) and keeps the foreground away from the user's window only when the click raised
or started an app; with nothing to do the user's window is given back as for any close. A browser comes to the front with
whatever tab it has; no API selects the tab.

## 5. Top bar item ("compact")

### 5.1 Placement

**Right group, the innermost item (nearest the clock), left of the tray row.** Reasons:

- The left half belongs to the front app: its title changes on every window switch and is already cut before the
  clock; media there would cut it further or fight it.
- The right half is where status lives (macOS puts Now Playing in its right-hand menu extras), and the popover is
  centred under its item like the others.
- The tray chevron stays next to the speaker (`visual-design.md` §4: it must not move when the row opens); the glyph
  cluster stays intact; the one item with text stands alone next to the clock.

```text
[⊞] Firefox  YouTube – Mozilla Firefox      Sat 5 Dec 12:05   [▣ Song title  Artist ⏮ ⏸ ⏭ ──●──] | [‹ tray] [🔈][wifi][▭ 83%][🔔]
```

The thin line before the tray row is the divider (5.2a); the slider after the buttons is the app's own volume (5.2a).

### 5.2 Contents and sizes (scale 1.0, 100 % DPI; the default scale 0.75 gives about three quarters)

Strip 37 px, plates 33 px tall (inset 2 px top and bottom, as every item).

| Part | Size | Notes |
|---|---|---|
| Info area (cover + text) | `PAD_X` 7, cover 20 × 20, gap 6, text ≤ 200, `PAD_X` 7 | One hover plate (pill, radius = half its height) |
| Cover | 20 × 20, corner radius 4, centred vertically | The image as is (no tint); app icon or `MusicNote` when none (§4.4). `top_bar.media_cover` off: no cover, the text starts after `PAD_X` |
| Title | 13 px regular (the bar's text style, floor 12 px), 100 % | Cut with an ellipsis |
| Artist | 13 px regular, 70 % (`style::TITLE_OPACITY`), 8 px after the title | `top_bar.media_artist` off: none. Dropped first when it would be shorter than 48 px (the name/title rule of the left group, `fit_texts`) |
| Previous, play/pause, next | glyph box 14, plate 28 × 33 each (`PAD_X` on both sides), plates touch | Play shows `MediaPause` while Playing, `MediaPlay` otherwise |
| Volume slider (`top_bar.media_volume`) | After the next button: plate 78 × 33 (`PAD_X` + 64 px track + `PAD_X`), track 64 × 4 (radius 2), knob 12 px | See 5.2a. Only with an audio session; the first thing dropped on a narrower bar |
| Gap after the item | 6 | Before the tray chevron (or the speaker); the divider (5.2a) stands in the middle of it when the tray row follows |
| Full width | 7 + 20 + 6 + ≤ 200 + 7 + 3 × 28 + 6 = **≤ 330** (≤ about 248 at 0.75); with the slider 78 more: **≤ 408** | |

#### 5.2a The divider and the volume slider

**Divider.** A thin vertical line between the item and the tray row, drawn like the dock's divider between pinned and
running apps (`dock/layout.rs`, `dock/render.rs`): 1 px wide, a share of the strip tall (3/5, the dock's 48 of about 79),
the ink at 0.28 opacity. It stands in the middle of the 6 px gap after the item (3 px from the item's end), centred
vertically, in the ink behind the gap (the tray icons' ink: no item's plate decides it). Shown only while **both** the item and
the tray row (its chevron, which the row always keeps; expanded: before the first icon) are on the bar. No click, no
hover, no plate. It is part of the item's slide: `Frame::media_shifted` moves it with the item while the tray row runs.

**Slider.** The playing app's **own** volume (not the system volume), the number the popover's volume row shows for
`Scope::App` (4.4a). After the next button, inside the item (inside the plate with `top_bar.item_background.media`):

- Track 64 px long and 4 px thick (radius 2), the knob a 12 px circle whose centre runs from the track's left edge (0 %) to its
  right edge (100 %); the plate (hover and click area) is the track and `PAD_X` on both sides, 33 px tall. All sizes scale
  with `top_bar.scale`. Ink: the item's (`Item::MediaVolume`): track at 0.28, the filled part up to the knob at 0.9 (0.4
  while the app is muted), the knob solid.
- Input: **press** on the plate jumps the knob to the pointer; **drag** follows it, and the bar **captures the mouse**
  (`SetCapture` on the bar's input window, released when the button goes up; a capture taken away, `WM_CAPTURECHANGED`,
  forwarded as `Pointer::Cancel`, ends the drag too), so the drag goes on
  outside the bar and triggers no tray or media click; the wheel over the plate steps 5 % a notch (`media_volume::WHEEL_STEP`,
  a high-precision wheel adds up). x maps linearly onto the track, whole percent, clamped to 0 and 100 %. Hover (and drag) shows
  the hover plate over the whole slider, stronger while dragging. A raise above 0 unmutes, as in the popover.
- Value and updates: `media::volume::state()` (the popover's watcher, 4.4a): the loudest of the app's sessions, **live** through
  `IAudioSessionEvents::OnSimpleVolumeChanged` (and the session create / disconnect events); no polling. The change posts
  `WM_APP_MEDIA`, `media::update` reports it, the bars draw again only when the percent or the muted flag changed. A set from
  the bar is drawn at once (the watcher keeps it while the write is pending).
- **No session: no slider.** `Scope::System` (the fallback of the popover's row), no level yet, or an app with no audio
  session (an Arc tab, say) draws no slider and reserves no room.
- The watcher runs while the item is on a bar and `top_bar.media_volume` is on (even where the bar has no room for the
  slider), retargeted when the shown session changes; it stops when either goes (and with the last bar).
- Pointer: like the media buttons, the slider is not under the pointer while the tray row runs its slide (`tray_motion::live`);
  after the run the pointer is looked up again.

Glyphs: **our own vector glyphs** in `dbb_win::glyph` (`MediaPrevious`, `MediaPlay`, `MediaPause`, `MediaNext`,
`Shuffle`, `Repeat`, `RepeatOne`, `MusicNote`), like every status item: same tint, hard shadow copy and box rules. The
brief named Nerd Font glyphs; the bundled JetBrainsMono Nerd Font has equivalents, but text glyphs have font-metric
ink boxes and a different shadow path than the rest of the bar. Open decision 5.

Ink: per element, `style::resolve` (wallpaper luma, or the glass scheme when `top_bar.item_background.media` or the
strip decides). **Disabled** buttons (`Is*Enabled` false): 35 % opacity, no hover plate, no click.

### 5.3 Clicks and hover

| Where | Left click | Right click | Hover |
|---|---|---|---|
| Cover or text (`Item::MediaInfo`) | Opens the popover (closes it if pinned, as every item) | Same as left | Plate; after 400 ms, when the text is cut or hidden, the system tooltip "Title — Artist · Album (App)" (`top_bar/tip.rs`) |
| Previous (`Item::MediaPrev`) | `Command::Previous` (the app decides between restart and previous track) | Nothing | Plate |
| Play/pause (`Item::MediaPlay`) | `Command::PlayPause` | Nothing | Plate |
| Next (`Item::MediaNext`) | `Command::Next` | Nothing | Plate |
| Volume slider (`Item::MediaVolume`) | Press jumps, drag follows (5.2a); never a click | Nothing | Plate over the slider |

The release counts on the item the press went down on (existing `input::State`). The wheel does nothing here, except over
the volume slider (5 % a notch). A
button click never opens the popover and never takes the foreground.

### 5.4 Narrow bars

The right group fills from the screen edge inwards (`compose::Cursor`); the media item is laid out with the tray row
by one pure function (`top_bar/media_row.rs::fit`, unit-tested), given the room left after the speaker:

1. The media item gets its preferred level as long as the tray chevron still fits beside it.
2. The tray row then fits into what is left (its icons yield first, into "more", as today).
3. With less room the media item steps down, then goes; the chevron goes last (as today).

So, from a wide to a narrow bar, what goes first: tray icons into "more" → **the volume slider** (it stays only while
the title and artist are whole; no text is cut for it, and its room is never taken from the tray row's chevron) → artist →
title cut down to 48 px →
title gone (cover + 3 buttons) → previous and next gone (cover + play/pause) → the media item gone → the tray row
gone → volume, network, battery, bell (unchanged). The left text is not touched while the clock is shown (as today).

### 5.5 Visibility

Shown when `top_bar.media` is on, the worker is `available`, and §3 yields a session. Hidden otherwise, with the
1500 ms grace of §3 for a shown session that vanishes. Every bar (every monitor) shows the same session.

`top_bar.item_background.media`: one glass plate behind the whole item (cover, text, the three buttons and the slider), like the
app island (`Frame::media_island`), drawn in by `plate_gap_inset` on both sides; the hover plates of the four parts sit
above it.

## 6. Popover ("expanded")

### 6.1 Layout (100 %, glass pixels; width 300, radius 14 = `menu::style::RADIUS`, content inset 14)

```text
 x: 14                                                          286
 ┌────────────────────────────────────────────────────────────────┐ y 0
 │ [ic16] Spotify                                          [pin24] │ 14..42   header: app icon 16, name 12 px 70 %
 │ ┌────────────────────────────────────────────────────────────┐ │ 50
 │ │                                                            │ │
  │ │         cover 272 × 272 here (1:1), radius 10              │ │   272 wide, as tall as the picture (below)
  │ │                                                            │ │
  │ └────────────────────────────────────────────────────────────┘ │ 322 = 50 + cover height
  │ Song title (15 px semibold, 1 line, ellipsis)                   │ +10: 332..352
  │ Artist (13 px, 70 %)                                            │ 354..372   (row absent when empty)
  │ Album (12 px, 55 %)                                             │ 372..388   (row absent when empty)
  │ ━━━━━━━━━━━━━━━●───────────────────────────────────────────── │ +4: 392..408 seek band, track 4 px at y 398..402
  │ 1:23                                                     −2:05 │ 408..422 11 px 70 %   (band and times absent without a timeline)
  │  [⇄]          [⏮]          ( ⏸ )          [⏭]           [↻]   │ +6: 428..468 transport (+8 after the texts without a timeline)
  │ [🔈]  ●━━━━━━━━━━━━━━○──────────────────────────  System 43%    │ +4: 472..504 volume row (absent until a level is read)
  │ ──────────────────────────────────────────────────────────────  │ +4: 508..519 separator (11)
 │ Other players                                                   │ +26 header (only with 2+ sessions)
 │ [cv28] Video title                                       [⏸]   │ +40 per row, at most 4
 │        Firefox · Playing                                        │
 │ ──────────────────────────────────────────────────────────────  │ +11
 │ Open Spotify                                                    │ 28 (menu row)
 └────────────────────────────────────────────────────────────────┘ +8
```

**What is absent leaves no gap**, and the rhythm is tight: 8 to 12 px between groups (the title 10 under the cover, the
band 4 under the texts, the transport 6 under the times, the volume row 4 under the transport, the separator 4 under the
volume row). Height (100 %, one session, a square cover, no other player), from `Layout::new(dpi, Shape)`:

| Case | Height |
|---|---|
| Timeline, artist, album, volume row | **555** |
| No timeline (no band, no times: -32) | 523 |
| No volume row (-36) | 519 |
| No timeline, no volume row | 487 |
| No artist (-18), no album (-16) | 537, 539 |
| Cover 16:9 (153 high, -119) / 9:16 (484 high, +212) | 436 / 767 |

Shuffle and repeat being absent changes nothing (the transport row and the centred play button stay). Each other player
adds 26 + 40 per row + 11 (632 with one, 712 with three, 752 with four, with the volume row and the timeline). Too tall
for the work area: the existing `fit_dpi` shrinks it. The popover re-fits in place (`Shape` changed: rows, cover shape,
text rows, timeline, volume row; same `after_change` path) when a track of another shape or a timeline or a level
arrives; it keeps its place under its anchor.

| Part | Size and rule |
|---|---|
| Header | Height 28. App icon 16 (§4.6) at x 14, name 12 px 70 % at x 38, cut before the pin button (24, `pin_box`, `pin_room`) |
| Cover | **272 wide at (14, 50), as tall as the picture**: 272 x h / w (`cover_height`), held between 9:16 tall (484) and 16:9 wide (153); radius 10, **no letterbox bars** (the worker made the image exactly that size, cutting a longer or wider picture at the middle). The shape comes from `Cover::source` (known from the small decode), so the box is right before the big image is decoded. No cover: a square plate at 8 % ink with the app icon at 64 px, else `MusicNote` 48 px |
| Title, artist, album | The title row is always there (empty: the app name). The artist and album rows are there only when they have text: an empty one has no height and no gap |
| Seek band | Only with a timeline that has a length (`end > start`). Full content width 272, 16 tall (hit area; 4 under the texts), track 4 tall radius 2 at 22 % ink, fill 100 % ink; knob 12 px circle only while hovered, focused or dragged. Seekable only when `IsPlaybackPositionEnabled` and `max_seek > min_seek`; otherwise no knob, no hover, the fill only. **No timeline: the band and the times are absent (no height, not hit, not in the Tab walk)** |
| Times | Directly under the band (14 tall). Elapsed left at x 14, remaining "−m:ss" right-aligned at x 286; `h:mm:ss` from one hour. 11 px, 70 % |
| Transport | Row 40 (6 under the times, 8 under the texts without a timeline). Play/pause plate 40 (circle, glyph 24) centred at x 150, **with a resting plate at 11 % ink** so it reads as a button; previous and next plates 32 (glyph 18) centred at x 90 and x 210; shuffle plate 28 (glyph 16) at x 14, repeat at x 258. Shuffle and repeat are **absent** (not dimmed) when `IsShuffleEnabled` / `IsRepeatEnabled` are false; the row and the play button do not move. Active shuffle or repeat: the glyph at 100 % with a 4 px dot under it; inactive 55 %. Repeat cycles None → List → Track (`RepeatOne`) → None |
| Volume row | Only while a level is read (`Snap::volume`; the row appears a few ms after opening, from the first read of `audio::app`). Row 32 (4 under the transport): speaker plate 28 at x 14 (a mute toggle; `glyph_for` the level, crossed when muted), slider x 48, 162 wide (hit band 32 tall; track 4 tall radius 2 at 22 % ink, thumb 16 inset by 8 so it stays in the band, always drawn as in the volume popover; fill in the accent, `dim` when muted; the thumb takes the accent while held or focused), level text 11 px 70 % right-aligned in the last 72: "43%", or **"System 43%"** when the app has no audio session and the row sets the output device (4.4a) |
| Other players | Only with 2+ candidate sessions: every candidate except the shown one, in §3 order, at most 4. Row 40: cover 28 radius 5 (or app icon) at x 14; title 13 px at x 50; "App · Playing/Paused" 11 px 70 %; play/pause plate 28 (glyph 14) at x 258. A click on the row picks that session (§3 rule 1); a click on its button sends `PlayPause` to it without picking |
| Open row | "Open <app>" (menu row: height 28, `ROW_PAD_X` 10, radius 9, 13 px). Activates or launches (§4.6); closes the popover (a pinned one stays) |

**Looks clickable.** Hover and pressed plates: the popovers' (0.17 white or 0.11 black, × 1.6 pressed, radius 9; circles for
the transport and the speaker), the accent when `accent.highlights` is on (`menu_palette`, as the menus). The plate under a
control the pointer reaches (or the focus moves to) **fades in over 110 ms** (ease-out, `ease.rs`): the popup's one timer
runs a 16 ms frame only while a fade lasts (a still popover costs nothing; a frame is not counted as a timeline tick).
The seek bar and the slider draw their knob instead of a plate. A **disabled** control (not enabled by the app, e.g. Arc's
previous and next) is drawn at about 30 % ink, has no hover, no plate, no press, no action and is skipped by Tab. The open
row has the same plate; the pin button's own plate is `pin.rs`'s (hover and pressed, shared by every popover). A hand
cursor is not shown: the popup host sets no cursor per hit (`popup/`), so that stays as it is. Keyboard focus: the
focused control shows the hover plate (the seek bar and the slider their knob).

The popover follows `WM_APP_MEDIA` while open (`external_changed`): a track change redraws in place (and re-fits if its
shape changed); the shown session changing redraws everything and points the volume watcher at the new app.

### 6.2 Input

| Input | Action |
|---|---|
| Press on the seek band | Knob jumps there and follows the drag (the popup has the mouse capture); the release sends `Seek`. Esc during the drag cancels |
| Space | Play/pause (Enter or Space on a focused control presses that control instead) |
| Left / Right | Seek −5 s / +5 s (seekable only) |
| Home | Seek to the start (seekable only) |
| Page Up / Page Down | Previous / next track |
| S, R | Shuffle, repeat (when present) |
| Press on the volume slider | The volume jumps there and follows the drag (the popup has the mouse capture); each step is sent. Esc during the drag ends it (the volume stays) |
| Wheel over the volume row | ±2 % per notch (a precision wheel adds up), as the bar's volume item |
| Click on the speaker, M | Mute or unmute the app (or the system) |
| Volume slider focused | Left / Down −2 %, Right / Up +2 %, Page Down / Up −10 / +10 %, Home 0 %, End 100 % (instead of seek, rows and tracks); Space still plays and pauses |
| Tab, Shift+Tab | Walk the controls: seek, shuffle, previous, play, next, repeat, speaker, volume slider, other players' rows, open row, pin. The focused one shows the hover plate (seek bar and slider: their knob). Absent and disabled ones are skipped |
| Up / Down | Walk the "Other players" rows; Enter picks |
| P | Pin or unpin (as every popover) |
| Esc | Closes (a pinned one: unpins and closes, as every popover) |

### 6.3 Pinning

As every popover (`visual-design.md` §4): pin id `media`, `--pin-popover media`. While pinned and visible it keeps the
timeline subscription and the tick of §4.3; while a fullscreen app hides it, `set_timeline_wanted(false)` and no tick.

## 7. Settings

| Key | Default | Range | Settings app (Top bar page) |
|---|---|---|---|
| `top_bar.media` | true | bool | Items > "Media": "What is playing in Spotify, browsers and other players that report to Windows, with previous, play/pause and next. A click on the title opens the player. VLC 3 needs the vlc-win10smtc plugin." |
| `top_bar.media_artist` | true | bool | Items > "Media: artist": "Show the artist after the title." (usable only while Media is on) |
| `top_bar.media_cover` | true | bool | Items > "Media: cover": "Show the cover art left of the title." (usable only while Media is on) |
| `top_bar.media_volume` | true | bool | Items > "Media: volume": "A slider after the buttons for the playing app's own volume, when the bar has room and the app has an audio session." (usable only while Media is on; the release defaults file holds it too) |
| `top_bar.item_background.media` | false | bool | Backgrounds > "Media": "A plate behind the media item." |

All live through `settings_watch`. `top_bar.media` off: the worker stops (no thread, no manager, no event tokens), the
item and the popover go (a pinned media popover closes).

## 8. Performance

| Situation | UI thread | Worker | Timers |
|---|---|---|---|
| Setting off | nothing | no thread | none |
| On, no session | **0 wakes** | blocked; wakes only on `SessionsChanged` (an app starts publishing) | none |
| On, playing, popover closed | wakes on `WM_APP_MEDIA` only when a shown field changes: track change, play/pause, controls, cover ready, a session added or removed | wakes on the apps' properties and playback events (no timeline subscription); drops repeats | none |
| Popover open or pinned, playing | the above, plus timeline events and the tick of §4.3 (1 Hz for a normal track, at most 10 Hz) | timeline events of the shown session | the popover's one-shot |
| Popover open, paused | input and changes only | as above | none |
| Slider on the bar (`top_bar.media_volume`) | wakes on `WM_APP_MEDIA` when the app's volume changes (a bar draws again only when the percent or mute flag changed); nothing while it stays | `audio-app` blocked on its channel; wakes on the app's `OnSimpleVolumeChanged`, session create or end, device change | none |

Memory: the worker thread, the GSMTC proxies and one cover cache (§4.4, under 1.3 MiB at 200 %). No new GPU resource
in the bar beyond one image slot per bar (a 20 to 40 px cover) and the glyph images.

Wake counter: `DBB_TRACE` counts `WM_APP_MEDIA` posts and popover ticks (`media-posts`, `media-ticks` per second), so
the owner's idle check reads them.

## 9. Failure modes and safety

| Case | Behaviour |
|---|---|
| `RequestAsync` fails or is denied | `available = false`, item hidden, one `warn` with the HRESULT. Retried at the next `top_bar.media` change, `WM_APP_TASKBAR` (explorer restarted) or session unlock; never in a loop |
| The media service goes away (RPC disconnected, server unavailable on any call) [U: where GSMTC is hosted and whether an explorer restart breaks the manager] | The worker drops every object and requests the manager again, at most once per 5 s; until it answers, `available = false` |
| A player publishes no cover | App icon, else `MusicNote` (§4.4) |
| Cover too large, corrupt or an unsupported format | "No cover" for that track; logged at debug once per hash |
| Stale data (a player says Playing after it stopped, a timeline that never updates) | Shown as published; the extrapolated position stops at `end`. No guessing beyond §4.3's base-time rule |
| A player crashes | Its session leaves the list when the system notices [U: delay]; the grace of §3 then the next candidate |
| A player hangs | Its async calls never complete; its jobs stay pending; other sessions and the UI are unaffected (§4.1) |
| A session without controls | Shown with every button at 35 % and no action; the popover shows no seek knob |
| A command refused | Debug log, refresh of that session; nothing shown to the user |
| Many sessions | All tracked; "Other players" lists at most 4 |

Untrusted input: titles, artists, albums and AUMIDs come from other processes. They are trimmed, control characters
and runs of blanks become one space (`compose::left_text`'s tidy rule), each capped at 512 characters before
measuring. Covers are decoded by the system's WIC decoders with the size caps of §4.4. **Privacy**: titles and
artists are never logged at `info` or above (only at `debug`); info logs name the AUMID and counts. Nothing leaves
the machine.

## 10. Build plan

Waves run in order; packages inside a wave run in parallel and own disjoint files. Checks follow the ladder in
`AGENTS.md`; desktop checks only when the brief asks, on the secondary monitor rules.

| # | Wave | Package | Files (owned) | Acceptance |
|---|---|---|---|---|
| P1 | 1 | **OS layer** | `crates/dbb-win/src/media/{mod.rs, worker.rs, cover.rs, state.rs}`, `crates/dbb-win/src/lib.rs` (one `pub mod`), root `Cargo.toml` (the four features of §4.5), `crates/dbb-win/examples/media-dump.rs` | `cargo test -p dbb-win media`: published-state diff (a repeat does not notify), job coalescing, `PlayPause` choice from the controls, repeat cycle, seek clamp, cover box fit and the 8 MiB / 8192 px caps, hash dedupe. `cargo clippy -p dbb-win`. Owner: `cargo run -p dbb-win --example media-dump` prints one line per change (no window, no input) while Spotify, a YouTube tab and Firefox play; idle for 1 minute with nothing playing prints nothing. Records which players of §2.2 publish what (fills the [U]s) |
| P2 | 1 | **Glyphs** | `crates/dbb-win/src/glyph/{mod.rs, set.rs, tests.rs}` | `MediaPrevious`, `MediaPlay`, `MediaPause`, `MediaNext`, `Shuffle`, `Repeat`, `RepeatOne`, `MusicNote` rasterise at 11..48 px with ink inside the box (existing glyph tests extended). `cargo test -p dbb-win glyph`, clippy |
| P3 | 1 | **Config and settings rows** | `crates/dbb-config/src/{lib.rs, json.rs}`, `crates/dbb-settings/src/rows.rs` | The four keys of §7 parse, default, warn on a wrong kind, round-trip, appear in `changed_keys`; settings rows exist with "usable only while Media is on". `cargo test -p dbb-config -p dbb-settings`, clippy |
| P4 | 2 | **Model and wiring** | `crates/dbb-shell/src/media/{mod.rs, select.rs, timeline.rs, source.rs}`, `msgs.rs` (`WM_APP_MEDIA`, `post_media`), `app.rs` (start/stop on the setting, the message, explorer restart and unlock retries, `--pin-popover media`), `main.rs` (mod), `trace.rs` (two counters), `popover/mod.rs` (`Request::Media`, id `media`, the `open_as` arm), `popover/media.rs` **stub** (a compiling `Content` with the title only) | `cargo test -p dbb-shell media`: the §3 rule (pick, newest playing, last played, system current, Closed/Stopped filtering, pick cleared by a newer play, grace), the position extrapolation and clamp, the base-time rule, the tick interval (1 Hz, 2 px, 100 ms floor), source name fallback order. Clippy |
| P5 | 3 | **Top bar item** | `crates/dbb-shell/src/top_bar/{compose.rs, bars.rs, media_row.rs (new), mod.rs}` | `cargo test -p dbb-shell top_bar`: `media_row::fit` drop order (§5.4) on a ladder of widths; compose places the item innermost, never within 12 px of the clock, keeps the chevron next to the speaker, cuts the artist before the title; `has_plate`/`plates` for `.media` (one island). Clippy. Owner (secondary monitor): item appears with Spotify, buttons act, cover and ink correct on a dark and a light wallpaper, narrow bar drops in order, hidden when Spotify quits |
| P6 | 3 | **Popover** | `crates/dbb-shell/src/popover/media.rs` (replaces the stub) | `cargo test -p dbb-shell popover::media`: layout boxes of §6.1 at 96 and 192 dpi, fixed height with empty fields, the "Other players" rows, hit testing, every key of §6.2, seek drag maths and cancel, disabled states, the tick request (armed only while open + Playing + timeline, none while paused or dragging). Clippy. Owner: `--pin-popover media` with Spotify and a YouTube tab: switch players, seek, shuffle and repeat where offered, idle check below |
| P7 | 4 | **Milestone check** (coordinator) | `docs/media-player.md` (as built), `visual-design.md` §2/§4 rows | Full suite once. Owner idle check with `DBB_TRACE`: 10 minutes with nothing playing: 0 `media-posts`, 0 `media-ticks`; 10 minutes playing with the popover closed: `media-posts` ≈ track changes + state changes, 0 ticks; popover pinned on a playing track: about 1 tick per second |

P5 and P6 both call into P4's `media` module only; neither touches `app.rs`.

## 11. Open decisions for the owner

| # | Decision | Options | Recommendation |
|---|---|---|---|
| 1 | Placement | (a) right group, nearest the clock; (b) left group after the window title; (c) right group between the tray row and the speaker | **(a)**: the left half stays the front app's, the tray chevron keeps its place next to the speaker, the media item is the first thing a narrow bar shortens (§5.1, §5.4) |
| 2 | Title only or title + artist | (a) title + artist at 70 % (`top_bar.media_artist` default on); (b) title only by default | **(a)**: the artist is dropped first on a narrow bar, and within the 200 px cap both usually fit; the setting turns it off |
| 3 | Source switcher | (a) "Other players" list at the bottom of the popover, visible with 2+ sessions, one click to switch, a play/pause per row; (b) a drop-down in the popover header; (c) none: automatic only (§3) | **(a)**: no hidden UI, and pausing a background tab without switching is one click |
| 4 | VLC 3 | (a) document the vlc-win10smtc plugin; (b) our own title-and-`WM_APPCOMMAND` fallback; (c) VLC's HTTP interface | **(a)**: zero code, full metadata and cover; (b) only if a plugin is not acceptable; (c) rejected (polling) |
| 5 | Button glyphs | (a) our own vector glyphs (`dbb_win::glyph`); (b) Nerd Font codepoints from the bundled font | **(a)**: the same tint, shadow and box rules as every other bar glyph |
| 6 | Cover size in the popover | 272 wide (full width; the height follows the picture, 6.1) or a smaller 200 | **272** [U: taste; one constant] |
