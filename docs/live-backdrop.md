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
- **A window that redraws elsewhere** [M: m2-hash, 2560x1440, dock region 822x111, a maximised Electron window and
  a stage window overlapping the region, 10 s per phase]: DWM updates the whole thumbnail and the dirty report covers all
  of it, so the capture delivered a frame per compositor frame (582 glass frames in 10 s) while no pixel of the region
  changed. Cropping each thumbnail's `rcSource` to the part under the region changed nothing (582 and 583 frames: DWM
  reports the whole thumbnail anyway), and was dropped. `backdrop::gate::ChangeGate` fixes it on the capture thread
  (GPU path): the frame is copied into the top left of a scratch texture padded to a multiple of 8 (exact 2 x 2 averages
  on odd sizes; plain mips skipped rows: 111 -> 55 -> 27 -> 13), `GenerateMips` runs, mip 3 (1/8 per side, 103 x 14 texels
  for 822 x 111) goes to a staging texture; a fence signalled behind the copy is waited for (with the feed's stop event, so
  stopping the feed never waits for the GPU) before the map, on the capture thread (never the UI thread); regions above
  1 MP are not gated; the shell's `frame_dropped` hook (stale region, failed upload) makes the handler forget the last
  published picture; a frame whose texels are within 3 levels of
  the last *published* frame's (same region) is dropped (`SourceCounters::clean` and `unchanged`). The first version hashed
  the texels quantised to 6 bits: texels on a quantisation edge flipped by one level all the time and one frame in five
  still got through, so the comparison is a tolerance against the last published frame (a slow fade is shown once it has
  moved by more than 3 levels). After: 0 glass frames in 10 s for the far redraw (794 OS frames, 794 "same pixels"), 0 for
  a still desktop (was 583), 23 with the mouse moving elsewhere (was 590); a redraw under the glass still draws every
  frame (582) and the drag gate keeps lag p50/p95/max 0 frames (360/360 steps). `--pixel-gate off` in the spike is the
  before. Blind spot: a change that moves a texel of mip 3 by 3 levels or less (one lone pixel of low contrast) is not
  shown until it grows; the glass blurs it away. Memory: the scratch texture has the frame's size (padded) plus a mip
  chain, a third more, per feed: about 44 MB at 4K (3840 x 2160) and about 178 MB at 8K (`MAX_PIXELS`, a little over
  8K UHD, is the cap past which a region is not gated). It cannot be made smaller by copying a reduced mip of the source:
  the capture texture has one mip, and `GenerateMips` needs the full-size base level to average from. A bar is far
  below that (822 x 111: about 0.5 MB); only a full-monitor popup pays it.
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
- Fidelity: thumbnails are the windows' own content (shadows and animations: see the LB2b section; Mica is exact, acrylic is not, see Known limitations);
  Acrylic of other windows does not match the screen (LB2b-2). Popups and menus of any process are top-level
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

## Owner decisions (2026-12-04, after LB1 and LB2)

- **Source: M2 (DWM-thumbnail mirror)** is the live source; M1 is rejected (LB1), per-window capture (LB3) is not
  needed. **Next: LB4, the GPU-only path** (shared texture and fence instead of CPU readback), to meet the latency gate.
- **Redraw rate: cap the bar at 60 fps** over busy content (a live wallpaper, a game, a browser under the bar drive the
  mirror at their own rate). **Fullscreen apps** (a game or video covering the monitor) switch the bar to **option B**
  (DWM glass, no lens) while they run.
- **Window shadows and DWM animations behind the glass: required.** M2's thumbnails lose both, and that is not
  acceptable. They must be restored (for example synthesised from window rects and WinEvents); see the design that
  follows LB2.
- **Fallback when no live source works: option B** (DWM glass, live, no lens).
- **GPU budget:** the LB2 numbers are accepted for now (top bar at 200 %: `dwm.exe` +3 to 5 points and the app 3 to 6 %
  while content moves behind it, 0 % idle). **HDR: later**, not v1.
- **Packaging:** not needed (no per-window capture).

### Former open questions (answered above)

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

## Shadows and animations (LB2b)

Status: 2026-12-04, after LB2. LB2b-1 (shadows and the fidelity rule, commit f7c11af) and LB2b-2 (DWM's animations measured, commit 71bd05d) are done; their measured results are in this section and correct the design below. LB2b-3 (animator: open, hide, close) is built and passes its gate (README "LB2b-3 results"). Scope: how M2 (the thumbnail mirror)
gets back the window shadows and DWM's window animations behind the glass, which the owner ruled required ("Owner
decisions" above). Clean room: nothing here comes from Seelen UI; sources are Microsoft Learn and our own measurements.

Legend as above, plus **[P]**: measured on 2026-12-04 with a throw-away probe in the session scratchpad (not in the repo):
PowerShell 5.1 with inline C#, per-monitor-DPI-aware, three topmost WinForms windows on the primary monitor (a white
1000×800 backdrop, a 520×380 framed test window with a grey (60) body, and a white destination window holding one
`DwmRegisterThumbnail` of the test window), GDI screen grabs (`CopyFromScreen`, `BitBlt` of the screen DC). Machine as
LB2 (Windows 11 build 26300, 2560×1440, **96 DPI**, light theme, `SPI_GETANIMATION.iMinAnimate = 1`,
`SPI_GETCLIENTAREAANIMATION = TRUE`). Shadow numbers are exact pixel reads. Animation numbers come from one row and one
column through the window, sampled about every 10.5 ms: they are coarse (±10 ms) and LB2b-2 measured them again at
280 Hz; the table below is the corrected one.

### Recommendation

1. **Shadows: no synthesis.** A DWM thumbnail whose `rcSource` reaches past the window rectangle **draws the window's own
   DWM shadow** [P]. `DWM_THUMBNAIL_PROPERTIES` has no shadow option [V], but `rcSource` may have negative coordinates
   and may extend past the window, and DWM then draws whatever the window's visual has there. The thumbnail with
   `rcSource` grown by 120 px matched the screen at **95.8 dB PSNR, max difference 1 level** over the whole grown
   rectangle (window, frame, rounded corners and shadow), active and inactive. Strips with no window pixels in them
   (pure shadow) and strips across the edge were **exact (max 0)**. So M2 only has to grow each thumbnail's `rcSource`
   (and `rcDestination` with it) by a shadow margin: **48 / 40 / 48 / 88 px** at 96 DPI (left, top, right, bottom), measured in LB2b-1. The top is 40, not 16: an active window's top shadow reaches 30 px, an inactive one 13 px. Z-order is already right, because each shadow is part of its own
   window's thumbnail.
2. **Animations: synthesise them on the thumbnails.** Thumbnails never show DWM's animation transforms (no fade or scale in any LB2b-2 run). They keep
   drawing a hidden, minimised or destroyed window **only for windows DWM animates** (framed windows and owned dialogs, LB2b-2). Every other window's thumbnail goes blank within 5 to 9 ms of a hide or a close. So
   the tracker drives each animated window's thumbnail itself: per compositor frame, `DwmUpdateThumbnailProperties`
   sets `rcDestination` (scale and translate) and `opacity`. It follows curves measured from the real screen, and it
   starts on the WinEvent that announces the change. A clock thread runs only while an animation runs.
3. **Nothing changes after the mirror.** DWM composes shadows and animated thumbnails into the mirror in z-order. The
   capture, the LB4 GPU path, the `BackdropSource` contract and the glass shader stay as they are.
4. **Fidelity targets** (acceptance tests below): shadow zones ≥ 50 dB and max ≤ 2 levels against a clean grab of the same
   compositor frame. Animation frames, after the glass's default blur (σ = 6 px at scale 1), ≥ 36 dB and max ≤ 12
   levels in every frame, median ≥ 42 dB. Without synthesis (the baseline) the test must fail.

### Findings

#### The Windows 11 window shadow

- **What it is** [P]: a black shadow (colour × alpha ≈ 0.05 of 255 against two backgrounds, 255 and 160), drawn by DWM
  around the visible frame, offset downward. Levels below white (255 − S) from the visible frame edge outward:

  | side | at 0 px | 4 | 8 | 12 | 16 | 24 | 32 | 40 | 48 | 64 | 76 | under 0.5 level from |
  |---|---|---|---|---|---|---|---|---|---|---|---|---|
  | left, right | 28 | 20 | 13 | 7 | 5 | 3 | 2 | 1 | 0 | 0 | 0 | 40 px |
  | top | 16 | 9 | 4 | 1 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 13 px |
  | bottom | 56 | 48 | 42 | 36 | 33 | 27 | 21 | 14 | 9 | 2 | 1 | 77 px |

  The peak is 22 % alpha under the bottom edge, 11 % at the sides and 6 % above. Measured from `GetWindowRect` (which
  includes the invisible resize borders), the shadow reaches 37 px left, 35 px right, 13 px above and 69 px below. LB2b-1 remeasured it on a white backdrop (outermost pixel darker than white): inactive 35 / 36 / 13 / 70 px, **active 38 / 38 / 30 / 72 px** (left, right, top, bottom).
  Diagonal from the bottom-right corner: 35, 26, 20, 16, 12, 10, 8, 6, 4, 3, 2, 1 levels every 3 px.
- **Active vs inactive: differ at the top** [LB2b-1]. The active top shadow is 30 px tall and twice as dark as the inactive one's 13 px. Left, right and bottom differ by 3 px at most. The first probe had reported them identical [P] (max difference 0 around the window, foreground confirmed with
  `GetForegroundWindow` in both states). The thumbnail follows either way: it
  is the window's live visual.
- **Rectangles.** `GetWindowRect` was 7 px wider than `DWMWA_EXTENDED_FRAME_BOUNDS` on the left, right and bottom, 0 at
  the top [P, as LB2]. The shadow is drawn in that invisible border too [P]. This is why LB2's "invisible resize border"
  zone was already exact (inf dB): its thumbnail `rcSource` covered the border, so the shadow there was in the mirror.
  Only the strip outside the window rectangle was missing (LB2's 41.4 dB, max 9).
- **Corners.** Top-level windows are rounded with an 8 px radius, and "window corners are not rounded when windows are
  snapped or maximized" [V: [Geometry](https://learn.microsoft.com/en-us/windows/apps/design/signature-experiences/geometry)].
  Apps with per-pixel alpha layering or window regions can never be rounded [V:
  [Apply rounded corners](https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/ui/apply-rounded-corners)].
  `DWMWA_WINDOW_CORNER_PREFERENCE` lets an app opt in or out [V: DWMWINDOWATTRIBUTE].
- **Which windows have a DWM shadow** [U, except where marked]: framed top-level windows (WS_CAPTION or WS_THICKFRAME)
  do [P]. Maximized windows lose it at once: in the maximize run the shadow vanished in the first frame, and in the
  restore-down run it came back only at the end [P, coarse]. Layered per-pixel-alpha windows and windows with regions
  are not given a system frame [V: rounded corners page], so they very likely get no DWM shadow. Windows 11 menus and
  flyouts often draw their shadow inside their own (layered) window, so it is content and a thumbnail already shows it [U].
  Windows' design guidance gives windows and dialogs "elevation 128" and says shadow intensity depends on the theme [V:
  [Layering and elevation](https://learn.microsoft.com/en-us/windows/apps/design/signature-experiences/layering)]. The
  design does not need this list: DWM draws in the thumbnail exactly what it draws on screen.
- **Thumbnails** [P] (destination 1:1, `fSourceClientAreaOnly = FALSE`):

  | `rcSource` (window coordinates) | result against the screen |
  |---|---|
  | window rectangle (0, 0, w, h) | exact (max 1) inside the rectangle, shadow in the invisible border included; nothing outside |
  | grown by 40 px | 93.5 dB, max 1 over the grown rectangle (the bottom shadow is cut at 40 px) |
  | grown by 120 px, active / inactive | **95.8 dB, max 1**, 0 pixels over 2 levels |
  | (0, h)–(w, h + 100): shadow only, no window pixel | **exact (max 0)**; nothing drawn outside the destination rectangle |
  | (−60, 150)–(60, 200): across the left edge | **exact (max 0)** |
  | `rcDestination` partly negative (off the destination window) | clipped by DWM, the visible part exact (max 0) |
  | `rcDestination` at half size | scaled as expected |

- **WGC window capture** (`CreateForWindow`) [U]: the captured frame is the window's own bounds, so a shadow outside them
  is not in it, and neither is DWM's animation transform. Not tested. It does not matter here: M2 needs no per-window
  capture.

#### DWM's window animations (measured in LB2b-2, 280 Hz, framed window, 10 runs)

Times are ms after the Win32 call. Half-way is the time the signal is half-way from its start to its end (mean ± sd over the runs). Open, hide and close fit within the design's bar (≤ 1 px, ≤ 0.02 opacity); the others are judged against 1.5 % of their travel, because their fit is 1.2 to 6.4 px rms.

| event | signal, from → to | delay | duration | `cubic-bezier` | rms | half-way |
|---|---|---|---|---|---|---|
| open | opacity 0 → 1 | 8.6 | 75.8 | (0.01, 0.11, 0.26, 0.33) | 0.011 | 42.7 ± 4.2 |
| open | scale 0.815 → 1 | 0 | 234.0 | (0.11, 0.72, 0.52, 0.97) | 0.2 px | 37.4 ± 4.0 |
| hide | opacity 1 → 0 | 5.4 | 143.0 | (0.00, 0.05, 1.00, 0.93) | 0.0027 | 77.7 ± 2.0 |
| hide | scale 1 → 0.950 | 8.0 | 84.3 | (0.00, 0.12, 1.00, 0.35) | 0.3 px | 72.3 ± 2.0 |
| close | opacity 1 → 0 | 6.5 | 142.0 | (0.00, 0.07, 1.00, 0.94) | 0.0060 | 74.1 ± 5.6 |
| close | scale 1 → 0.950 | 5.2 | 85.7 | (0.79, 0.46, 1.00, 0.58) | 0.3 px | 68.4 ± 5.3 |
| minimize | scale 1 → 0.056 (extrapolated) | 6.8 | 167.4 | (0.80, 0.00, 0.96, 0.68) | 2.2 px | 150.8 ± 0.5 |
| restore | scale 0.156 → 1 | 9.8 | 172.7 | (0.02, 0.00, 0.08, 1.00) | 1.2 px | 37.8 ± 1.8 |
| maximize | right edge 1120 → 2560 px (progress 0 → 1) | 13.7 | 276.5 | (0.80, 0.04, 0.00, 0.96) | 6.4 px | 129.9 ± 4.1 |
| restore-down | right edge 2560 → 1120 px (progress 0 → 1) | 15.5 | 277.6 | (0.80, 0.03, 0.00, 0.97) | 6.1 px | 129.9 ± 6.1 |

Other timings (framed, 10 runs):

- **Open:** the window is first visible 13.0 ± 1.7 ms after the call (opacity 0.07, scale 0.84). Opacity ≥ 0.98 at about 84 ms; scale reaches 90 % of its travel at 135 ± 4 ms.
- **Hide and close:** the window stays on screen from the call. The fade ends at about 148 ms; the scale ends at about 92 ms (hide) or about the same (close). The window is gone at about 148 ms.
- **Re-show:** full opacity and full size in the next frame (14.1 ± 4.1 ms). No frame between 5 % and 95 % opacity in any run.
- **Minimize:** no fade. Shrinks about the taskbar button and vanishes in one frame at 172.2 ms.
- **Restore:** starts at scale 0.16 and full opacity, 90 % of the way at 105 ms.
- **Maximize:** 10 % of the travel at 95.6 ± 3.9 ms, 90 % at 180.6 ± 4.1 ms. The edges follow one curve over about 280 ms. The steepest frame moves the right edge by about 207 px in one 3.6 ms frame at 130 ms. Nothing visible changes for the first 95 ms. Restore-down is the same curve backwards.
- **Maximize and restore-down** are an approximation: the client area's top edge follows a different curve (delay 91 ms, rms 3.8 px), because the title bar's picture changes under it. The animator should interpolate the window rectangle's four edges on the one curve.

**Scale anchor.** A window's scale is about a fixed point `P`, so its centre moves too. Measured per run as `P = c_window + translation / (1 − scale)`, at 96 DPI:

| event | `P` (px), mean ± sd over 10 runs | meaning |
|---|---|---|
| open | **(−63.8 ± 0.10, −32.0 ± 0.13) from the centre of `GetWindowRect`** | start scale 0.815 to 0.866 |
| hide, close | **(−62.7 ± 0.13, −30.6 ± 0.06) from the centre of `GetWindowRect`** | end scale 0.950 |
| minimize, restore | absolute **(1390.2, 1391.5)** | the window's taskbar button (Explorer taskbar visible) |

The offset from the centre was the same at three other placements and sizes (within 0.6 px): it does not depend on position or size. Measured at 96 DPI only.

**Window kinds.** Only framed windows and owned dialogs animate. What DWM did on screen (`drawn` = its thumbnail still drawn when the recording ended; `blank` = when the thumbnail went blank):

| kind | open | hide | minimize | restore | maximize | restore-down | close |
|---|---|---|---|---|---|---|---|
| **framed** (`WS_OVERLAPPEDWINDOW`) | fade + scale | fade + scale, `drawn` | scale, `drawn` | scale, `drawn` | morph | morph | fade + scale, `blank` 174 ms |
| **dialog** (owned, `WS_CAPTION`) | fade + scale | fade + scale, `drawn` | scale, `drawn` | scale, `drawn` | morph | morph | fade + scale, `blank` 170 ms |
| popup (`WS_POPUP`), with or without `CS_DROPSHADOW` | none | none, `blank` 5 to 9 ms | none | none | none | none | none, `blank` 7 ms |
| tool (`WS_EX_TOOLWINDOW`) | none | none, `blank` 7 ms | none | none | none | none | none, `blank` 7 ms |
| layered (`LWA_ALPHA` 255) | none | none, `blank` 9 ms | none | none | none | none | none, `blank` 9 ms |
| `DWMWA_TRANSITIONS_FORCEDISABLED` | none | none, `blank` 7 ms | none | none | none | none | none, `blank` 6 ms |

"none" means the window appears, vanishes or jumps to its new rectangle in one frame. A re-show never animates (the window is there in one frame, in every kind). Not measured: other frame styles, windows that start cloaked (Chromium), the virtual-desktop slide, Win+D, Task View and snap.

**Thumbnail lifetimes.** The thumbnail never fades or scales. It appears in the same compositor frame as a new window (12.6 ± 1.1 ms, against the window's 13.0 ± 1.7 ms):

| window | after a hide | after a minimise | after a close |
|---|---|---|---|
| framed, dialog (animated) | keeps drawing the last content while hidden (still drawn at 2.5 s) | keeps drawing (1.5 s) | blank at 173.9 ± 5.4 ms (n = 10), about 26 ms after the fade ends |
| every other kind | blank within 5 to 9 ms | keeps drawing | blank within 6 to 9 ms |

- The shapes fit Windows' published motion rules: "Fast Out, Slow In" `cubic-bezier(0, 0, 0, 1)` for entering and
  "Slow Out, Fast In" `cubic-bezier(1, 0, 1, 1)` for exiting; control durations 83, 167 and 250 ms [V:
  [Timing and easing](https://learn.microsoft.com/en-us/windows/apps/design/motion/timing-and-easing)]. DWM's window
  animations themselves are not documented [U]; LB2b-2 measured their curves (above).
- **Only framed windows and owned dialogs animate** (LB2b-2 matrix below). A re-shown window does not [P, LB2b-2]. An app can turn DWM transitions off for its window
  with `DWMWA_TRANSITIONS_FORCEDISABLED`, which is **set-only** [V: DWMWINDOWATTRIBUTE], so we cannot read it (risk 3).
- **Settings.** `SPI_GETANIMATION` returns `ANIMATIONINFO.iMinAnimate`: "nonzero, minimize and restore animation is
  enabled" [V: [ANIMATIONINFO](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-animationinfo)].
  `SPI_GETCLIENTAREAANIMATION` tells "whether animations are enabled or disabled" [V:
  [SystemParametersInfo](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-systemparametersinfow)].
  `UISettings.AnimationsEnabled` is the WinRT view [V]. Which DWM animations each setting turns off (open/close
  probably follow `iMinAnimate`, the "Animate windows when minimizing and maximizing" option) is [U], not measured yet (the settings matrix is open).
  Both read 1 on the test machine, and every LB2b-2 run had both on.

#### Events that announce each change

| change | WinEvent (all already hooked by `windows_set.rs`) | how the tracker recognises it |
|---|---|---|
| open | `EVENT_OBJECT_SHOW`, or `EVENT_OBJECT_UNCLOAKED` (apps that start cloaked) | a window never seen shown before (tracker keeps a "seen" set, cleared on `EVENT_OBJECT_DESTROY`) |
| hide, close | `EVENT_OBJECT_HIDE`, `EVENT_OBJECT_DESTROY` | a window in the set. App cloaks (`DWM_CLOAKED_APP`) count; **shell cloaks (`DWM_CLOAKED_SHELL`, virtual desktop switch) do not** (other animation, out of scope) |
| minimize, restore | `EVENT_SYSTEM_MINIMIZESTART`, `EVENT_SYSTEM_MINIMIZEEND` | direct |
| maximize, restore-down | `EVENT_OBJECT_LOCATIONCHANGE` | `IsZoomed` differs from the value stored at the last event |
| snap | `EVENT_OBJECT_LOCATIONCHANGE`, often after `EVENT_SYSTEM_MOVESIZEEND` | size change outside a move/size loop, not a zoom change, made by a thread of `explorer.exe` (`idEventThread`). App-driven `SetWindowPos` is not animated [U; LB2b-4 could not measure snap without the keyboard] |
| z-order | `EVENT_OBJECT_REORDER` on the desktop window, `OBJID_CLIENT` (LB2 finding) | unchanged |

**Destroy (LB2b-2, read from the code, not run).** `on_win_event` filters with `is_top_level` (`GetAncestor`), which fails for a window that is already destroyed when an out-of-context callback runs. So a `Destroy` of a window in the set must be taken without that test. Measured delays from the call to the hook: hide 0.6 ms, destroy 1.5 ms.

In LB2 a tooltip-style window shown below the mirror reached the mirror in 0 compositor frames: show event, rebuild and
registration all happened before the next composition [M]. LB2b-2 corrected this: the thumbnail of a new window appears in the same compositor frame as the window (12.6 ± 1.1 ms against 13.0 ± 1.7 ms), not 15 ms before it. A thumbnail is not drawn until the first `DwmUpdateThumbnailProperties` [V:
[DwmUpdateThumbnailProperties](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/nf-dwmapi-dwmupdatethumbnailproperties)],
so "register, then set opacity 0" never flashes.

#### Alternatives considered

- **Synthetic shadow from a measured model** (analytic shadow pass in the shader, or a 9-slice shadow atlas window
  thumbnailed into the mirror between the window thumbnails). Both were the plan before the probe; the thumbnail with a
  grown `rcSource` gives DWM's own shadow, exact, for free. The analytic shader pass would also need the window list
  synchronised with each mirror frame (a one-frame mismatch during a drag gives a dark or light seam at the window edge).
  Kept only as the fallback of risk 1.
- **Several mirror windows or child windows to interleave our own shadow visuals with thumbnails**: the thumbnail
  destination "must be a top-level window" (E_INVALIDARG otherwise) [V:
  [DwmRegisterThumbnail](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/nf-dwmapi-dwmregisterthumbnail)],
  and each extra top-level mirror is one more capture session. Not needed.
- **Option B during animations** (DWM glass while a window animates behind the bar): the look switches (no lens, DWM's
  fixed blur instead of ours) for about 200 ms at every open or close behind the bar. Rejected.
- **Per-window WGC capture**: no shadow and no animation transform in a window capture [U], plus the session costs of
  candidate 1. Rejected.
- **Hybrid with the host backdrop** (blend LB1's backdrop where shadows or animations are): LB1 measured it as a σ ≈ 30
  blur at about 31 Hz that needs a 215 frames/s poke, fades in over 0.4 to 1.9 s, and is black when cloaked. It cannot
  give sharp pixels and breaks the idle rule. Rejected.
- **A "ghost" window of ours for closing windows** (copy the last mirror pixels into a hidden window and thumbnail it):
  not needed, because the closing window's own thumbnail lives as long as DWM's close animation [P].

### Design

All of it lives in the thumbnail tracker (the WinEvent thread of `windows_set.rs` / `mirror_thumbs.rs`), plus one clock
thread. (Since 2026-12-05 the tracker thread has no hooks of its own: the process's one hook thread,
`dbb_win::backdrop::win_event_hub`, posts the top-level window events to every active tracker thread. The tracker, its
event handling and its timing, `t0` = the hub callback's QPC, are as described here.)

**Shadow margin.** Each thumbnail's source becomes the window rectangle grown by a margin `m = (l, t, r, b)`; the
destination becomes the same rectangle in mirror coordinates. DWM clips the destination to the mirror [P], so the layout
no longer clips by hand. That keeps source and destination the same size, which matters once they are scaled.

```rust
/// Shadow reach beyond GetWindowRect at 96 DPI, with headroom over the measured active reach 38/30/38/72 px (LB2b-1).
pub const SHADOW_MARGIN_96: Margin = Margin { left: 48, top: 40, right: 48, bottom: 88 };
pub fn shadow_margin(dpi: u32) -> Margin;            // scaled by dpi / 96 (GetDpiForWindow of the source)
pub fn layout_thumbnail(window: Rect, margin: Margin, region: Region, xf: Transform)
    -> Option<(Rect /* rcSource, window coords, may be negative */, Rect /* rcDestination, mirror coords */)>;
// Transform { scale: f32, centre: (f32, f32) /* screen */, offset: (f32, f32) } ; None when the grown,
// transformed rectangle misses the region. Destination = round(centre + scale * (r - centre) + offset) - region origin.
```

- `behind()` intersects the **grown** rectangle with the region. A window whose shadow alone reaches the region joins
  the set; its content updates then also make the mirror produce frames (the LB2 cadence finding). The occlusion cull
  is unchanged.
- No per-window shadow classification: where a window has no shadow (maximized, layered), DWM draws nothing in the
  margin.
- The margin at other DPIs (125 %, 150 %, 200 %) is [U]. LB2b-1 ran at 96 DPI only (both monitors). `shadow_margin(dpi)` scales it and is unit-tested at 96, 106, 120, 144 and 192 DPI; it is not measured there.

**Animator** (`anim.rs`, pure, unit-tested). An animation is
`{ hwnd, kind, t0: qpc, from: Rect, to: Rect, curve: &'static CurveSet }`. `props_at(t) -> (Transform, opacity: u8)`.
Curves are data (a table filled from LB2b-2): per kind a delay, a duration and one cubic Bézier per property
(opacity, scale, translation).

| kind | start | thumbnail during the animation | end |
|---|---|---|---|
| Open | first show / uncloak | registered at the step for `t0` (opacity and scale of the first frame) in the same call as `DwmRegisterThumbnail` | plain layout |
| Close | hide, destroy, app cloak | kept registered **in its old z slot** though the window is no longer visible; opacity and scale per the curve | unregister. Framed windows and dialogs only: their thumbnail goes blank about 26 ms after the fade ends (173.9 ms after the call). Every other window is gone within 9 ms, so there is no animation to keep |
| Minimize | `MINIMIZESTART` | kept registered (it still draws [P]); from the last restored rectangle toward the minimize target | unregister (iconic windows stay filtered) |
| Restore | `MINIMIZEEND` | from the target to the window rectangle | plain layout |
| Maximize, restore-down | zoom state changed | full new content scaled into a rectangle interpolated from the old to the new rectangle. During restore-down the margin is 0 until the end (DWM shows the shadow only at the end [P]) | plain layout |
| Snap | heuristic above | as maximize | plain layout |

- **Z slots of exiting windows.** `behind()` drops windows that are hidden, destroyed or minimised. Each rebuild puts every
  window with a running exit animation back directly above the window that was below it in the previous list (at the
  bottom if that one is gone too). `ThumbSet::apply` then keeps it registered, and its common-bottom diff still works.
  `apply` and `move_window` ask the animator for the transform of every window they lay out.
- **Start time.** `t0` = QPC when the event reaches the hook thread; the clock starts there, not at the call. The curves are timed from the call, so the animator adds the event's measured call-to-hook delay (`call_to_hook_ms`: 0.6 to 2.8 ms; 5.5 ± 2.4 ms for the first `LocationChange` of a maximise). The per-kind delay in the table is DWM's start after the call, not an offset to subtract. When an event
  arrives late (a busy hook thread), the animation starts part-way through instead of from the beginning.
- **Minimize target.** It is what DWM uses: the shell's answer to `HSHELL_GETMINRECT` [V: the message exists, see
  [RegisterShellHookWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registershellhookwindow)].
  With Explorer's taskbar, that is the window's taskbar button, which we cannot read cheaply. With the product's taskbar
  hidden it is [U]. If the product's dock becomes a shell hook window and answers `HSHELL_GETMINRECT`, the target is
  known exactly and DWM's real animation goes to the dock too (open question 1). Until then: the window's taskbar
  button if a cheap source exists, else the bottom centre of the monitor. Behind the top bar the target hardly matters:
  a window under the bar moves down and out of the bar's region early in the animation (the probe's window had dropped
  125 px by +100 ms) [P, extrapolated].
- **Settings.** Read `SPI_GETANIMATION` and `SPI_GETCLIENTAREAANIMATION` at start and again on `WM_SETTINGCHANGE` with
  `SPI_SETANIMATION` / `SPI_SETCLIENTAREAANIMATION` (event-driven: a top-level window of ours receives the broadcast
  and the UI thread posts it to the tracker). Each kind
  is switched off with the setting that switches DWM's animation off, per the LB2b-2 matrix.
- **Clock** (`anim_clock.rs`). A thread parked on an event while no animation runs (0 wake-ups idle). While at least one
  runs, it waits on `DCompositionWaitForCompositorClock` [V:
  [DCompositionWaitForCompositorClock](https://learn.microsoft.com/en-us/windows/win32/api/dcomp/nf-dcomp-dcompositionwaitforcompositorclock),
  build 22000+; returns at once with `STATUS_GRAPHICS_PRESENT_OCCLUDED` when the display is off, which then ends all
  animations] and posts `CMD_TICK` to the tracker thread. Ticks are thinned to the glass's 60 fps cap (owner decision):
  the bar never shows more, and each tick costs DWM a mirror frame. The tracker computes props for the next frame time
  and calls `DwmUpdateThumbnailProperties` for each animated thumbnail. It parks the clock when the last animation ends.
- **Fullscreen apps**: the bar is in option B (owner decision), so the mirror and the animator are off.

**Costs** (estimates [U], measured by the packages): CPU per animation = the existing rebuild (1.1 ms in a debug build,
LB2) plus about 13 ticks (open, 60 Hz) or 9 (close) of a few `DwmUpdateThumbnailProperties` calls: under 1 ms. Idle: 0
(clock parked, no extra thumbnails change). GPU: DWM draws the same thumbnails with a slightly larger rectangle; during
an animation the mirror produces frames, but the screen changes anyway. Memory: none.

**Fidelity estimate** [U]: shadows exact (LB2b-1: max 0 levels in every zone, 96 DPI). Animations: when the fitted curves are within 1 px
and 0.02 opacity and start in the right compositor frame, the remaining error is one frame of timing. At 280 Hz that
is ≤ 8 levels on a fade over a 195-level contrast, and less after the blur. Hence the targets: blurred max ≤ 12, median
≥ 42 dB. The largest known gaps are the maximize morph (DWM may scale the old picture while we scale the new content),
windows with transitions disabled (risk 3), and per-app start delays (Chromium, apps that start cloaked).

### Known limitations (after LB2b-1 and LB2b-2, measured on build 26300, 96 DPI)

- **Acrylic is a gap.** A window's acrylic is composed at screen time over what is behind it. Its thumbnail carries only the window's surface. Measured with windows of ours: title bar 9.2 dB (max 176), whole window 8.8 dB. The mirror shows a dark grey where the screen shows a light blurred one. A window that uses acrylic leaves an error under the bar the size of its overlap. The product can skip such a window or accept it. `DWMWA_SYSTEMBACKDROP_TYPE` is set-only, so the cheap sign is the thumbnail's mean colour against the screen. Other programs' acrylic windows were not measured.
- **Mica and Mica Alt are exact.** Title bar and interior both match the screen (80.5 dB, max 1 on the title bar, the same as no material; inf dB on the interior). DWM puts Mica in the window's own visual, so the thumbnail carries it. An earlier note called Mica a gap; that was wrong.
- **The Windows taskbar is a gap.** It is composed over a blurred backdrop. Its thumbnail is a flat grey, and DWM applies no backdrop to a thumbnail. The dock reads 33.3 dB (max 36 to 37) on a desktop with the taskbar showing, and the gate of 40 dB is not met there. Not fixable with thumbnails. Where the Windows taskbar is hidden and the dock is ours, the gap goes away. Owner decision: accept it, or hide the taskbar for dock runs.
- **Layered alpha and placeholders are not announced.** A layered window's alpha change, and a window that starts painting after a "no preview" placeholder, raise no WinEvent. The product must re-read the alpha of the few layered windows over the region on its own events.
- **Animations are only for framed windows and owned dialogs.** Popups, tool windows, layered windows and windows with transitions disabled do not animate. Their thumbnail vanishes within 5 to 9 ms, which matches the screen.
- **Maximize and restore-down** fit at 6.4 and 6.1 px rms. They are judged at 1.5 % of travel, not at 1 px, and remain approximations.
- **Start jitter.** The start of an animation varies by about ±4 ms (one to two frames) from run to run. The animator cannot know it. It sets the floor of the animation fidelity error.
- **Not measured:** snap; the settings matrix ("Animation effects" and "Animate windows when minimizing and maximizing" off); minimise with the Windows taskbar hidden; DPI other than 96; the dock bar's animations; the second monitor; a release build; the shadow during an animation; apps that start cloaked (Chromium).

### Acceptance tests (automated, in the harness)

- **Shadow** (`--test shadow`, extended): the LB2 zones (clear, shadow strip, invisible border, visible window), now also
  the corner, in three placements:
  - `left-edge`: the LB2 placement.
  - `below-topbar`: a window just below the top bar whose top shadow (13 px) reaches into the region.
  - `above-dock`: a window above the dock whose bottom shadow (up to 56 levels) falls into the dock region.

  Each placement runs active and inactive, with the frame paired with the clean grab by compositor frame as in LB2.
  **Pass:** every zone ≥ 50 dB and max ≤ 2 levels; the visible window still ≥ 80 dB, max ≤ 1. **Negative control:**
  `LB_SHADOW=0` (the LB2 layout) must fail `above-dock` with max ≥ 30.
- **Animations** (`--test anim --event open|close|hide|minimize|restore|maximize|restore-down|snap`, 10 repetitions
  each): the glass is cloaked for the test (the source does not need it on screen), so the monitor watcher sees the
  clean screen in the region. The stage window does the change behind the region. For each watcher frame from 50 ms
  before to 400 ms after the event, the mirror frame of the same compositor frame is taken (LB2's frame ring, full region
  crops). Both are compared raw and after a Gaussian blur of σ = 6 px × scale.
  - **Pass:** every frame blurred max ≤ 12 levels and ≥ 36 dB, median blurred ≥ 42 dB, and no "pop": the mirror's centre
    opacity is never more than 0.15 above the screen's.
  - **Negative control:** `LB_ANIM=0` must fail.
  - Reported: raw PSNR, the worst frame (BMPs of both), the start offset in frames.
- **Idle and cost** (A4, extended): no animation → 0 clock wake-ups, 0 mirror frames, app threads unchanged from LB2.
  20 open/close cycles → CPU of the tracker and clock threads per animation reported (target ≤ 1 ms, debug build).
  After the cycles, the registered thumbnail count is back to its starting value (no leak).
- All LB2 gates (cadence, content, fidelity, order, popups, desktop, purity) and A1 still pass with LB2b on.

### Work packages (spike, `spikes/live-backdrop`)

Start after LB4 has landed. LB4's working tree (2026-12-04) also edits files LB2b needs: `mirror_thumbs.rs` (it adds
`CMD_PAUSE` / `CMD_RESUME` for the option B switch), `stage.rs`, `cli.rs` and `selftest/mod.rs`. If the two overlap in
time, agree on those files first. LB2b keeps the pause semantics: a pause also cancels every running animation and
parks the clock. Build rules of `AGENTS.md` apply.

- **LB2b-1 Shadows through grown thumbnails.** **Done** (commit f7c11af). Results in the README's "LB2b-1 results". Shadow acceptance passes for both bars and the negative control fails; the fidelity rule and the margin measurement are in the same results. Files: `shadow_margin.rs` and `window_detail.rs` (the margin and the window facts), not `mirror_thumbs.rs`.
  - Files: `src/mirror_thumbs.rs` (`Margin`, `shadow_margin`, the new `layout_thumbnail` without hand clipping, unit
    tests for negative sources and a destination off the mirror), `src/windows_set.rs` (`behind()` intersects the grown
    rectangle; `LB_SHADOW=0` keeps the old layout), `src/selftest/shadow.rs` (placements, corner zone, active/inactive
    through `SetForegroundWindow` with `AttachThreadInput` as the probe did, thresholds), `src/stage.rs` (place a framed
    stage at a given rectangle and activate it).
  - Also: measure the margin at every display scale the machine can set without a sign-out (or report it as not run),
    with the probe's method (white backdrop window, grow `rcSource` by 2× the margin, find the outermost darker pixel).
  - Done when: the shadow acceptance passes, the negative control fails, the LB2 gates still pass, and `cargo test` and
    `clippy` are clean.
- **LB2b-2 Measure DWM's animations** (no synthesis yet). **Done** (commit 71bd05d), with exceptions: snap and the settings matrix are not measured, and minimise, restore, maximise and restore-down fit at 1.2 to 6.4 px rms, judged at 1.5 % of travel instead of 1 px. Results in the README's "LB2b-2 results"; the curves are in `src/anim_curves.rs`.
  - Files: `src/watch.rs` (log one row and one column through a point per frame), `src/stage.rs` (on its own thread:
    open a new framed window, hide, re-show, close, minimize, restore, maximize, restore-down, snap by `SendInput`
    Win+Left; window kinds: overlapped framed, owned dialog, `WS_POPUP` with `CS_DROPSHADOW`, `WS_EX_TOOLWINDOW`,
    `WS_EX_LAYERED`, and one with `DWMWA_TRANSITIONS_FORCEDISABLED`), `src/selftest/anim_measure.rs` (`--test anim-measure`,
    glass cloaked, white backdrop stage, 20 repetitions per event and kind).
  - Output: `out/anim-<event>-<kind>.csv` (time since the event reached the hook, left, right, top, bottom, centre
    opacity, and the same for the mirror's thumbnail from the source's probe log) and `out/anim-curves.txt` (per kind:
    delay, duration, start and end scale, translation, a cubic Bézier per property fitted by least squares, RMS
    residual).
  - Also: the minimize end point with Explorer's taskbar visible and with it hidden; and the settings matrix (owner
    toggles "Animation effects" and "Animate windows when minimizing and maximizing" by hand; the test prints the SPI
    values).
  - Done when: curves fit with RMS ≤ 1 px and ≤ 0.02 opacity, the 280 Hz runs confirm or correct every [P] row of the
    animation table, the matrix says which kind animates which event under which setting, and the curve table is copied
    into this section.
- **LB2b-3 Animator: open, hide, close.** **Built; acceptance passes** on the secondary monitor with the dock and the 60 fps cap (framed and dialog: every frame ≤ 9.4 levels, ≥ 42.8 dB after the blur; negative control fails). Open at 280 Hz uncapped with the top bar on the primary monitor (16 to 24 levels) was not re-run; the owner decides on the bar for an open. Results and open items: README "LB2b-3 results".
  - Files: `src/anim.rs` (curves as data from LB2b-2, `props_at`, Bézier evaluation, unit tests),
    `src/anim_clock.rs`, `src/mirror_thumbs.rs` (tracker: start and end animations, exiting windows keep their z slot,
    the "seen" set, settings read and `WM_SETTINGCHANGE`), `src/selftest/anim.rs` (`--test anim`).
  - Done when: the animation acceptance passes for open, hide and close; the idle and cost checks pass; the negative
    control fails.
- **LB2b-4 Animator: minimize, restore, maximize, restore-down, snap.** **Built; acceptance fails** (secondary monitor, dock, 60 fps cap: minimise and restore 51.6 and 50.6 dB median but 45 % of their frames over 12 levels; maximise and restore-down 38.4 and 37.4 dB; negative control fails). Snap was not built (keyboard). Results, causes and what was not tried: README "LB2b-4 results".
  - Files: as LB2b-3, plus the minimize target and the zoom and snap detection.
  - Done when: the animation acceptance passes for each event. Minimize runs with the top bar and with the dock (the
    dock is where the target matters). Snap can be reported "best effort" if the explorer-thread heuristic proves
    unreliable (owner decides, open question 2).
- **LB2b-5 Regression and soak.** All LB2 gates and A1 to A6 with LB2b on; 50 random open, close, minimize and maximize
  cycles behind the bar with no thumbnail leak; animation effects off → no synthesis and frames still match the screen.
  Done when all pass and the README has an "LB2b results" section.

### Risks

1. **The grown-`rcSource` shadow is undocumented** behaviour, measured on build 26300 only [P]. Mitigation: LB2b-1's
   shadow test is re-run by hand on each new Windows build. If a build drops it, the fallback is an analytic shadow pass in the shader
   from the measured profile above, which needs the window list synchronised with each frame.
2. **Thumbnails of hidden, minimized and destroyed windows** keep drawing [P] only for windows DWM animates (framed windows and dialogs, LB2b-2). Undocumented too, and the close and
   minimize animations depend on it. If a build stops it, those animations fall back to a ghost copy of the previous
   mirror frame drawn in the shader.
3. **Windows that do not animate** (transitions disabled by the app, set-only attribute [V]; re-shown windows [P]; some
   tool or popup windows [U]) get a synthetic animation they should not have. The worst case is a hidden window fading
   for about 150 ms behind the bar while the screen shows it gone. LB2b-2's matrix narrows it; the rest is accepted or
   not by the owner (open question 3).
4. **Curves differ by build, theme, refresh rate or app type** [U]. The curves are data; LB2b-2 is re-run when a build
   changes them.
5. **Snap and maximize morphs** are approximations (we scale the new content; DWM's exact picture during the morph is
   [U]).

### Open questions for the owner

1. **Minimize target.** When the product hides the Windows taskbar, should minimized windows fly into our dock? That needs
   the dock to answer `HSHELL_GETMINRECT` as a shell hook window, and it changes DWM's real animation too, so it is a
   product feature. The synthesis copies whatever DWM does, but it must know the target.
2. **Scope for v1.** Recommended: open, hide/close, minimize, restore, maximize and restore-down required; snap best
   effort; virtual-desktop slide, Win+D and Task View not synthesised (the mirror just switches).
3. **Windows whose app disabled DWM transitions** cannot be detected. Accept a short synthetic fade on them (rare)?
   Recommended: yes.

## M2 L re-run (2026-12-05)

The spike's gates re-run against the library code (`dbb_win::backdrop`, `dbb-glass`) at commit 00992a1 (M2 R0 merged), debug build, idle priority,
`--source mirror-thumbs`, one run per gate, no product code changed (the spike built as it was). The owner was asleep and the owner's dbb was quit
for the runs (restarted afterwards). **Setup differs from the WP-L3 run (2026-12-04): there is only one monitor now (2560×1440, 280 Hz), so every run used
`--monitor primary` (dock, and the top bar where the gate needs it), the shipped 60 fps cap where the test sets it.** The earlier run was on the
secondary monitor at 240 Hz with a game on the primary. A1 `WDA_NONE` at start, running and exit in every run. "Spike" is the number in
`spikes/live-backdrop/README.md` ("Re-running the gates after WP-L3" and the LB sections).

| gate | threshold | M2 L result | | spike / WP-L3 |
|---|---|---|---|---|
| `cadence` (LB2 gate 0) | mirror frames and changes ≥ 90 % of the compositor's | 1398 of 1399 frames, 1397 of 1398 changes, interval median = p95 = max 3.57 ms | pass | 1399/1398, 1397/1397 (240 Hz) |
| `drag` (A3, GPU path, Mailbox) | p95 ≤ 2 frames, max ≤ 3, all steps reach B | 360/360, p50 / p95 / max **1 / 1 / 1** frames (3.6 ms); 0 lost by the glass | pass | 1 / 1 / 2 frames, 360/360 |
| `drag --source snapshot --expect fail` | must fail | 0 of 360 reach B, exit 0 | pass | same |
| `order` | p95 ≤ 2, max ≤ 3 frames | 30/30, p50 0 / p95 1 / max 1 | pass | 0 / 1 / 1 |
| `fidelity --bar dock` | ≥ 40 dB, ≤ 8 levels | 33.4 dB, max 37; rows 0..48 inf dB; `GPU chain` passes | **fail (known)** | 33.3 dB (translucent taskbar, LB2b-1) |
| `fidelity --bar topbar` | same | inf dB, max 0; `GPU chain` passes | pass | not run on the library (needed the primary monitor) |
| `content` | std > 2, probe B within 8 levels | std 41.84, probe B equal | pass | pass |
| `purity` (30 s) | 0 frames over baseline; magenta at B ≥ 80 % | 0 of 1686 frames; magenta at B in 8514 of 8529 watcher frames | pass | 0 of 581 (10 s run) |
| `cap` (`--thumb-only ours`) | ≤ cap +2 %, ≥ 85 % of cap, newest wins, idle 0 | 58.0 presents/s, intervals 17.01 / 17.22 / 17.54 / 18.30 ms; idle 0 presents, 0 wake-ups; 0.37 ms CPU per draw | pass | 55.8/s |
| `desktop` (Progman) | std > 2 | std 47.43 | pass | std 47.65 |
| `visibility` (trail) | no frame differs | 0 of 472 watcher frames | pass | 0 of 1096 (LB1) |
| `clicks` (`SendInput`) | clicks reach the stage | 5 of 5 at each of the 3 points | pass | pass (LB1) |
| `popups` | within 3 frames | menu 5/5 worst 2, tooltip above 5/5 worst 2, tooltip below 5/5 worst 0 | pass | pass |
| `idle` (A4, `--thumb-only ours`) | app threads ≤ 5 ms and 0 glass frames, still phase | still: app threads 0.18 ms, 0 glass frames; mouse moving: 0 glass frames; video stand-in: 0 glass frames | pass | pass (LB2) |
| `fullscreen` | 0 mirror frames and 0 presents while fullscreen, back live | 10 of 10 cycles: stopped 16.6 to 19.6 ms after show, first live frame 51 to 64 ms after leave | pass | 4 and 5 cycles pass (LB4) |
| `shadow --bar dock` | zone PSNR / max-level bars | all zones pass; reach L 35/48 T 13/40 R 36/48 B 70/88 (inactive), 38/48 30/40 38/48 72/88 (active) | pass | pass |
| `shadow --bar topbar` | same | all zones pass, same reach | pass | pass |
| `shadow --shadows off --expect fail` | must fail | fails as it must: shadow strips 38.2 / 32.0 / 29.5 / 25.4 dB, exit 0 | pass | 29.1 dB (LB2b-1) |
| `mica --bar topbar` | control ≥ 50 dB; Mica matches | control 80.5 dB; Mica and Mica Alt 80.5 dB (mirror = screen); acrylic 9.2 dB (101 vs 166 grey), the known gap | pass (as measured) | same numbers (80.5 / 9.2 dB) |
| `anim open,hide,close` (60 fps cap) | every frame ≥ 36 dB, ≤ 12 levels (blurred), median ≥ 42 dB | **framed open / hide / close: 33.1 / 22.5 / 23.0 levels, min 31.6 / 35.5 / 35.2 dB**; dialog 23.6 / 22.2 / 23.2 levels, min 34.6 / 35.9 / 35.4 dB; pop-in 0.12 / 0 / 0; popup and tool exact (0 and 1 level); tracker plays one animation per event; idle 0 wake-ups; 20 cycles: thumbnails 1 before and 1 after, clock parked | **fail** | 7.6 / 9.7 / 9.3 levels, min 42.3 / 42.8 / 40.2 dB (secondary, 240 Hz) |
| `anim --anim off --expect fail` | must fail | worst 175 levels, 12.5 dB, pop-in 1.00, exit 0 | pass | 174.6 levels, 12.9 dB |
| LB2b-4 kinds (`minimize,restore,maximize,restore-down`, framed, dialog) | as above | fails on every row, worst 175 / 175 / 255 / 175 levels (framed), medians 43.1 / 54.1 / 38.4 / 37.4 dB, dialog restore-down 5.8 dB | **fail (known: gate not met, approved by eye 2026-12-04)** | 175 / 175 / 255 / 175 levels, 51.6 / 50.6 / 38.4 / 37.4 dB |

**The `anim` open, hide and close failure is the only new result.** The pass/fail logic of the test is unchanged, and the animation is played (10 of 10 runs
started, no pop-in beyond 0.12), but the mirror is 2 to 4 times further from the screen than in the WP-L3 run (worst blurred 22 to 33 levels against 7.6 to 10.4). The setup
changed in two ways at once: the monitor (280 Hz, frame 3.57 ms, instead of 240 Hz, frame 4.17 ms, under the same 60 fps cap) and the desktop (the primary monitor with the taskbar and
the owner's windows, instead of an empty secondary monitor). Settled below.

### Anim gate failure at 280 Hz: not the lift, not the refresh rate (2026-12-05)

Run on the primary monitor (the only one connected), debug build, `--source mirror-thumbs --bar dock --test anim --anim-events open,hide,close --anim-kinds framed`,
60 fps cap, the owner's dbb quit for the runs and restarted after (Task Scheduler), nothing else running. Worst blurred levels over 10 runs, **open / hide / close**
(bar 12). The pre-lift spike (812bd38, a scratch worktree with its own target, removed after) took a temporary `LB_LEAD` environment override of the lead so the lead could
be swept; the override was not kept.

| run | open | hide | close |
|---|---|---|---|
| library, M2 L re-run (above), 280 Hz, lead 1.5 | 33.1 | 22.5 | 23.0 |
| **pre-lift spike 812bd38, 280 Hz, lead 1.5 (as shipped then)** | 52.7 | 24.5 | 24.3 (dialog 23.3 / 21.0 / 21.1) |
| same, normal priority instead of idle | 50.1 | 23.2 | 22.6 |
| same, `--bar topbar` | 44.6 | 20.3 | 19.5 |
| same, uncapped (`--fps-cap 0`) | 36.5 | 30.5 | 30.8 |
| same, lead 1.0 / 0.5 | 24.1 / 12.4 | 23.0 / 22.0 | 23.7 / 21.6 |
| **same, lead -1.0** | **7.9** | **9.1** | **7.9** |
| same, lead -2.5 | 7.9 | 5.0 | 7.7 (but almost every frame is a frame *behind*) |
| **display switched to 240 Hz** (`ChangeDisplaySettingsEx`, temporary), lead 1.5 | 55.0 | 34.3 | 36.2 |
| **240 Hz, lead -1.0** | **8.3** | **6.7** | **5.0** |

* **Not a regression from the lift.** The pre-lift spike fails the same way as the library on this desktop (52.7 / 24.5 / 24.3 against 33.1 / 22.5 / 23.0; the open number
  is the noisier one, 33 to 55 between runs). The lift changed nothing in the animator's timing.
* **Not the refresh rate, so not "frames against milliseconds".** The same desktop at 240 Hz, the rate the constants were fitted at, fails as badly (55.0 / 34.3 / 36.2) and
  passes with the same lead of -1.0 frame (8.3 / 6.7 / 5.0) that passes at 280 Hz. The best lead is about the same number of frames at both rates (4.17 against 3.57 ms per frame cannot hide a
  shift of 2.5 frames), so converting the lead to milliseconds changes nothing here. It was not done.
* **Not the priority class, the cap, or the taskbar behind the dock.** Normal priority, uncapped and the top bar (no taskbar in the region) fail alike.
* **The mirror is ahead of the screen** (paired offsets +1 on 127 of 131 open frames, 80 of 98 hide frames; the `pop` mean is negative for a hide: the mirror is less opaque than the screen at all times).
  The lead that balances the offsets on this desktop is about **-1 frame for an open and between -1 and -2 for a hide and a close** (open -1.0: 46 / 77 / 7 frames at -1 / 0 / +1; hide -1.0: 0 / 56 / 48), plus or minus the
  per-kind trims; the code has **+1.5** (+1.5 +0 open, +1.4 hide, +1.25 close). About 2.5 frames, about 10 ms, of difference, and the same at 240 and 280 Hz.
* **So the calibration depends on something else in the setup.** The fits at +1.5 (240 Hz, cap, secondary monitor, a game on the primary monitor) and +2.25 (280 Hz uncapped, top bar on the primary) were
  made in sessions that are not this one. What differs and was not isolated: the monitor (secondary against primary), the load on the GPU (a game was running then), the Windows or driver build since.
  A latency that moves by 10 ms between sessions cannot be a constant in frames or in milliseconds.

**Not fixed, no product code changed** (two root-cause attempts, then stopped, as the debugging rule says). Open for the owner:

1. Re-fit the lead and trims for the primary monitor on this machine (about -1.0 for open and -1.5 for hide and close as a start, then the paired offsets) and accept that the shipped numbers then
   fail the gate on a machine under a game load. Cheap; it changes what the owner sees, so the owner should judge it by eye first (the lead is `AnimOptions::lead_frames`, already a field, so a trial needs no code change in the library).
2. Measure the latency at run time instead of fitting a constant: the glass knows when it presents, but nothing in the library knows when the *screen* shows the real window's animation, so it needs a
   reference (for example a probe thumbnail of a window DWM animates). A design task, not a constant.
3. Find out what moves it: re-run the lead sweep on the secondary monitor (when connected) with and without a game on the primary monitor. If the load is the cause, option 2 is the answer; if the monitor is, option 1 per monitor.

Method note: the 240 Hz run changed the primary monitor's mode for the length of the run with `CDS_FULLSCREEN` (reverts when the process ends; the script restored the registry mode explicitly and
read 280 Hz back after each of the three switches; one of them ran no gate because of an argument error). Display mode apart, nothing outside the repo was touched.

**Not run, for the owner:** A2 (NVIDIA "protected app" check, by hand), the LB5 soak, `--test anim-measure` (measures DWM, not our code; the stored curves are unchanged), a run
on a monitor other than 2560×1440 at 280 Hz (secondary monitor not connected), a run at another DPI.

## Run-time latency calibration (design)

Status: design, 2026-12-05. No code changed. Owner decision (2026-12-05): "find the cause, then measure live". Part 1 finds the cause
in one session with the owner. Part 2 is the run-time measurement; it is built (LC4) only if Part 1 shows that the moving quantity is
one the library can see. Clean room: sources are Microsoft Learn and our own measurements.

### Recommendation

1. **Measure the landing latency on our own mirror frames.** At each animation tick the tracker records when the pose was computed
   (`tick_at`) and when its `DwmUpdateThumbnailProperties` calls returned (`posted_at`). The mirror's capture handler, which sees every
   mirror frame anyway, takes the first frame with `SystemRelativeTime ≥ posted_at` as the frame the update landed in. The sample is
   `landing = frame.time − tick_at`. One median per animation burst feeds an EWMA, clamped, per mirror (so per monitor). The lead
   becomes `landing estimate + offset_ms`, where `offset_ms` is one constant fitted by the anim gate. Cost: two atomic stores per tick,
   one atomic load per mirror frame, nothing while no animation runs.
2. **This only covers our side of the pipeline.** Nothing in the product can see when the *screen* shows DWM's own animation: a
   thumbnail never shows DWM's transform (LB2b-2), and the only view of the screen is a monitor capture, which the product does not
   take (no DDA, no display affinity; WGC monitor capture would capture the user's content and the glass itself). So Part 1 must show
   that the 2.5-frame shift lives in the landing latency (ours) and not in DWM's animation timeline. If it lives in DWM's timeline,
   the fallback is option D below (a fitted lead per monitor), and the owner decides.
3. **No persistence in v1.** The estimate converges within the first animation burst; the first burst of a session uses the seed
   (−1.0 frame, today's best). Persisting per monitor and driver is a later option if the owner sees the first animation miss.

### What is measurable

The anim gate compares two captures of the same compositor frame. What decides whether the mirror's pose matches the screen
breaks down into five delays. Each one is measurable in the spike; only d3 and d4 are measurable in the product.

| | delay | what moves it | measurable in the product |
|---|---|---|---|
| d1 | Win32 call → WinEvent hook (`call_to_hook_ms`, 0.6 to 5.5 ms) | hook thread load | no (the call is in another process); stored constant |
| d2 | Win32 call → DWM's animation on the screen, in monitor-capture `SystemRelativeTime` (the curves' time base) | DWM, its pipeline depth, the build | **no** (needs a monitor capture) |
| d3 | compositor tick (`ClockShared::tick_at`) → our update calls return (`posted_at`) | the post delay (0.5 frame), thread hops, CPU load | yes |
| d4 | `posted_at` → the mirror frame the update lands in (its `SystemRelativeTime`) | when DWM latches thumbnail properties, missed composes, GPU load | yes, from the mirror capture |
| d5 | mirror-capture time − monitor-capture time of the same compositor frame (0 or 1 period in LB2) | the two capture paths | no (the product has no monitor capture) |

The lead is right when the pose is evaluated at the curves' time of the frame it lands in: `lead ≈ (d3 + d4) + c`, with `c` made of d2's
offset from the stored curves and d5. Design A tracks `d3 + d4` live and assumes `c` is constant (`offset_ms`). Today's numbers
suggest `c` is about −2.5 frames (−9 ms): the best lead is −1 frame while an update cannot land before tick + 1 frame. That is not
a contradiction: it is the offset between the two capture timelines and the curves' fit, and only Part 1 can show it is stable.

### Options

| option | how | cost | what it misses | verdict |
|---|---|---|---|---|
| **A. Landing probe** (mirror frames) | `landing = SRT(first mirror frame after posted_at) − tick_at`, median per burst, EWMA | 2 atomic stores per tick, 1 atomic load per mirror frame, 0 idle | d2 and d5 (DWM's side) | **recommended**, if Part 1 shows `c` constant |
| B. DWM timing model | `DwmGetCompositionTimingInfo(NULL, …)` at each animation start: `qpcCompose` vs `qpcVBlank`, `cFramesPending`, `qpcRefreshPeriod` ([V] [DwmGetCompositionTimingInfo](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/nf-dwmapi-dwmgetcompositiontiminginfo): `hwnd` must be NULL since Windows 8.1) | one call per animation | our thread hops and missed latches (d3, half of d4); the fields' meaning under flip model and MPO is not documented beyond their names; one global view, not per monitor on mixed rates | diagnostic only (Part 1 logs it). The one try of snapping `t0` with it (LB2b-3) made nothing better |
| C. Screen-side reference | a monitor capture (WGC monitor, or DDA) watching a probe window of ours that DWM animates | a full-monitor capture at the compositor rate, the glass in it (feedback), a capture of the user's content | nothing | **rejected**: earlier decision (no DDA, no screen capture of real content in the product). A window capture or a thumbnail of the probe shows no DWM transform (LB2b-2), so there is no cheaper screen-side signal |
| D. Fitted lead per monitor | today's constant, but a table keyed by monitor device + refresh + driver version, filled by the spike gate | none at run time | everything that moves within a session (game load) | fallback if Part 1 puts the cause in d2 or d5 and it depends on the monitor |

### Part 1: the cause (owner session)

**Before the session (coding, no desktop run):** LC1 and LC2 of the build plan below. The lead sweep needs `--anim-lead` again (the
`LB_LEAD` override of 2026-12-05 was not kept), and the landing samples need the probe (LC1 runs it in measuring-only mode: the lead
stays the fixed one).

**Setup.** Secondary monitor reconnected (2560×1440 at (−2560, 0), 240 Hz), primary 2560×1440 at 280 Hz, 96 DPI. The owner quits dbb
before the runs and starts it again after. Debug build, idle priority, as every gate so far. All runs on the secondary monitor except
C3 (which needs the owner off the PC). Nothing sends input or activates a window.

**Once per session** (PowerShell, repo root):

```powershell
Stop-Process -Name glass-preview,live-backdrop -ErrorAction SilentlyContinue
cmd /c "start /low /b /wait cargo build -p live-backdrop -j 2"
$lb = "target\debug\live-backdrop.exe"
New-Item -ItemType Directory -Force out | Out-Null
& $lb --list-monitors *>&1 | Out-File -Encoding utf8 out\lc-env.txt
cmd /c ver *>&1 | Out-File -Append -Encoding utf8 out\lc-env.txt
nvidia-smi --query-gpu=name,driver_version --format=csv,noheader *>&1 | Out-File -Append -Encoding utf8 out\lc-env.txt
Get-ItemProperty HKLM:\SYSTEM\CurrentControlSet\Control\GraphicsDrivers -Name HwSchMode -ErrorAction SilentlyContinue *>&1 | Out-File -Append -Encoding utf8 out\lc-env.txt
```

The owner also writes down: G-Sync / VRR on or off (NVIDIA control panel, and Windows "Variable refresh rate"), and per game condition
the game and its mode (fullscreen, borderless, windowed) and its frame cap.

**Conditions** (`$C` is the tag):

| tag | monitor of the test | load | why |
|---|---|---|---|
| `S-idle` | secondary, 240 Hz | nothing else running | the monitor alone |
| `S-game` | secondary, 240 Hz | a game running on the primary (as during the LB2b-3 fit) | the load alone |
| `P-idle` | primary, 280 Hz | nothing; secondary connected | repeats the failing 2026-12-05 run; shows whether a second monitor alone changes it |
| `P-game` (optional) | primary, 280 Hz | a windowed game on the secondary | load on the other side |

For `P-*` replace `--monitor secondary` by `--monitor primary`.

**Per condition:**

```powershell
$C = "S-idle"   # then S-game, P-idle
$m = "secondary"
nvidia-smi --query-gpu=utilization.gpu,clocks.gr --format=csv,noheader *>&1 | Out-File -Encoding utf8 out\lc-$C-gpu.txt
& $lb --source mirror-thumbs --monitor $m --bar dock --test cadence *>&1 | Out-File -Encoding utf8 out\lc-$C-cadence.txt
& $lb --test anim-measure --monitor $m --anim-kinds framed --anim-events open,hide,close --anim-runs 10 *>&1 | Out-File -Encoding utf8 out\lc-$C-measure.txt
foreach ($lead in "1.5", "0", "-1", "-2") {
  & $lb --source mirror-thumbs --monitor $m --bar dock --test anim --anim-events open,hide,close --anim-kinds framed,dialog --anim-lead $lead *>&1 |
    Out-File -Encoding utf8 out\lc-$C-lead$lead.txt
}
nvidia-smi --query-gpu=utilization.gpu,clocks.gr --format=csv,noheader *>&1 | Out-File -Append -Encoding utf8 out\lc-$C-gpu.txt
```

About 12 minutes per condition (anim-measure about 3, each gate run about 2). One run each: no repeat hoping for a different result.

**What to record per condition** (all printed by the runs after LC2; copy into a table in this section):

- From each `--test anim` run: worst blurred level and min / median dB per kind and event; the paired offsets −1 / 0 / +1 per event;
  the landing samples (median and p10–p90, ms and frames); d3 alone (`posted_at − tick_at`, median); the share of ticks with no sample;
  the median clock tick interval and `clock_ticks` against `fallback_ticks`; the `DwmGetCompositionTimingInfo` snapshot at each
  animation start (`qpcRefreshPeriod`, `qpcVBlank − qpcCompose`, `cFramesPending`).
- From `anim-measure`: the delay of each event against the stored curve (`stored curve ... matches this run` lines): that is d2.
- From `cadence`: the cross-capture offset (median and spread of mirror time − monitor time for the same stage colour): that is d5.

**How to read it.**

1. Per condition, find `L*`, the lead (in frames) where the paired offsets balance: count(+1) = count(−1), interpolated between the two
   swept leads that bracket it. Check that the worst level is lowest near it.
2. Per condition, `M` = median landing (ms) at that lead, and `c = L* × frame_ms − M` (ms).
3. Decide:

| what the table shows | cause | next |
|---|---|---|
| `L*` moves between conditions, `c` stays within ±2 ms (half a frame) | our side (d3 + d4: thread hops, latch misses under load, or the monitor's pipeline) | **build Design A** (LC3, LC4) with `offset_ms` = mean `c` |
| `L*` moves, `c` moves, the anim-measure delay moves with it | DWM's animation timeline (d2) | Design A cannot see it. If it follows the monitor only: option D. If it follows the load: report to the owner (no product-side signal; accept or keep the fixed lead) |
| `L*` moves, `c` moves, the cadence cross-capture offset moves with it | the two captures disagree (d5): partly an artefact of the gate's pairing | the owner judges the bar by eye in those conditions; the gate's pairing is fixed before anything else |
| `L*` is the same in `S-idle` and `S-game`, different in `P-idle` | the monitor, not the load | Design A if `c` is constant (the landing differs per monitor), else option D |
| `L*` does not move (all near −1) | the earlier fits were made under conditions that no longer exist (driver or build) | re-fit the constant (`DEFAULT_LEAD_FRAMES` = −1.0, trims re-checked); Design A is still worth it only if `S-game` moves `M` |

Two root-cause attempts at most (AGENTS.md): if the table fits none of the rows, stop and report.

### Part 2: the design (Design A)

**Data flow.**

```
anim-clock thread          tracker thread (on_tick)                     capture pool thread (feed::on_frame)
tick_at ──CMD_TICK──▶ poses at tick_at + lead()                         every mirror frame:
                      DwmUpdateThumbnailProperties ...                    probe.on_frame(frame.time, skipped_before)
                      probe.arm(tick_at, qpc_100ns())  ── atomics ──▶      first frame with time ≥ posted_at → sample
                      next tick: probe.take() → estimate.sample(...)  ◀── atomics ──
                      animator empty (burst over): estimate.end_burst()
```

- **Probe** (`anim/probe.rs`, new, `Arc` in `TrackerShared`). Three atomics: `posted_at` (0 = disarmed), `tick_at`, `result`
  (landing in 100 ns, `i64::MIN` = none). `arm` stores `tick_at`, then `posted_at`. `on_frame` returns at once when disarmed (one
  relaxed load); else, for the first frame with `time ≥ posted_at`, it stores `time − tick_at` and disarms. A frame with
  `skipped_before > 0` disarms without a sample (the landing frame may be the skipped one). A frame with `time < posted_at` is ignored
  (a late delivery of an older compose). A re-arm replaces an unconsumed one. The hook goes in `feed::on_frame` right after the
  `os_frames` count, before the dirty, fit and change-gate checks (a frame that the feed drops still has a valid time). CPU and GPU
  paths alike.
- **No dirty-rectangle filter in v1.** While a burst runs, the posed thumbnail changes at every tick, so the first mirror frame after
  `posted_at` is the landing frame unless other content changes in the same few milliseconds. The per-burst median removes those
  samples. LC2 prints filtered and unfiltered samples; LC1 adds the filter (the frame's dirty rectangles against the animated
  destinations) only if Part 1 shows the two differ.
- **Estimator** (`anim/latency.rs`, new, pure). Per burst, up to 32 samples in a fixed array (no allocation; extra samples are dropped).
  A sample outside `[0.25, 6.0]` frames is rejected and counted. At the end of a burst (the animator is empty, the clock parks) with at
  least 3 samples, the median folds into the estimate: `est = est + α (median − est)`, `α = 0.5`, the step clamped to ±1 frame. The
  estimate never changes during a burst: a lead that jumps mid-animation moves the pose by a frame, which shows. The estimate is in
  milliseconds, so it does not depend on the frame length (VRR, a refresh change).
- **The lead.** `lead = est + offset_ms` once an estimate exists, else the seed. `rebuild()` (`frame_time`) uses the same lead, as today.
  The per-kind trims (`Kind::lead_trim_frames`) stay as they are: they are artefacts of each curve's fit, not of the pipeline.
- **Diagnostics.** `TrackerStats` gets `landing_est_100ns` (`i64::MIN` = none), `landing_samples`, `landing_rejected`,
  `probe_arms`. The shell's `dbb --diag` prints the estimate per bar (LC5).

**API change in `anim/settings.rs`.** `lead_frames: f64` becomes a mode:

```rust
/// How far ahead of the tick the poses are evaluated.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lead {
    /// A constant in compositor frames (the behaviour before LC4; the spike's lead sweep, `--anim-lead F`).
    Fixed { frames: f64 },
    /// The landing latency measured on this mirror (`latency::LatencyEstimate`) plus `offset_ms`, the constant between
    /// the mirror frame's capture time and the curves' time base, fitted by the anim gate. `seed_frames` until the
    /// first burst has given an estimate.
    Measured { offset_ms: f64, seed_frames: f64 },
}

pub const DEFAULT_LEAD: Lead = Lead::Measured { offset_ms: OFFSET_MS /* from Part 1 */, seed_frames: -1.0 };

pub struct AnimOptions {
    pub enabled: bool,
    pub kinds: KindSwitches,
    pub fps_cap: u32,
    pub lead: Lead,
}

impl AnimOptions {
    /// The lead in 100 ns for a compositor frame of `frame_ms` and the current landing estimate (100 ns), if any.
    pub fn lead_100ns(&self, frame_ms: f64, landing: Option<i64>) -> i64;
}
```

```rust
// anim/latency.rs
pub struct LatencyConfig { pub alpha: f64, pub min_samples: usize, pub range_frames: (f64, f64), pub max_step_frames: f64 }
pub struct LatencyEstimate { /* est: Option<i64>, burst: [i64; 32], n: usize, accepted: u64, rejected: u64 */ }
impl LatencyEstimate {
    pub fn new(config: LatencyConfig) -> Self;
    /// One landing sample (100 ns) of the running burst; false when rejected.
    pub fn sample(&mut self, landing: i64, frame_ms: f64) -> bool;
    /// The burst is over: folds its median in (when it had enough samples) and clears it.
    pub fn end_burst(&mut self, frame_ms: f64);
    pub fn current(&self) -> Option<i64>;
}

// anim/probe.rs
pub struct LandingProbe { /* posted_at, tick_at, result: AtomicI64 */ }
impl LandingProbe {
    pub fn arm(&self, tick_at: i64, posted_at: i64);
    pub fn on_frame(&self, time: i64, skipped_before: u32);
    pub fn take(&self) -> Option<i64>;
}
```

The estimate lives in the tracker (one per mirror, so one per bar and monitor). A new tracker (monitor change, mirror restart) starts
from the seed.

**Accuracy target.** The estimate within ±0.5 frame (about 2 ms) of the best lead after the first burst: the 2026-12-05 sweep passes
1.5 frames on the late side of the best lead and fails 1.5 frames on the early side, so half a frame leaves margin on both. Gate: the anim
gate's bar, unchanged: every frame ≥ 36 dB and ≤ 12 levels after the blur, median ≥ 42 dB, for framed and dialog open, hide and close,
**with the same `offset_ms` in every Part 1 condition**. The first repetition of each gate run (the seed) is reported apart and is not
scored; the owner decides whether it must pass too (then persistence comes in).

**Failure modes.**

| case | what happens | handling |
|---|---|---|
| game load spikes, missed composes | a sample lands frames late | per-burst median; range rejection; step clamp ±1 frame per burst; reported in `landing_rejected` |
| a load change during a burst | that burst plays with the old estimate | accepted: the next burst has it (α = 0.5) |
| VRR / G-Sync for windowed apps | the compositor period follows a game; frames are not `1000 / refresh_hz` long | the estimate is in ms. The range check and step clamp use `frame_ms` from `refresh_hz` (wide enough: 0.25 to 6 frames). The 0.5-frame post delay may be off; recorded in Part 1 if VRR is on |
| fullscreen game on the bar's monitor | option B, mirror off: no ticks, no samples | estimate kept, unchanged |
| two monitors at different rates | the compositor clock's rate on a mixed desktop is [U]; the post delay uses this monitor's frame | samples are per mirror, so per monitor. Part 1 logs the clock's median tick interval on the secondary while the primary runs at 280 Hz |
| mirror frames do not come (nothing changes, capture stalled) | probe stays armed, re-armed next tick | no sample; a burst under 3 samples changes nothing |
| capture frames skipped (`skipped_before > 0`) | the landing frame may be the skipped one | no sample |
| the probe's rule is systematically one frame early (a frame composed before `posted_at` but stamped after it) | constant bias | absorbed by `offset_ms`; Part 1 shows whether it is constant |
| d2 or d5 moves (DWM's side) | the probe cannot see it | Part 1 decides before LC4; option D or owner decision |

**Idle and cost.** No new thread, timer, wait or system call. Per tick: one QPC read and two atomic stores. Per mirror frame: one relaxed
atomic load while disarmed. Per burst end: a median of at most 32 values on the stack. Idle: no ticks, so the probe is never armed
(`probe_arms` stays 0 in the idle gate).

**Out of scope.** The glass's own lag behind the mirror frame (refraction present, A3, owner bar of 2026-12-05) is not part of the lead:
the anim gate compares the mirror with the screen, not the glass.

### Build plan

| step | what | check |
|---|---|---|
| LC1 | `dbb-win`: `anim/probe.rs`, `anim/latency.rs`, the probe in `TrackerShared`, armed in `on_tick`, hooked in `feed::on_frame`, folded at burst end, `TrackerStats` counters. Lead stays `Fixed` (no behaviour change: `Lead::Fixed { frames: 1.5 }` as default until LC4) | unit tests below; `cargo test -p dbb-win`, `cargo clippy -p dbb-win` |
| LC2 | spike: `--anim-lead F` (Fixed) and `--anim-lead measured`; `--test anim` prints the landing samples (filtered and unfiltered), d3, ticks without a sample, clock tick interval and the `DwmGetCompositionTimingInfo` snapshot; `--test cadence` prints the cross-capture offset; `--test anim-measure` honours `--monitor` | `cargo test -p live-backdrop`, `cargo clippy -p live-backdrop`; no desktop run |
| LC3 | the owner session (Part 1); results table and decision in this section | the decision table above |
| LC4 | only if Part 1 says "our side": `Lead::Measured` default with `offset_ms` from LC3, seed −1.0 frame | anim gate in every Part 1 condition with `--anim-lead measured`: pass on reps 2 to 10; first rep reported; negative control (`--anim off --expect fail`) fails; idle check `probe_arms` = 0 and 0 clock wake-ups; tracker CPU per animation within 5 % of LB2b-3's 1.19 ms. Plus the primary at 240 Hz (Windows display settings, set back after) |
| LC5 | `dbb-shell`: `dbb --diag` prints the estimate, samples and rejects per bar | `cargo test -p dbb-shell` |

Built (branch `lc-probe`): LC1 and LC2. The probe runs in measuring-only mode (`Lead::Fixed { frames: 1.5 }` stays the default; a
test asserts it). The first burst's median is the first estimate (no seed in landing units; the seed is the lead's, `seed_frames`);
the "filtered" landing line of `--test anim` is the in-range samples (0.25 to 6 frames), there is no dirty-rectangle filter.
`--anim-lead F|measured` and `--anim-offset-ms MS` (with `measured`, default 0; seed -1 frame) are in the spike; `--test anim` prints
the landing, d3, tick-interval, estimate and `DwmGetCompositionTimingInfo` lines per kind and event; `--test cadence` prints the
cross-capture offset; `--test anim-measure` now puts its stage on the `--monitor` it tests (it used the primary's work area).

**Unit tests (LC1, pure, no desktop):**

- `latency`: the median of a burst folds in; convergence from the seed to a 2.5-frame step within 3 bursts at α = 0.5 with the ±1 frame
  clamp; samples outside the range are rejected and counted; a burst under 3 samples changes nothing; more than 32 samples drop the
  extra ones without allocating; the same samples in ms give the same estimate at 240 and 280 Hz.
- `probe`: disarmed `on_frame` is a no-op; a frame older than `posted_at` is ignored; the first newer frame gives `time − tick_at` and
  disarms; `skipped_before > 0` disarms without a sample; a re-arm replaces an unconsumed arm; `take` returns a sample once.
- `settings`: `Lead::Fixed` gives today's numbers (`the_lead_is_in_compositor_frames` unchanged); `Lead::Measured` without an estimate
  gives the seed, with one gives estimate + offset; a zero refresh rate is no division by zero.
- tracker: the estimate does not change during a burst and changes at its end (the existing tracker test harness, synthetic ticks).

### Risks and open questions

1. **The cause may be on DWM's side** (d2) or in the gate's two captures (d5). Then Design A does not fix the gate, and the product
   has no signal to measure it with. Part 1 settles this before any product code changes behaviour.
2. **`SystemRelativeTime` semantics** (capture or compose time, per capture kind) are not documented beyond "the time the frame was
   captured" [V: Direct3D11CaptureFrame.SystemRelativeTime]. The design only needs them to be stable relative to the screen; Part 1
   checks it through `c`.
3. **First animation of a session** plays with the seed. Owner: is that acceptable, or should the estimate persist per monitor and
   driver version (one number per monitor in the settings file)?
4. **Per-kind trims** were fitted at +1.5. If Part 1 changes the common lead by 2.5 frames, LC4 re-checks the trims with the paired
   offsets (hide and close balanced between −1 and −2 on 2026-12-05).

### LC3 owner session (2026-12-05)

Condition `S-idle` only (secondary 2560×1440 at (−2560, 0), 240 Hz, nothing else running; dbb quit during the runs). `S-game` and `P-idle` were
**skipped on the owner's decision**: the secondary at 240 Hz idle already fails like the primary at 280 Hz did, so the monitor, its refresh rate and
the load are ruled out as the first-order cause. Logs: `out\lc-S-idle-{cadence,gpu,measure,lead1.5,lead0,lead-1,lead-2}.txt`.

| measurement | result | reads as |
|---|---|---|
| `cadence` (d5) | mirror 1394 OS frames handled in the run (278.8/s), 0 dropped; cross-capture offset median 0.00 ms | the two captures agree; the gate's pairing is not the cause |
| landing (d3 + d4), every lead run | median 7.10 to 7.12 ms (1.70 to 1.71 frames), p10 to p90 7.07 to 7.12 ms; 0 to 8 % ticks without a sample | our pipeline's landing is stable: it does not move with the lead, the run or the kind |
| `anim-measure`: framed open, opacity half-way | 55.5 ms now, 42.8 ms stored (scale half-way: 65.5 ms now, 37.0 ms stored) | DWM's own curves changed |
| `anim-measure`: framed hide, opacity half-way | 93.0 ms now, 78.2 ms stored (scale half-way: 88.2 ms now, 72.5 ms stored) | same |
| `anim-measure`: framed close, thumbnail life | 191.7 ms now, 173.9 ms stored | same |

Lead sweep, worst blurred difference in levels (gate limit 12); `framed` and `dialog` windows, events open / hide / close:

| lead (frames) | framed open | framed hide | framed close | dialog open | dialog hide | dialog close |
|---|---|---|---|---|---|---|
| 1.5 (today's default) | 111.5 | 23.5 | 41.2 | 31.5 | 18.6 | 26.1 |
| 0 | 12.2 | 30.8 | 23.9 | 34.2 | 7.5 | 13.0 |
| −1 | 8.3 | 14.7 | 18.4 | 6.8 | 6.4 | 6.3 |
| −2 | 12.7 | 8.2 | 8.7 | 12.3 | 7.6 | 8.1 |

No lead passes every cell: the best lead differs per event (open near −1, hide and close near −2), so one common lead does not fit.

**Conclusion.** Not the monitor, not the refresh rate, not the load (secondary at 240 Hz idle fails like the primary at 280 Hz). Our side is stable
(landing 7.1 ms in every run, d5 offset 0.00 ms). What moved is **DWM's own animation timing on this Windows build**: its open, hide and close
curves run 13 to 18 ms later than when the stored curves were recorded. By the decision table of Part 1 this is the row "DWM's animation timeline
(d2)": **Design A (measured lead) cannot fix it**, because the product has no signal for d2. Do not build LC4.

**Next (owner: later).**

1. Re-record the stored curves on this build (`anim-measure`, the curve store in `dbb-win`, then the anim gate at the default lead).
2. Possibly a startup check that detects drift: one short probe animation of a window of ours, compared with the stored half-way times; on a
   drift beyond a few ms, log it and use a per-build lead table (option D) or report it in `dbb --diag`. Not designed yet.

**Spike bug found in this session (fixed).** `anim-measure` printed "stored scale anchor … measured (52725.6, -31.9) px" and "(59662.2, -30.6)" on
the monitor at x −2560. Cause: the measured boxes are in monitor-local pixels while the rest rectangles and the window rectangle are in screen
pixels; the two agree only on a monitor at (0, 0), so the anchor fit divided a 2560 px error by `1 − scale`. `analyse` now shifts every measured
box to screen pixels (`BoxMeasure::to_screen`); test `the_scale_anchor_is_right_on_a_monitor_at_negative_x`. The anchor lines and the
`tx`/`ty` signals of earlier runs on a secondary monitor left of the primary were wrong (the `framed open tx` and `framed hide tx` fit FAILs of this
run, rms 2.13 and 1.20 px, probably come from the same error; not re-run); the opacity and scale fits were not affected.
