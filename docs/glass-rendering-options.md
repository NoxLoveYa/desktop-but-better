# Glass rendering options (preliminary)

Status: feasibility note for phase 2. It does not design the shader. It answers one architecture question: how can a
native Windows app draw a real-time glass effect (refraction or lensing, blur, specular edge, tint) over whatever is
behind its window, at the lowest cost?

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
| C. Screen capture + own shader (WGC or Desktop Duplication, D3D11, composition swap chain) | Full: any refraction, dispersion, blur, specular | Low CPU / medium GPU: a monitor-sized copy per changed frame plus the shader [U] | 1 to 2 frames behind the content [U] | WGC: Windows 10 1803+ [V]; excluding our window from capture: Windows 10 2004+ [V] | High |
| D. Undocumented `SetWindowCompositionAttribute` accent (acrylic blur-behind) | Blur + tint only | ~0 | None | Windows 10 1803+ and 11 [U] | Low, but undocumented |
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
to avoid a feedback loop. Run a D3D11 shader on the region under the bar (displacement from a signed-distance shape,
downsampled blur, dispersion, specular, tint). Present through a swap chain from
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
- WGC draws a yellow capture border unless `IsBorderRequired = false` is granted after a consent prompt (Windows 10
  2104+). [V: [IsBorderRequired](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.isborderrequired)]
  Behaviour for unpackaged apps is to be tested. [U]
- HDR formats, multi-GPU laptops, capture loss on the secure desktop (UAC), and device loss all need handling. [U]

### D, E, F

- D is undocumented and gives nothing beyond A or B. A possible Windows 10 fallback only.
- E is cheap true lensing, but only over the wallpaper. It suits a dock over an empty desktop and fails over maximized
  windows, which is where a top bar usually sits. Possible later as an enhancement layered on B.
- F (injecting into dwm.exe) is rejected: fragile across updates, a security risk, and flagged by anti-cheat and
  antivirus software.

The Magnification API and `DwmEnableBlurBehindWindow` were also considered and dropped: the first offers only colour
effects and is legacy, and the second no longer blurs on Windows 8 and later. [U]

## Recommendation

1. Build the phase 2 window as a Win32 `WS_EX_NOREDIRECTIONBITMAP` window hosting a **Windows.UI.Composition** visual
   tree. This one tree can hold both the DWM-side glass (B) and our own D3D11 content (icons, text, highlights) through
   swap-chain or drawing surfaces.
2. Make **option B the baseline glass**: host backdrop, blur, saturation, tint and a lighting-based specular edge. It
   has no lag, costs almost nothing, and the bars stay visible in screenshots. Windows 11 22000+.
3. Treat **true refraction (C)** as an opt-in experiment, only if the references show that refraction is essential
   and the owner accepts the costs: invisible in captures, 1 to 2 frames of lag, extra GPU. Build it as a separate
   layer in the same visual tree so it can be switched off.
4. Fallbacks: A where B is unavailable, and a plain translucent tint when transparency effects are off or on battery
   saver.
5. Prefer plain D3D11 through the `windows` crate over a larger GPU abstraction such as wgpu: smaller binary, faster
   start, and direct access to composition swap chains. [U: confirm with a size and start-time measurement]

First prototype measurements (on the owner's hardware): GPU engine usage of our process and of `dwm.exe` (Task
Manager, or WPA GPU view), frame timing and latency with [PresentMon](https://github.com/GameTechDev/PresentMon), and
GPU use in three states: idle desktop, a video playing behind the bar, and a window dragged behind the bar.

## What we need from the owner

1. Liquid Glass references: stills and short videos. Most useful: a dock over busy content, a window moving behind
   it, small controls, and light and dark backgrounds.
2. The must-have list, ranked: smooth refraction at the edges, whole-surface magnification, chromatic dispersion,
   specular highlight, adaptive tint, blur strength.
3. Must the bars appear in screenshots, recordings and screen shares? A "yes" rules out option C as the default.
4. Acceptable lag of the glass behind moving content: none, or 1 to 2 frames?
5. Hardware: GPU model, monitors (resolution, refresh rate, HDR), laptop or desktop, battery use.
6. GPU budget: for example "under 1% GPU at idle, under 3% with video behind".
7. Is Windows 10 required? Option B for Win32 needs Windows 11.
8. Should the glass follow Windows' "Transparency effects" setting and battery saver?
