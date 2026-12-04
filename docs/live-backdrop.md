# Live backdrop without display affinity

> **Layout note (2026-12-04):** the code moved. `spikes/glass-shader` is now the library `crates/dbb-glass` (renderer, shaders, tests) and the CLI `tools/glass-lab`; `spikes/glass-preview` is `tools/glass-preview`. `spikes/live-backdrop` stays, as a member of the root workspace. This design record keeps the old paths and the crate name `glass-shader`. See `docs/code-structure.md`.

Status: design note and spike plan, 2026-12-04. Nothing in it is built. Scope: where the refraction mode (option C of
`glass-rendering-options.md`, shader in `spikes/glass-shader`) gets the pixels behind the glass, live, without
`SetWindowDisplayAffinity`.

Legend: **[V]** verified on Microsoft Learn (link given), **[U]** unverified (field knowledge or estimate, to be
measured), **[M]** measured in this repo (`spikes/glass-preview/README.md`, "Cost" and "Findings").

## Recommendation

Use a **mirror window**: a second, hidden window of ours that sits directly **under** the glass in z-order, covers the
glass rect plus the blur margin, and lets DWM fill it with what is behind it. We capture only that window with
Windows.Graphics.Capture (`CreateForWindow`). Our glass is above the mirror, so it is never in the mirror's content:
no feedback loop, no display affinity, and the bars stay in every screenshot and recording.

Two ways to fill the mirror, spiked in this order:

1. **M1, host backdrop mirror.** One sprite visual painted by `Compositor.CreateHostBackdropBrush()` with no effects.
   DWM paints it with the composed desktop behind the mirror: windows, shadows, animations, popups, video, Mica and
   acrylic of other windows. No window tracking at all. Two unknowns decide it: whether DWM still draws the host
   backdrop of a cloaked window, and whether a window capture of a window shows its host backdrop at all.
2. **M2, thumbnail mirror.** The mirror holds one DWM thumbnail (`DwmRegisterThumbnail`) per top-level window that
   intersects the region, plus the desktop (`Progman`), laid out 1:1 in z-order. Its content is independent of where
   the mirror is, so it can be cloaked or off-screen. Needs z-order tracking with WinEvents and loses window shadows
   and DWM animations.

Fallback order at runtime: M1 -> M2 -> option B (DWM glass, the default mode, no refraction). Option B is also what
the bar shows for the few hundred milliseconds before the first mirror frame.

If both mirrors fail the spike, the plan is **candidate 1, per-window capture** composited by us. It works with
documented APIs only, but it costs one capture session per window behind the bar, is the most code, and can draw
a yellow capture border around every window behind the bar if the OS refuses `IsBorderRequired = false`.

Rejected: the Magnification API (its pixel callback works only when DWM is off [V], so on Windows 11 its output can only
be read by capturing its window, which is M with more risk; it also needs a polling refresh), feedback
cancellation (cannot recover anything under opaque glass; ghosting and drift elsewhere), Desktop Duplication (no
exclusion without affinity), option B with overlays as the refraction mode (it has no smooth lens; it stays the
default mode and the fallback).

Why M first:

| | M1 host-backdrop mirror | M2 thumbnail mirror | 1 per-window capture | old live mode (affinity) |
|---|---|---|---|---|
| NVIDIA Instant Replay | no affinity, expected fine [U] | no affinity, expected fine [U] | no affinity, expected fine [U] | **stops** [M] |
| fidelity | everything DWM composes [U] | windows without shadows or DWM animations [U] | same as M2 | everything |
| capture sessions | 1 per bar, region-sized | 1 per bar, region-sized | 1 per window behind, window-sized | 1 per monitor, monitor-sized |
| window tracking code | none | z-order and rects from WinEvents | the same plus session lifecycle | none |
| capture border risk | on our hidden mirror only | on our hidden mirror only | on every window behind the bar | on the monitor |
| latency behind the content | 1 to 2 frames [U] | 1 to 3 frames [U] | 1 to 2 frames [U] | 0 to 1.5 ms frame age, 1 to 2 frames [M]/[U] |
| main unknown | host backdrop in a window capture of a cloaked window | thumbnails in a window capture | border consent; desktop window capture | none (rejected by the owner) |

## Requirement

From the owner, 2026-12-04 (not to be reopened):

- In the refraction mode the backdrop is **live, always**: content animating behind the bar, windows dragged behind it,
  and video show in the refraction.
- **No display affinity of any kind** on any window of ours: `WDA_EXCLUDEFROMCAPTURE` (and `WDA_MONITOR`) make NVIDIA
  ShadowPlay / Instant Replay stop with "A protected app is preventing desktop capture" [M].
- The bars may appear in the user's own screenshots and recordings (desirable).

From the project rules (`AGENTS.md`): event-driven, near-zero idle CPU, measure before and after; clean room (Seelen
UI is not read for this note).

From the look spec (`liquid-glass-look.md`), what the shader reads:

- The lens reads inward only, up to `0.35 x height` from the edge: inside the glass rect.
- The blur reads beyond the glass rect by about `3 x sigma`, plus the 18 px film and shadow margin. At the tinted end
  (sigma `0.25 x h`) that is about `0.75 h + 18` px: 140 px for the 160 px test glass, 46 px for the 37 px top bar
  and 78 px for the 79 px dock at 100 %, twice that at 200 %.
- So the backdrop needed is the glass rect grown by that margin. For a full-width top bar on 2560x1440 at 200 %:
  2560 x (74 + 2 x 111) = 2560 x 296 px, about 0.76 Mpx (20 % of the monitor).

## The core problem

A capture of the monitor (WGC `CreateForMonitor` or Desktop Duplication) contains our own glass. The pixels under the
glass in frame N are our output of frame N-1, so the shader would refract itself. `WDA_EXCLUDEFROMCAPTURE` was the
answer ("everywhere else, the window does not appear at all" [V:
[SetWindowDisplayAffinity](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowdisplayaffinity)])
and is now ruled out. There is no other exclusion in WGC: `GraphicsCaptureSession` has only `DirtyRegionMode`,
`IncludeSecondaryWindows`, `IsBorderRequired`, `IsCursorCaptureEnabled` and `MinUpdateInterval` [V:
[GraphicsCaptureSession](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession)].
So a clean live backdrop has to come from a source that never contains our glass in the first place.

## What triggers NVIDIA's "protected app"

NVIDIA does not document it. What is known:

- A window with a display affinity triggers it: observed here with `WDA_EXCLUDEFROMCAPTURE` on the preview bubble [M].
  Removing the affinity (snapshot mode, which still runs WGC sessions for its grabs) avoids it [M, README "Findings"].
- Users report it with DRM video in a browser tab (a Spotify tab in Firefox) and with games that use anti-cheat
  [U: [NVIDIA forum thread](https://www.nvidia.com/en-us/geforce/forums/geforce-graphics-cards/5/567562/a-protected-app-is-preventing-desktop-capture/)].
  Both plausibly set a display affinity or present hardware-protected content.
- Plausible triggers, then: any top-level window with `WDA_MONITOR` or `WDA_EXCLUDEFROMCAPTURE`, and protected
  (DRM) swap chains or video surfaces. Neither is used by any candidate below.
- Not expected to trigger it [U]: other apps running WGC sessions (OBS runs next to ShadowPlay), cloaked windows (the
  shell cloaks windows on other virtual desktops all the time), DWM thumbnails (the taskbar uses them), the
  Magnification API's filter list (no affinity is set).

Every spike package therefore has a manual NVIDIA check (procedure in "Spike plan") with a positive control:
`glass-preview --live` must still show the toast on the same driver, or the test proves nothing.

## Candidates

### 1. Per-window capture, composited by us

Create a `GraphicsCaptureItem` per window with `IGraphicsCaptureItemInterop::CreateForWindow` [V:
[CreateForWindow](https://learn.microsoft.com/en-us/windows/win32/api/windows.graphics.capture.interop/nf-windows-graphics-capture-interop-igraphicscaptureiteminterop-createforwindow)]
for every visible top-level window that intersects the region, plus the desktop window, and draw them in z-order into
a region-sized texture. Our windows are simply not in the set.

- **Window set and z-order, event-driven.** `SetWinEventHook` (out of context) for `EVENT_OBJECT_LOCATIONCHANGE`,
  `EVENT_OBJECT_SHOW` / `HIDE`, `EVENT_OBJECT_CLOAKED` / `UNCLOAKED`, `EVENT_OBJECT_REORDER`,
  `EVENT_SYSTEM_FOREGROUND`, `EVENT_SYSTEM_MINIMIZESTART` / `END`, `EVENT_SYSTEM_MOVESIZESTART` / `END`,
  `EVENT_OBJECT_DESTROY`; rebuild the list with `EnumWindows` (z-order) on structural events. Rects from
  `DWMWA_EXTENDED_FRAME_BOUNDS` [V: DWMWINDOWATTRIBUTE]. `EVENT_OBJECT_LOCATIONCHANGE` also fires for the caret
  and cursor; filter on `OBJID_WINDOW` and top-level handles. CPU while the mouse moves: to be measured [U].
- **Dragging is cheap.** A moved window's content does not change, so a drag needs no new capture frame: the
  compositor redraws the last frame at the new rect. Latency is the WinEvent delivery plus one render [U].
- **Session count and start latency.** Usually 1 to 4 windows behind a top bar or a dock (a maximized window, the
  desktop, a popup); 10 or more when windows are cascaded [U]. A new session's first frame took 12 to 24 ms here
  (monitor capture) [M]; for a window that enters the region during a drag that is 1 to 2 frames of a missing
  window. Mitigation: start the session on `EVENT_SYSTEM_MOVESIZESTART`, before the window reaches the bar, and keep
  sessions for windows within a "near" band for a few seconds.
- **Secondary windows.** `IncludeSecondaryWindows` (build 26100+) adds `WS_POPUP` / `WS_EX_TOOLWINDOW` windows that
  intersect the main window, **clipped to the main window's bounds** [V:
  [IncludeSecondaryWindows](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.includesecondarywindows)].
  Menus and tooltips that stick out of their owner, and popups of other processes, still need their own sessions.
  Short-lived menus may be gone before their first frame arrives.
- **Desktop.** Capture of `Progman` / `WorkerW` (wallpaper and icons) by `CreateForWindow` is not documented and the
  desktop's window layering changed in 24H2 [U]. Fallbacks: draw the wallpaper ourselves from `IDesktopWallpaper`
  (no icons, no animated wallpapers), or keep a snapshot of the desktop.
- **Missing compared with the screen** [U]: window shadows (drawn by DWM outside the window), DWM animations
  (open, close, minimize, snap: the window is drawn at its final rect while DWM animates it), the cursor, possibly
  the acrylic of other windows (what a window capture shows for a backdrop-brush window is unknown). Under the
  default blur (sigma 6) missing shadows read as a slightly lighter strip; missing animations show for about 200 ms.
- **Minimised and cloaked windows** are skipped (not on screen). Windows on other virtual desktops are
  shell-cloaked (`DWMWA_CLOAKED`) [V]. Protected windows come out black, as in any capture.
- **Yellow border.** Each session must set `IsBorderRequired = false`. The OS honours it only after the user
  consented through `GraphicsCaptureAccess.RequestAccessAsync(Borderless)`, which needs the
  `graphicsCaptureWithoutBorder` capability in a package manifest; otherwise setting it "will succeed, but the value
  will be ignored" [V:
  [IsBorderRequired](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.isborderrequired)].
  glass-preview (unpackaged) saw `false` accepted on 26300 [M], but whether the border is really absent for
  unpackaged apps on every build is [U]. With per-window capture a refused border is a yellow frame around every
  window behind the bar: not shippable.
- **Cost at 2560x1440.** DWM renders each captured window into its capture surface on every update of that window,
  whole window, not just our region [U]: a maximized browser playing 1080p60 video means about 15 MB written 60 times a
  second, as with monitor capture. Memory: about 15 MB per buffer per maximized window, two or three buffers per pool
  [U]. `DirtyRegionMode = ReportOnly` lets us skip copies whose dirty rects miss our region, but DWM still renders
  the frame [U].
- **NVIDIA:** no affinity; expected fine [U].

Verdict: works with documented APIs, but it is the most code and the most per-window risk. Planned fallback only.

### 2. Magnification API with a window filter

`MagSetWindowFilterList(hwnd, MW_FILTERMODE_EXCLUDE, ...)` is supported (include mode is not, since Windows 7); "the
magnification window itself is automatically excluded"; it needs a WDDM driver [V:
[MagSetWindowFilterList](https://learn.microsoft.com/en-us/windows/win32/api/magnification/nf-magnification-magsetwindowfilterlist)].
So a magnifier control at 1:1 scale, with its source set to the region and our windows excluded, renders exactly the
backdrop we want. Getting its pixels is the problem:

- `MagSetImageScalingCallback` "is deprecated in Windows 7 and later ... There is no alternate functionality" and
  "works only when DWM is off" [V:
  [MagSetImageScalingCallback](https://learn.microsoft.com/en-us/windows/win32/api/magnification/nf-magnification-magsetimagescalingcallback)].
  DWM cannot be turned off on Windows 8 and later, so this path is unsupported. WebRTC's magnifier capturer still
  uses it, on a dedicated thread with a message loop, primary screen only because "the magnification library crashes
  under some screen configurations", and without dirty-region detection [U: WebRTC
  `modules/desktop_capture/win/screen_capturer_win_magnifier.h`, BSD, header read only].
- The other way to read it is a window capture of the magnifier's host window. That is the mirror idea (M) with a
  legacy renderer inside it.
- **Refresh is polled.** The control renders when its source is set again or it is invalidated; Microsoft's sample
  drives it from a timer [U]. That breaks the event-driven rule. A WGC monitor session with dirty regions could be
  the trigger, which means two capture paths for one backdrop.
- Cost: historically a GDI/CPU-heavy path [U]. Multi-monitor: crash reports above [U]. Supported on 26100: the
  functions are documented without a deprecation note (except the callback) [V], behaviour [U].
- NVIDIA: no affinity; unknown otherwise [U].

Verdict: rejected. M gives the same "screen minus our windows" through DWM itself, without polling or a legacy
renderer.

### 3. Feedback cancellation (capture with our glass, subtract it)

Our layer is premultiplied src-over: `S = c + (1 - a) D` (S on screen, c and a ours, D the backdrop).

- **Where `a = 1`** (the whole glass body today), `S = c` and D is gone. Nothing can be recovered.
- **Translucent body, `a = 1 - e`:** `D = (S - c) / e`. Error amplification is `1 / e`: 8-bit rounding of S
  (±0.5 level) becomes ±10 levels at `e = 0.05`; DWM's blend precision, colour management (auto colour management,
  HDR) and dithering are amplified the same way [U]. The blur averages much of that noise away (sigma 6 averages
  about 450 px), but:
  - c must be the exact frame DWM composed into this capture. c depends on D, so it changes whenever the backdrop
    changes; matching the wrong present makes the error `|c_t - c_(t-1)| / e`, large exactly when something moves.
    Matching present IDs to capture `SystemRelativeTime` is possible but fragile [U].
  - The real backdrop shows through the glass, unrefracted, at `e` opacity: black text on white behind the bar is a
    sharp ghost of `0.05 x 255 = 13` levels, a double image next to the lensed copy. It contradicts the look.
  - The loop (output depends on the recovered D, which carries the output's error) can drift or oscillate [U].
- **Alternate frames** (no glass every other frame): visible flicker at half the refresh rate. Rejected outright.
- **Background model** (take pixels outside the glass from the live monitor capture, keep the last clean pixels
  under it, as the drop refresh does today [M]; shift regions of windows that move, using WinEvent deltas): fails
  for everything that changes only under the glass. A top bar sits on the tab strip and title bar of a maximized
  window, which are never visible elsewhere; a dock covers a video's controls. Those stay stale until a clean
  refresh, which hides the bar for about 21 ms [M]. Motion compensation needs per-window segmentation, which is
  candidate 1 done badly.
- NVIDIA: no affinity; fine [U].

Verdict: rejected. No variant is live under the glass.

### 4. Option B plus overlays

The DWM host backdrop brush with the composition effect graph [V:
[composition effects](https://learn.microsoft.com/en-us/windows/apps/develop/composition/composition-effects)], and
our own premultiplied overlay above it.

- **Exact in B:** blur (sigma from appearance), saturation, and even the luma-adaptive veil:
  `(1 - a) B + a (V0 + k l)` is linear in B, so it is `ArithmeticComposite` of B and `Grayscale(B)` with
  `k2 = 1 - a`, `k3 = a k`, `k4 = a V0` [U: exactness]. Live, no lag, no capture, almost no app cost.
- **Exact as a static overlay** (look spec, owner decision 7): edge hairlines, dark edge, drop shadow. One caveat:
  the look spec makes the hairline an addition to the backdrop colour and cuts the shadow over light backdrops; a
  static overlay can only approximate both.
- **Lost:** the smooth lens with its fold, dispersion, per-pixel light/dark scheme follow-up (needs a CPU-side luma
  we cannot read back: "the app cannot read the pixel data back" [V:
  [CreateHostBackdropBrush](https://learn.microsoft.com/en-us/uwp/api/windows.ui.composition.compositor.createhostbackdropbrush)]).
- **Stepped lens:** 3 to 4 nested bands, each a masked copy of the backdrop with a `Transform2DEffect` scale
  toward the centre. It gives a staircase, not a fold, and it cannot give the "same travel all around the edge" of
  the look spec on a 5:1 bar [U].
- Off when "Transparency effects" is off or under power policies [V: same page].
- NVIDIA: nothing to react to.

Verdict: the default mode and the fallback, not an answer to the refraction requirement.

### 5. Other sources

**M. Mirror window (recommended).** A window of ours whose content DWM produces from what is behind the glass,
captured alone with `CreateForWindow`. The glass is above the mirror in z-order, so it is never in the mirror.

- **Placement.** Same thread as the glass. Styles `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST |
  WS_EX_NOREDIRECTIONBITMAP`; rect = glass rect + blur margin; z-order: directly below the glass
  (`SetWindowPos(mirror, glass, ...)` after every re-raise of the glass). Hidden with `DWMWA_CLOAK`, which per the docs
  leaves it "still composed by DWM" [V: DWMWINDOWATTRIBUTE]. If cloaked mirrors are not drawn into a window capture,
  M1 can instead stay uncloaked under the glass, where it shows the same pixels as the desktop it covers (LB1,
  check 3); then it must be click-through (`WS_EX_LAYERED | WS_EX_TRANSPARENT`), because the host backdrop
  "hit-tests as opaque" [V: CreateHostBackdropBrush].
- **Capture.** One session per bar, region-sized: `IsCursorCaptureEnabled = false`, `IsBorderRequired = false` (if
  the OS draws a border anyway it is around a hidden window), `DirtyRegionMode = ReportOnly`, `MinUpdateInterval` =
  one refresh period. The frame size follows the bar, not the monitor: 0.76 Mpx for the 200 % top bar.
- **No frames when nothing changes** [U]: DWM composes no frame while the desktop is still, so the session should
  deliver none. Whether a backdrop change marks the mirror dirty only when the pixels under it change, or on every
  DWM frame, decides the idle and video-elsewhere cost. glass-preview's live mode needed a pixel comparison to stop a
  redraw loop for the monitor session [M]; the mirror should not need it because our redraws are above it.
- **Latency** [U]: DWM frame N composes the moved window, renders the mirror from the same frame, and hands the
  capture to us; we render and present for frame N+1 (N+2 if we miss the deadline). Same as the old live mode.

**M1, host backdrop.** `DWMWA_USE_HOSTBACKDROPBRUSH = TRUE` on the mirror [V: build 22000+], a Windows.UI.Composition
desktop window target [V:
[ICompositorDesktopInterop](https://learn.microsoft.com/en-us/windows/win32/api/windows.ui.composition.interop/nn-windows-ui-composition-interop-icompositordesktopinterop)],
one `SpriteVisual` filled by `CreateHostBackdropBrush()`, no effect.

- Fidelity: whatever DWM composes behind the mirror, including shadows, animations, other apps' acrylic and Mica,
  popups and menus of every process, and the desktop. Not the cursor [U].
- Unknowns, each a hard gate in LB1:
  1. A window capture may draw the host backdrop as transparent, black or a fallback colour, because the window is
     rendered on its own into the capture surface [U]. Microsoft's remark "the app cannot read the pixel data
     back" may be enforced in captures too [U].
  2. DWM may skip the backdrop of a cloaked window [U].
  3. The backdrop may be rendered at reduced resolution or precision (acrylic does not need full resolution) [U].
  4. Video in a multi-plane overlay may not be in the backdrop unless DWM composes it [U].
  5. With transparency effects off or under battery saver the brush falls back [V]; M2 or B must take over.

**M2, DWM thumbnails.** The mirror is the destination of one thumbnail per window behind the region: the destination
must be a top-level window of the calling process, the source any top-level window, and Microsoft's example
thumbnails `Progman` (the desktop) [V:
[DwmRegisterThumbnail](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/nf-dwmapi-dwmregisterthumbnail)].
`DwmUpdateThumbnailProperties` sets each `rcDestination` (window rect minus region origin) and `rcSource` (the part
inside the region) [V: function exists; draw order of several thumbnails U].

- Content does not depend on the mirror's screen position, so the mirror can be cloaked or off-screen without
  click-through issues.
- Same window tracking as candidate 1, but registering a thumbnail is synchronous and costs no session: a window
  entering the region shows on the next DWM frame, not after a 12 to 24 ms session start [U].
- Fidelity: thumbnails are the windows' own content, without shadows and without DWM animation transforms [U]; Mica
  and acrylic of other windows show as in the taskbar previews [U]. Popups and menus of any process are top-level
  windows and get their own thumbnails.
- Does not depend on the transparency setting: the fallback for M1 when transparency effects are off.
- Unknown: whether a window capture of the mirror includes its thumbnails [U]. Gate in LB2.

**Desktop Duplication.** Monitor-only, with dirty and move rects [V:
[Desktop Duplication API](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/desktop-dup-api)]. No window
exclusion except the affinity. Same feedback problem as a monitor WGC capture; no advantage. Rejected.

**WGC settings that matter for any source** [V: GraphicsCaptureSession]: `DirtyRegionMode` (26100+; skip copies that
miss the region), `MinUpdateInterval` (cap the rate; the frame watcher sets 1 ms to see every frame), 
`IsCursorCaptureEnabled = false`, `IsBorderRequired = false` (consent rules above), `IncludeSecondaryWindows`
(26100+, per-window only). HDR: a BGRA8 pool clips HDR content; use FP16 end to end on HDR monitors [V:
[Screen capture](https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture)].

**Rejected without a spike:** undocumented shared DWM thumbnail visuals and DWM injection (same reasons as options D
and F of `glass-rendering-options.md`); a "capture-only" second copy of the glass (any window we draw is either in
the monitor capture or excluded by an affinity).

## Getting the frame to the shader

glass-preview reads the rect back to the CPU: 1.2 to 2.2 ms per changed 496x256 rect [M]. For a 0.76 Mpx top-bar
region that is about 3 MB per frame, 180 MB/s with video behind the bar, and several ms of CPU per frame [U]. Not
acceptable as "near-zero". The product path is GPU-only: the capture's D3D11 device on the same adapter as wgpu's
D3D12 device, `CopySubresourceRegion` of the region into a texture shared by NT handle, a shared fence signalled by
D3D11 and waited on by the D3D12 queue, the texture wrapped for wgpu through its DX12 hal [U: wgpu 30 hal API
surface]. Spike package LB4.

## What still needs a measurement

1. M1: does a window capture of a mirror show its host backdrop, cloaked and uncloaked; resolution and precision
   vs a clean monitor grab; video in an overlay plane; behaviour with transparency effects off.
2. M2: does a window capture of a mirror show its thumbnails; cloaked and off-screen; thumbnail draw order; Progman
   on 24H2+ (wallpaper and icons).
3. Frame cadence of a mirror session: frames only when the pixels behind change, or every DWM frame.
4. Latency in compositor frames for a dragged window and for animated content (method in LB0).
5. Whether `IsBorderRequired = false` really hides the border for an unpackaged app on 26100 (per-window capture
   only; for M the border would be on a hidden window).
6. GPU cost in `dwm.exe` and in our process: idle, 1080p60 video behind the bar, window drag; 2560x1440.
7. CPU of the WinEvent hook while the mouse moves (M2, candidate 1).
8. NVIDIA Instant Replay with each source, by hand, with the positive control.

## Spike plan

New standalone crate **`spikes/live-backdrop`** (own `[workspace]`, like the others). Do not touch
`spikes/glass-preview`, which another agent is editing; copy what is needed (the frame watcher and the `Reader` of
`glass-preview/src/capture.rs`, the DPI and cloak helpers of `win.rs`; our own GPL code). Depend on
`glass-shader = { path = "../glass-shader" }` read-only. Use the same versions **and the same wgpu feature set** as
glass-preview (wgpu 30.0.2 `std, parking_lot, wgsl, dx12`, winit 0.30.13, `windows` 0.62) so the shared `target/` reuses
wgpu. The extra `windows` features (`UI_Composition`, `UI_Composition_Desktop`, `System` for the dispatcher queue,
`Win32_System_WinRT_Composition`, `Win32_UI_Accessibility` for `SetWinEventHook`) make one extra build of the
`windows` crate. Build rules of `AGENTS.md` apply: `cargo check` while iterating, `cargo test` and `cargo clippy`
once at the end, no `--release`, desktop self-tests once at the end and never while the owner uses the desktop.

Common acceptance block (every package, unless it says otherwise):

- **A1 Affinity.** The spike logs `GetWindowDisplayAffinity` of every window it created at start, while running and
  at exit: all `WDA_NONE (0x0)`. Any other value fails the run.
- **A2 NVIDIA (owner, by hand).** NVIDIA app: Instant Replay on, Desktop capture on, notifications on. Positive
  control first: run `glass-preview --live`; the "protected app" toast must appear and Instant Replay must turn off.
  Turn Instant Replay on again. Then run the package's mode for 2 minutes while dragging a window behind the glass
  and playing a non-DRM video behind it. Pass: no toast, Instant Replay still on (Alt+Z), and a replay saved with
  Alt+Shift+F10 shows the glass and the desktop. Record the driver version.
- **A3 Latency.** Self-test `--test drag` and `--test anim`, 30 runs each, frame watcher on the monitor
  (`MinUpdateInterval` 1 ms). The glass runs in **pass-through** debug mode (backdrop drawn 1:1, opaque, inside the
  shape), so a probe inside the glass reads the backdrop unchanged. Two probes at the same x: A above the glass
  (outside, the real screen), B inside it.
  - `drag`: a stage window with vertical colour bars, spanning A and B, moved horizontally by `SetWindowPos` in 8 px
    steps. A and B change in the same real frame; lag = compositor frames between A's change and B's.
  - `anim`: the stage animates a frame counter encoded as a colour across a stripe spanning A and B; lag = frames
    between counter k at A and counter k at B.
  - Pass: lag ≤ 2 frames at p95, ≤ 3 at max. Report ms too (refresh rate logged).
- **A4 Idle CPU.** Nothing moving behind the glass for 10 s (stage closed, mouse still): process CPU time ≤ 5 ms,
  0 glass frames rendered, capture frames counted and reported. glass-preview's snapshot mode is 0.0 ms [M]. Also
  report CPU with the mouse moving elsewhere and with a video playing elsewhere on the monitor (not behind the glass).
- **A5 GPU.** Timestamp queries of our passes; GPU engine utilisation of `dwm.exe` and of the spike
  (`typeperf "\GPU Engine(*engtype_3D)\Utilization Percentage"`, filtered by PID, 30 s average) in three states:
  idle, a 1080p60 video behind the bar, a window dragged behind the bar; each against the same state with the spike
  closed. 2560x1440, top bar full width at 200 % (2560x74 glass) and the dock (about 1580x158 at 200 %). Report;
  the pass bar is the owner's GPU budget (open question 1).
- **A6 Purity.** The glass drawn solid magenta for 30 s while the stage animates: the source never contains a
  magenta pixel (count per frame logged).

### LB0 Harness (no source yet)

Files: `spikes/live-backdrop/Cargo.toml`, `src/main.rs` (CLI, event loop), `src/glass.rs` (topmost
`WS_EX_NOREDIRECTIONBITMAP` glass window, DirectComposition premultiplied swap chain as in glass-preview,
pass-through and real-shader modes), `src/watch.rs` (frame watcher, probes, A3 analysis), `src/stage.rs` (stage
window: colour bars, counter stripe, scripted moves), `src/source.rs` (trait `BackdropSource { start, region,
take }`), `src/snapshot.rs` (one clean grab, for comparison), `README.md`.
CLI: `--source snapshot|mirror-backdrop|mirror-thumbs|per-window`, `--bar topbar|dock`, `--scale 1|2`,
`--test drag|anim|idle|purity|fidelity`, `--hide cloak|under|offscreen`, `--passthrough`.

Done when: `cargo check` clean; `--source snapshot --test drag` runs and reports a lag that grows without bound (a
snapshot is not live: proves the test detects staleness); A1 and A4 pass for snapshot.

### LB1 M1, host-backdrop mirror (decisive, first)

Files: `src/mirror.rs` (mirror window, z-order under the glass, hide variants), `src/mirror_backdrop.rs`
(dispatcher queue, `Compositor`, desktop window target, one sprite with `CreateHostBackdropBrush()`), `src/wgc.rs`
(`CreateForWindow` session with the settings above, dirty-region bookkeeping).

Checks, in order; stop at the first gate that fails and report:

1. **Gate: content.** For `--hide cloak`, then `--hide under`: frames arrive, and the region is not uniform (std of
   luma > 2 levels over a busy stage) and not the fallback colour.
2. **Gate: fidelity** (`--test fidelity`): mirror frame vs a clean monitor grab of the same rect (glass cloaked, one
   `DwmFlush`, as glass-preview's clean refresh): PSNR ≥ 40 dB and max diff ≤ 8 levels [threshold G]. Also with a
   video window behind the glass (overlay plane case).
3. **Visibility** (`--hide under` only): with the glass in a mode that leaves the margin transparent, the frame
   watcher sees no difference in the margin between "mirror on" and "mirror off" during a drag (no visible trail).
   **Input:** a scripted click (`SendInput`) in the margin reaches the stage window below.
4. A1, A3 (pass-through), A4, A5, A6, A2.
5. Transparency effects off (Settings, Personalization, Colors) and battery saver on: record what the mirror shows
   and that the content gate detects it (this is the runtime switch to M2 or B).

Done when: all gates pass for one hide variant, or a written report says which gate failed and how (screenshots of
the captured mirror in `out/`).

### LB2 M2, thumbnail mirror

Run it whatever LB1's outcome: it is the fallback when transparency effects are off.

Files: `src/mirror_thumbs.rs` (thumbnail set, `DwmUpdateThumbnailProperties`, draw order), `src/windows_set.rs`
(`EnumWindows` in z-order, filters: visible, not cloaked, not minimised, not ours, intersects the region;
`SetWinEventHook` out of context with the events listed under candidate 1; no timers).

Checks:

1. **Gate: content** as LB1, for `--hide cloak` and `--hide offscreen`.
2. **Gate: order.** Two overlapping stage windows behind the glass, raised alternately: the mirror shows the top
   one on top within 2 frames.
3. **Fidelity** vs a clean grab: report PSNR inside and outside window shadows (shadows are expected missing).
4. **Popups:** open a context menu and a tooltip of the stage window under the glass by script: both appear in the
   source within 3 frames.
5. **Desktop:** `Progman` thumbnail shows wallpaper and icons on this build (report the window class tree found).
6. A1 to A6. A4 also with the mouse moving (WinEvent cost).

Done when: gates pass, or a report says which failed.

### LB3 Per-window capture (only if LB1 and LB2 both fail)

Files: `src/per_window.rs` (session per window, pre-warm on `EVENT_SYSTEM_MOVESIZESTART`, region compositor in z-order
on the GPU), reusing `windows_set.rs`.

Checks: LB2's checks 2 to 5, A1 to A6, plus: session count and VRAM per scenario (one maximized window; five
cascaded windows); time from a window entering the region to its first frame, with and without pre-warm; **border:**
a screenshot of the windows behind the bar shows no yellow capture border (owner looks; also checked on a second,
freshly installed account if available).

### LB4 GPU path (after LB1 or LB2 passes)

Files: `src/share.rs` (D3D11 shared texture with an NT handle, shared fence, import into wgpu's DX12 device),
changes in `src/wgc.rs` and `src/glass.rs`.

Done when: CPU time per captured frame ≤ 0.3 ms at the 200 % top-bar size (was a CPU readback); A3 not worse than
with the readback; 0 wgpu validation errors; A5 reported again.

### LB5 Soak and recovery

Done when, with the chosen source: 30 min with a 1080p60 video behind the bar, working set within ±5 MB after the
first minute; the source recovers within 1 s (showing B meanwhile) after Win+L / unlock, a UAC prompt, a resolution
change, sleep / resume and a monitor unplug; A1 at the end; A2 at the end (Instant Replay still on after 30 min).

## Proposed changes to `glass-rendering-options.md` (not applied)

Options table, row C, replace the cells:

> C. Screen capture + own shader (a live backdrop from a DWM-filled mirror window captured with WGC, see
> `live-backdrop.md`; GPU shader; composition swap chain) | Full: any refraction, dispersion, blur, specular |
> Low CPU / low GPU: one region-sized capture per changed frame plus the shader [U] | 1 to 2 frames behind the
> content [U] | Windows 11 26100+ for the WGC settings used [V] | High

Section C, replace the bullet "**Our bars disappear from every screenshot ...**" and the
`SetWindowDisplayAffinity` sentence before it with:

> - No display affinity is ever set: `WDA_EXCLUDEFROMCAPTURE` makes NVIDIA Instant Replay stop ("A protected app
>   is preventing desktop capture"), see `spikes/glass-preview/README.md`. The feedback loop is avoided by never
>   capturing the monitor: the backdrop comes from a hidden mirror window under the glass (`live-backdrop.md`). The
>   bars appear in screenshots, recordings and screen shares.

and in the GPU bullet replace "a monitor-sized copy per changed frame" by "a region-sized copy (the glass plus the
blur margin) per changed frame".

"D, E, F" section, replace the Magnification sentence with:

> The Magnification API can exclude windows (`MagSetWindowFilterList`), but its pixel callback works only with DWM
> off, so on Windows 11 its output can only be read by capturing its window, with a polled refresh; dropped in favour
> of the mirror window (`live-backdrop.md`). `DwmEnableBlurBehindWindow` no longer blurs on Windows 8 and later. [U]

Decision table, replace the second row and add one:

> | **True refraction** (option C: our own shader over a live backdrop) is an **opt-in mode**, off by default. The
> backdrop is live at all times in that mode, from the mirror window of `live-backdrop.md`; fallback B. | 2026-12-04
> | Users who switch it on accept 1 to 2 frames of lag behind the content and extra GPU. The bars stay visible in
> captures. |
> | **No window of ours ever sets a display affinity.** | 2026-12-04 | NVIDIA Instant Replay and other recorders keep
> working; the refraction mode cannot use capture exclusion. |

"How phase 2 builds it", step 3, append: "Its backdrop source is the one chosen by the `live-backdrop` spike (M1, M2
or per-window capture), behind a `BackdropSource` interface, with B as the runtime fallback."

"Inputs still needed", the answered paragraph: replace "only the opt-in C hides them" by "the opt-in C keeps them
visible too (no display affinity)".

## Open questions for the owner

1. **GPU budget** (still open in `glass-rendering-options.md`): what extra `dwm.exe` plus app GPU is acceptable idle
   and with a video behind the bar? LB1 to LB3 report numbers against it.
2. **Fallback when no live source works** (transparency effects off and M2 failing, capture unavailable on the
   secure desktop): show B (live, no lens; recommended) or the refraction over a frozen snapshot?
3. **Fidelity trade-off if M1 fails:** M2 and per-window capture lose window shadows and DWM's open / close /
   minimize animations behind the glass (about 200 ms each). Acceptable?
4. **Consent prompt / packaging:** only relevant if per-window capture is needed. A borderless per-window capture may
   need a one-time Windows consent prompt and a package identity (`graphicsCaptureWithoutBorder` capability). Is
   packaging the app (MSIX or a sparse package) acceptable?
5. **HDR monitors in v1?** An FP16 capture and shader path costs twice the bandwidth; BGRA8 clips HDR content behind
   the glass.
