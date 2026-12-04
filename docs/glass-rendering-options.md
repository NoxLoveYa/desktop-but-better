# Glass rendering options

> **Layout note (2026-12-04):** the code moved. `spikes/glass-shader` is now the library `crates/dbb-glass` (renderer, shaders, tests) and the CLI `tools/glass-lab`. This design record keeps the old paths. See `docs/code-structure.md`.

Status: feasibility note for phase 2, with the owner's decision of 2026-12-04 (see "Decision" below). It answers one
architecture question: how can a native Windows app draw a real-time glass effect (refraction or lensing, blur,
specular edge, tint) over whatever is behind its window, at the lowest cost? Platform: Windows 11 only, build 26100 or
later (see `taskbar-hide-restore.md`, section 14).

Legend: **[V]** verified (Microsoft Learn link), **[U]** unverified (estimate or field knowledge, to be measured).

## The core constraint

On Windows only the compositor, DWM, sees the pixels behind a window. An app has two ways to get "what is behind":

1. Ask DWM to apply an effect for it (system backdrops, composition backdrop brushes). There is no lag and almost no
   app cost, but only DWM's built-in effects are available.
2. Capture the screen, then apply its own shader. Any effect is possible, but it costs a capture, adds latency, and
   has side effects.

True lensing (bending the background through a curved edge) needs per-pixel displacement. DWM's composition effects
have no displacement and no custom pixel shaders: Win2D marks both `DisplacementMapEffect` and `PixelShaderEffect` as
"[NoComposition] Supported by Win2D but not Windows.UI.Composition". [V:
[DisplacementMapEffect](https://microsoft.github.io/Win2D/WinUI2/html/T_Microsoft_Graphics_Canvas_Effects_DisplacementMapEffect.htm),
[PixelShaderEffect](https://microsoft.github.io/Win2D/WinUI2/html/T_Microsoft_Graphics_Canvas_Effects_PixelShaderEffect.htm)]
So only route 2 gives true refraction.

## Options

| Option | Fidelity vs true lensing | App CPU / GPU cost | Latency | Windows support | Complexity |
| --- | --- | --- | --- | --- | --- |
| A. DWM system backdrop (`DWMWA_SYSTEMBACKDROP_TYPE`) | Blur + tint + noise preset only. No refraction, no specular, no custom shape | ~0 / done by DWM | None | Windows 11 22621+ [V] | Trivial |
| B. Windows.UI.Composition host backdrop brush + effect graph | Blur, saturation, tint, blend, exposure, affine transform, lighting. No smooth refraction; stepped edge magnification possible [U] | ~0 CPU / low GPU, done by DWM | None | Win32: Windows 11 22000+ (`DWMWA_USE_HOSTBACKDROPBRUSH`) [V] | Medium |
| C. Screen capture + own shader (WGC or Desktop Duplication, GPU shader, composition swap chain) | Full: any refraction, dispersion, blur, specular | Low CPU / medium GPU: a monitor-sized copy per changed frame plus the shader (the shader alone measured at about 7 µs, see the decision) [U for the capture] | 1 to 2 frames behind the content [U] | Every supported Windows 11 build: WGC and capture exclusion predate Windows 11 [V] | High |
| D. Undocumented `SetWindowCompositionAttribute` accent (acrylic blur-behind) | Blur + tint only | ~0 | None | Undocumented [U] | Out of scope (was a fallback for the previous Windows release only) |
| E. Refract the wallpaper image only (own shader, no capture) | True lensing over the wallpaper; wrong whenever a window is behind | Very low | None | Any | Medium |
| F. Patch or inject into DWM (third-party mods do this) | Full, in-compositor | Low | None | Breaks with updates | High; needs injection into a system process |

### A. DWM system backdrops

`DwmSetWindowAttribute(DWMWA_SYSTEMBACKDROP_TYPE)` with `DWMSBT_TRANSIENTWINDOW` (acrylic, a blur of what is behind)
or `DWMSBT_MAINWINDOW` (Mica). Supported from Windows 11 build 22621. [V:
[DWMWINDOWATTRIBUTE](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwmwindowattribute)] Mica is
built from the desktop wallpaper, not from the windows behind, so it is not glass over content. [U:
[Mica](https://learn.microsoft.com/en-us/windows/apps/design/style/mica)] The look is fixed by the system. The shape is
the window rectangle with DWM's corner options (round or small round). [V: `DWMWA_WINDOW_CORNER_PREFERENCE`] Useful as
a fallback only.

### B. Composition host backdrop brush with an effect graph

A Win32 window can host a Windows.UI.Composition visual tree through
[`ICompositorDesktopInterop::CreateDesktopWindowTarget`](https://learn.microsoft.com/en-us/windows/win32/api/windows.ui.composition.interop/nn-windows-ui-composition-interop-icompositordesktopinterop).
[`Compositor.CreateHostBackdropBrush`](https://learn.microsoft.com/en-us/uwp/api/windows.ui.composition.compositor.createhostbackdropbrush)
"samples from the area behind the visual, before the window is drawn". For a non-UWP window this needs
`DWMWA_USE_HOSTBACKDROPBRUSH`, which is supported from Windows 11 build 22000. [V: DWMWINDOWATTRIBUTE] The brush feeds a
`CompositionEffectBrush` built from the composition effect set: 2D affine transform, arithmetic composite, blend,
color source, composite, contrast, exposure, grayscale, gamma transfer, hue rotate, invert, saturate, sepia,
temperature and tint. [V: [composition effects](https://learn.microsoft.com/en-us/windows/apps/develop/composition/composition-effects)]
Gaussian blur is also available to composition (the system acrylic is built on it). [U: not in that table; check in
the prototype]

What it can do for glass:

- Frosted blur, vibrancy (saturation), tint, and luminosity shaping. [V for the effects]
- A specular edge: composition lights with a scene-lighting effect over a normal map that we render once. [U: check
  that lighting composes with a backdrop source]
- Refraction, approximated only: stack a few edge bands, each a masked copy of the backdrop with a small affine
  magnification. That gives a stepped lens at the rim, not a smooth bend. [U]

Limits: no custom shaders; the user's "Transparency effects" setting and power policies can turn the host backdrop
off, and the app cannot read the pixels back. [V: CreateHostBackdropBrush remarks] Everything runs inside DWM, so it
has no lag, costs the app almost nothing, and the bars show up normally in screenshots.

### C. Capture behind the window, then a custom shader

Pipeline: capture each monitor that has a bar with Windows.Graphics.Capture
([`GraphicsCaptureSession`](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession);
`IGraphicsCaptureItemInterop::CreateForMonitor`) or the
[Desktop Duplication API](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/desktop-dup-api). Exclude our own
windows from the capture with
[`SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowdisplayaffinity)
to avoid a feedback loop. Run our shader on the region under the bar (displacement from a signed-distance shape,
blur, dispersion, specular, tint); the prototype is `spikes/glass-shader/` (see the decision). Present through a swap chain from
[`CreateSwapChainForComposition`](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_2/nf-dxgi1_2-idxgifactory2-createswapchainforcomposition)
with premultiplied alpha, hosted by DirectComposition or Windows.UI.Composition in a `WS_EX_NOREDIRECTIONBITMAP` window.

Costs and drawbacks:

- **Our bars disappear from every screenshot, recording and screen share.** `WDA_EXCLUDEFROMCAPTURE` means "everywhere
  else, the window does not appear at all". [V: SetWindowDisplayAffinity] There is no clean way around this. For a
  desktop shell that is a serious product cost.
- Latency: the glass shows content from one or two frames ago, so windows dragged behind the bar visibly trail. [U]
- GPU: capture copies the whole monitor surface on every composed frame that changes, about 15 MB per frame at
  2560x1440 [U: estimate]. That can be throttled (WGC has `MinUpdateInterval` and `DirtyRegionMode` on recent builds
  [V: properties exist; minimum version U]), and frames can be skipped when no dirty region touches the bar.
- Protected video and windows of other apps that use display affinity appear black or missing behind the glass. [U]
- WGC draws a yellow capture border unless `IsBorderRequired = false` is granted after a consent prompt (available
  on every supported Windows 11 build). [V: [IsBorderRequired](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.isborderrequired)]
  Behaviour for unpackaged apps is to be tested. [U]
- HDR formats, multi-GPU laptops, capture loss on the secure desktop (UAC), and device loss all need handling. [U]

### D, E, F

- D is undocumented and gives nothing beyond A or B. Out of scope: its only use was a fallback for the previous
  Windows release, and the project is Windows 11 only (decision D1 of the phase 1 spec).
- E is cheap true lensing, but only over the wallpaper. It suits a dock over an empty desktop and fails over maximized
  windows, which is where a top bar usually sits. Possible later as an enhancement layered on B.
- F (injecting into dwm.exe) is rejected: fragile across updates, a security risk, and flagged by anti-cheat and
  antivirus software.

The Magnification API and `DwmEnableBlurBehindWindow` were also considered and dropped: the first offers only colour
effects and is legacy, and the second no longer blurs on Windows 8 and later. [U]

## Decision (owner, 2026-12-04)

| Decision | Date | Effect |
| --- | --- | --- |
| The built-in **Windows.UI.Composition** glass (option B) is the default. | 2026-12-04 | No lag, almost no app cost, bars visible in screenshots, recordings and screen shares. |
| **True refraction** (option C: desktop capture plus our own shader) is an **opt-in mode**, off by default. | 2026-12-04 | Users who switch it on accept its costs: bars invisible in captures, 1 to 2 frames of lag, extra GPU. |
| Windows 11 only (phase 1 decision D1). | 2026-12-04 | Option D is out of scope; B is available on every supported build. |

How phase 2 builds it:

1. Build the phase 2 window as a Win32 `WS_EX_NOREDIRECTIONBITMAP` window hosting a **Windows.UI.Composition** visual
   tree. This one tree can hold both the DWM-side glass (B) and our own GPU content (icons, text, highlights) through
   swap-chain or drawing surfaces.
2. **Default glass, option B**: host backdrop, blur, saturation, tint and a lighting-based specular edge. Needs
   `DWMWA_USE_HOSTBACKDROPBRUSH` (build 22000), below the project's floor of 26100.
3. **Opt-in refraction, option C**: a separate layer in the same visual tree, so switching it off falls back to B
   with no other change. Its shader is the prototype in `spikes/glass-shader/` (wgpu 30.0.2): Gaussian pre-blur of
   the rect only (two passes), then one glass pass (refraction from a signed-distance lens, dispersion, Fresnel rim,
   directional specular) that outputs a premultiplied layer, which is what a composition swap chain needs. Measured
   in the spike's README (RTX 5080, Vulkan, 1920x1080 backdrop, 400x160 glass): about **7 µs per frame** with the
   σ 2 pre-blur, and **2.2 µs** for the glass pass alone. These numbers exclude the capture and the present, which
   still have to be measured [U].
4. Fallbacks: A if the host backdrop fails at runtime [U], and a plain translucent tint when transparency effects are
   off or on battery saver.
5. GPU API, kept open until phase 2: the earlier preference was plain D3D11 through the `windows` crate over a larger
   GPU abstraction such as wgpu (smaller binary, faster start, direct access to composition swap chains) [U: confirm
   with a size and start-time measurement]. The spike uses wgpu 30, so its shader is WGSL. The final choice (port the
   shader to HLSL on D3D11, or ship wgpu) is made in phase 2, from those measurements.

First prototype measurements (on the owner's hardware): GPU engine usage of our process and of `dwm.exe` (Task
Manager, or WPA GPU view), frame timing and latency with [PresentMon](https://github.com/GameTechDev/PresentMon), and
GPU use in three states: idle desktop, a video playing behind the bar, and a window dragged behind the bar.

## Inputs still needed for phase 2 (look and budget, not architecture)

Answered by the decision: bars must appear in captures by default (B is the default; only the opt-in C hides them);
the default has no lag (C's 1 to 2 frames are accepted only in opt-in mode); Windows 11 only.

1. Liquid Glass references: stills and short videos. Most useful: a dock over busy content, a window moving behind
   it, small controls, and light and dark backgrounds.
2. The must-have list, ranked: smooth refraction at the edges, whole-surface magnification, chromatic dispersion,
   specular highlight, adaptive tint, blur strength.
3. Hardware: GPU model, monitors (resolution, refresh rate, HDR), laptop or desktop, battery use.
4. GPU budget: for example "under 1% GPU at idle, under 3% with video behind".
5. Should the glass follow Windows' "Transparency effects" setting and battery saver?
