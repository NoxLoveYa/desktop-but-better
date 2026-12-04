# shell-host: spike S1a (composition host)

Question (`docs/shell-design.md` section 9, row S1a): can one bar window show DWM's host-backdrop glass
(Windows.UI.Composition) **and** our wgpu content (`dbb_glass::Scene`) on top of it? Option **R1**: a WinComp target
(non-topmost) plus a DirectComposition target (topmost) on the same HWND, the wgpu swap chain made from the DComp
visual.

**Verdict: R1 works. R2 was not needed and not tried.** Evidence and numbers below, all measured on screen (GDI grab of
the composed desktop), 2026-12-04.

Environment: Windows 11 Pro 10.0.26300, RTX 5080 (DX12, wgpu 30.0.2), secondary monitor 2560x1440 at 240 Hz, process
per-monitor DPI aware (all sizes are physical px), no battery. Owner's desktop was in use: the primary monitor shows an
animated wallpaper, so `dwm.exe` is never idle (about 13 % 3D, see the GPU section).

## What it builds

| piece | file |
|---|---|
| Window: `WS_EX_NOREDIRECTIONBITMAP`, tool window, topmost, `WS_EX_NOACTIVATE`; `DWMWA_USE_HOSTBACKDROPBRUSH` (17) set | `src/host.rs` |
| WinComp: `RoInitialize`, `DispatcherQueueController` (`DQTYPE_THREAD_CURRENT`, `DQTAT_COM_NONE`), `Compositor`, `DesktopWindowTarget` (non-topmost), glass `SpriteVisual` with a rounded `CompositionGeometricClip`, optional tint sprite above | `src/host.rs` |
| DComp: `DCompositionCreateDevice2`, target with `topmost = TRUE`, one visual | `src/host.rs` |
| wgpu: `SurfaceTargetUnsafe::CompositionVisual`, premultiplied, `Scene` in Layer mode, two quads (opaque red square, 50 % green disc) | `src/host.rs` |
| Effect graphs implemented in Rust (`IGraphicsEffect` + `IGraphicsEffectSource` + `IGraphicsEffectD2D1Interop` on one `#[implement]` object, about 110 lines): Gaussian blur; blur + colour matrix (the veil) | `src/effect.rs` |
| Stage (opaque window behind the bar, 40 grey left of a sharp split, 215 grey right), scripted by `SetWindowPos`, never the mouse | `src/stage.rs` |
| Grabber, blur fit (blurred-step least squares, 10-90 % width), crossing tracker, `typeperf` parser; unit-tested | `src/measure.rs` |
| `EnableTransparency` read / switch / restore guard, `UISettings.AdvancedEffectsEnabled` + event | `src/system.rs` |

## Run

```text
cargo build -p shell-host
target\debug\shell-host.exe [--glass plain|blur:S|veil:S:A:SLOPE:BASE|color:R:G:B:A] [--tint A]
    [--order wincomp-first|dcomp-first] [--layered] [--no-commit] [--no-bar] [--drag] [--gpu] [--transp]
    [--monitor primary|secondary] [--shot out.png]
```

S1a-2 (magnification, section below): `target\debug\shell-host.exe --magnify tick [--mg-secs 10] [--mg-clip] [--mg-delay 0]
[--mg-work US] [--mg-glass --mg-cost --mg-prio 2] [--mg-load N] [--mg-backdrop] [--mg-lead MS]` (a skew of 4.17 ms is the
control); `--magnify anim` is the failed WinComp-animation approach.

Every S1a run: creates the bar and a topmost stage on the secondary monitor (the stage covers it and overhangs its left edge,
which has no neighbour; the bar is re-raised above the stage), takes the edge profile of the glass row and of a control
row above the bar, checks the pixels of the two quads, hides and shows the glass sprite. `--drag`, `--gpu`, `--transp`
add the drag, GPU and transparency phases. Windows never activate; nothing sends input or moves the mouse.
`--transp` switches "Transparency effects" off for about 10 s and restores it in the same run (`TransparencyGuard`,
restores on drop and panic). If a run is killed in that window: `Set-ItemProperty
HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize EnableTransparency 1`.

## Results

### R1 coexistence

| check | result |
|---|---|
| WinComp target first, then DComp topmost target on the same HWND | works |
| DComp first, then WinComp | works (same pixels) |
| wgpu surface from the DComp visual (`CompositionVisual`): formats, alpha | `Rgba8Unorm` and `PreMultiplied` offered; 0 wgpu errors |
| wgpu content above the glass | opaque quad exact: expected (229.5, 25.5, 25.5), seen (229, 25, 25); 50 % quad blends over the glass |
| `WS_EX_LAYERED \| WS_EX_TRANSPARENT` (alpha 255) | both trees still show: glass σ 29.5, quads unchanged |
| glass sprite hidden, wgpu content stays | glass row becomes the sharp desktop (σ 0.3); quads unchanged; shown again: σ 29.5 again. This is the refraction-mode switch of 5.4 |
| rounded clip on the glass sprite (radius 28 px) | works, anti-aliased (visible with a tint) |
| wgpu present of the visual without a `Commit` | **content never appears.** wgpu's `Visual` target calls `SetContent` and never `Commit`; the DComp device owner must `Commit()` after every `configure` |

### Blur floor σ on screen (K2)

Fit of a blurred step to the glass row (backdrop: sharp 40 | 215 edge), fit rms 0.24 to 0.32 grey levels, so the shape is
Gaussian; the 10-90 % width gives the same σ.

| glass | σ seen (px) | σ predicted from floor 29.5 and effect σ_e: sqrt(29.5² + σ_e²) |
|---|---|---|
| host backdrop brush alone | **29.5** (levels 40.0 / 215.0: no darkening) | floor |
| effect blur σ_e = 3 | 30.0 | 29.6 |
| σ_e = 10 | 31.5 (with tint 0.35: 31.5) | 31.1 |
| σ_e = 20 | 35.5 | 35.6 |
| σ_e = 40 | 49.0 | 49.7 |

DWM's host backdrop is σ ≈ 29.5 px on screen, the same as LB1's grab (≈ 30). An extra effect blur adds in quadrature, so
option B cannot get below σ 29.5: the clear end of the appearance slider is not reachable (K2 confirmed, option B is
the frosted look).

### Effect graph

- Gaussian blur node and colour matrix node both work through our own `IGraphicsEffect` objects (K6 retired: about 110
  lines, `windows-rs` `#[implement]`).
- Veil as `blur -> ColorMatrix` (`(1 - a) B + a slope luma(B) + a base`, matrix rows = input r, g, b, a, 5th row =
  offset): with a 0.25, slope 0.5, base 0.1 the 40 | 215 plateaus come out 40.9 | 194.0, predicted 41 | 194. Exact.
- **The look doc's arithmetic composite with the same blur node on both inputs does not work**: composition refuses
  it ("Non-tree shaped effect graph", 0x80070057). Every node may have one parent. The luma term is linear in the blur's
  colour, so one colour matrix after one blur replaces it (and saturation fits the same matrix). `docs/liquid-glass-look.md`
  "What maps to the effect graph" and shell-design 5.2 should say so.
- Properties as `IPropertyValue`: blur `f32`, `u32` optimisation (1), `u32` border mode (1, hard); colour matrix
  `f32[20]` (`PropertyValue::CreateSingleArray`), `u32` alpha mode (1 premultiplied), `bool` clamp.

### Refresh while a window drags behind (scripted `SetWindowPos`, one `DwmFlush` per step)

Each sample grabs the glass row and a sharp control row above the bar in one BitBlt (4 ms). The control shows where the
stage really is; the glass shows where DWM's host backdrop thinks it is.

| drag | samples/s | control moved on | glass moved on | glass updates/s | lag behind control, ms (median / p95 / max) |
|---|---|---|---|---|---|
| 2 px/step, free running | 134 | 119 of 119 | 31 | **35** | 9.0 / 21.9 / 23.3 |
| 6 px/step, free running | 133 | 59 of 59 | 16 | 35 | 7.9 / 21.9 / 22.4 |
| 3 px/step at 60 Hz | 63 | 89 of 89 | 45 | **31** | 0 / 17.8 / 18.4 |
| 4 px/step at 30 Hz | 31 | 44 of 44 | 44 | 30 | 0 / 2.0 / 2.2 |
| blur 10 + tint, 2 px/step (first version of the test, two BitBlts per sample) | 79 | 119 of 119 | 49 of 119 in 1.52 s | 32 | 0.8 / 1.8 / 2.3 steps of 12.6 ms = about 10 / 23 / 29 |

The host backdrop refreshes at **about 31 to 35 Hz** (a 28 to 32 ms period) whatever the compositor rate (240 Hz here),
as LB1 saw. A drag at 30 Hz is followed one to one; faster drags show a stepped glass that is up to about 23 ms stale.
The effect graph does not change it.

### Transparency effects off

| step | result |
|---|---|
| `EnableTransparency` 0 + `WM_SETTINGCHANGE` ("ImmersiveColorSet") broadcast | `UISettings.AdvancedEffectsEnabled` true -> false, `AdvancedEffectsEnabledChanged` fired (handler runs on a thread-pool thread) |
| host backdrop brush alone, +0.8 s and +3.8 s | **unchanged: still the σ 29.5 blur** (no fallback) |
| blur 10 + tint, +0.8 s and +3.8 s | unchanged (σ 31.5) |
| colour brush (0.30, 0.32, 0.36, 0.85) set on the glass sprite by us | works, wgpu content unchanged. Alpha < 1 lets the **sharp** desktop through: the row reads 58 .. 75 and follows the stage edge. The tint fallback must be opaque |
| restored | `EnableTransparency` 1 again (checked after every run), event fired again, glass brush back, σ 31.5 |

So DWM does not drop the host backdrop on this build when the setting is off; the shell has to react to the event
itself (the design already plans this). Energy saver: not testable (no battery).

### GPU (`dwm.exe`, `typeperf "\GPU Engine(*)\Utilization Percentage"`, 3D engines)

A bare before/after is useless here: `dwm.exe` swung between 5 % and 46 % with the owner's desktop. So the stage covers the
whole secondary monitor and the run alternates **bar shown / bar hidden** (3 rounds x 5 one-second samples each); the
difference is what the bar costs. The baseline stays about 13 % (primary monitor, animated wallpaper, never idle).

| glass | idle: dwm shown / hidden = delta (points) | drag (500 px/s on the stage): dwm shown / hidden = delta |
|---|---|---|
| host backdrop alone | 14.24 / 12.94 = +1.29; 13.53 / 12.91 = +0.63 (second run) | 17.59 / 17.51 = +0.08; 17.75 / 17.26 = +0.49 |
| blur 10 + tint | 14.19 / 12.84 = +1.35 | 18.02 / 17.73 = +0.29 |
| blur 10 + colour matrix veil | 14.23 / 12.72 = +1.50 | 17.85 / 17.67 = +0.18 |

Reading: the bar costs `dwm.exe` about +0.6 to +1.5 points while the desktop composes anyway and +0.1 to +0.5 during a
drag (the two plain runs differ by 0.7, so the resolution is about half a point; the effects add at most another point).
This process: 0.00 % 3D in every phase, one frame presented in the whole run (idle = 0 frames, as designed). What a
truly static desktop costs is not measured: the animated wallpaper keeps DWM composing on this machine.

## S1a-2: dock magnification (glass sprite and wgpu overlay resized together, every frame)

Question: the WinComp sprite and the wgpu overlay commit separately; can both change size and position every frame
with no visible mismatch? **Verdict: yes. Approach 1 (both updated in the same UI-thread tick) gives 0 mismatched
frames in about 22 000 captured frames when the frame tick is posted right after the compositor's tick (no half-frame
delay) and the tick's work ends within about 2.4 ms of it. Nothing more than the S1a host (R1) is needed: R2 is not
required for magnification.** Measured 2026-12-04, same machine as above (secondary monitor, 2560x1440; DWM composed
about 270 frames/s there, 3.6 ms between captured frames, not 240).

### Rig (`src/magnify.rs`, `--magnify`)

- Window 720x120, glass 79 px tall, centred, width 460 -> 600 -> 460 px as a smoothstep over 300 ms each way (period 600 ms;
  fractional widths, so edges are anti-aliased as in the product). Stage: uniform grey 215 behind the bar.
- WinComp: glass sprite (host backdrop brush) + tint sprite (opaque-ish blue) + rounded clip, all resized. DComp: wgpu
  `Scene` in Layer mode with two red 2 px hairline quads 8 px outside the sprite edges (the shape of the real overlay's
  hairlines; the real overlay-only glass item is used for the cost run).
- Ticks: `AnimClock` of `dbb_win::backdrop::anim` (the W10 recipe: compositor-clock wait, tick posted to the UI thread),
  one tick per DWM frame. Each tick sets the quads, draws and presents, updates the sprites, `RequestCommitAsync` and
  `IDCompositionDevice::Commit`.
- **Measurement of every composed frame:** WGC monitor capture (`dbb_win::backdrop::capture`, every frame, `MinUpdateInterval`
  1 ms), one row through the middle of the glass read per frame. Sprite edge = coverage of "blue minus red" (sub-pixel);
  hairline = centroid of the green darkening outside the sprite. Mismatch = (edge to line distance) minus the designed 9 px,
  per side, in px. Unit-tested on synthetic rows (0.2 px accuracy at any sub-pixel position).
- **Control that the rig can see a mismatch:** overlay deliberately drawn for a time one frame (4.17 ms) ahead: 80.7 % of
  frames at 0.5 px or more, max 1.48 px, median lead measured +4.15 ms. Two frames: 90.7 %, max 2.94 px. One frame behind:
  80.9 %, lead -4.16 ms.

### Results

All runs: 10 s of animation (about 2 700 frames) unless noted. "Bad" = a frame with an edge error of 0.5 px or more on
either side. Sprite and overlay both moved on every frame (about 2 680 of 2 690 moving frames).

| run | bad frames | worst |
|---|---|---|
| **1. same tick, tick posted at once (delay 0)**, 4 runs, 3.6 ms frames | **0 of 10 974** | 0.04 px (measurement floor) |
| same, tick delayed 0.25 frames | 1 of 10 975 | 0.51 px |
| same, tick delayed 0.5 frames (`AnimClock`'s default, "half a frame") | 38 of 10 967 (0.35 %) | 1.27 px |
| tick delay 0.75 or more | ticks halve (the pending flag drops every other frame); not usable | |
| delay 0, 16 busy threads (all cores), normal priority, 2 runs | 0 and 0 | 0.04 px |
| delay 0, 16 busy threads, UI thread highest, 2 runs | 0 and 0 | 0.04 px |
| delay 0.5, 16 busy threads, normal / above normal / highest | 24 (0.9 %) / 14 (0.5 %) / 6 (0.2 %) | 1.97 / 1.25 / 1.21 px |
| delay 0.5, order: comp first / present first / no explicit commits | 0 / 0 to 2 / 3 (per 10 s) | 1.25 px |

Time budget (delay 0, the tick's work simulated by a busy wait counted from the compositor's tick, 6 s each, ~1 620 frames
and then the real work of 0.37 ms for draw, present and the update comes on top):

| work after the compositor tick | 0 / 0.5 / 1 / 1.5 / 2 ms | 2.5 ms | 3 ms |
|---|---|---|---|
| bad frames | 0 | 1 (1.12 px) | 79 (4.9 %, worst 2.46 px) |

So DWM picks the updates up about 2.9 to 3 ms (0.8 of a 3.6 ms frame) after the compositor tick: both updates must have
been made before that. An update that crosses it shows as a one-frame offset (up to 1.5 px per side at the fastest part
of this curve). The 0.5-frame delay puts the posted tick, the wake-up and the work close to that pick-up (the delay is
2.1 ms of nominal frame time plus the work), which is why it fails now and then and why load makes it worse.

**2. WinComp keyframe + expression animation for the sprite (failed).** One looping scalar (301 linear keyframes, 600 ms)
drives `Size` and `Offset` of both sprites and the clip through expressions; the overlay is redrawn per tick for the same
time. The sprite moved on only **26 % of the frames (about 65 Hz) while the overlay moved on all**; errors reach 40 px; the
fitted time offset flips from +27 ms to -26 ms between runs, so no constant lead helps. Not pursued (approach 1 works).

**3. Wgpu content in the WinComp tree** was not tried: not needed.

**4. Fixed max-size sprite, animated clip only (`--mg-clip`):** same sync as approach 1 (delay 0: 0 and 0 bad frames in
two 10 s runs; delay 0.5: 3 and 4, worst 1.27 px), and it fixes a second finding (below).

### Backdrop under a resizing sprite (`--mg-backdrop`)

Window centred on the stage's sharp dark | light step, no tint: the blurred step's 50 % crossing, per frame, should stay at
the split. Static sprite (control, frames forced by the hairlines): 359.50 in every one of 1 624 frames, spread 0. Sprite
resized and moved per frame (approach 1): median 359.75, range 358.2 to 361.3; **146 of 1 624 frames more than 0.5 px away,
50 more than 1 px, none more than 2 px**: the host backdrop's content swims up to about 1.7 px while the sprite's offset
changes. Clip only (approach 4): range 359.25 to 360.17, **0 frames more than 0.5 px**. Behind a σ 30 px blur this is
small (a 2.3 grey levels per px slope on this worst-case sharp step), so approach 1 is acceptable; the clip is cleaner.

### Cost (debug build, `--mg-glass --mg-cost --mg-prio 2`, real overlay-only glass item 79 px tall in the scene, 4 s, 2 rounds)

| | approach 1 (resize sprites) | approach 4 (clip only) |
|---|---|---|
| UI-thread tick, mean / p95 / max | 372 / 461 / 1 377 us | 372 / 449 / 2 390 us |
| of which draw + present + DComp commit | 344 us | 346 us |
| of which WinComp update + `RequestCommitAsync` | 18 us (5 property sets) | 16 us (2 property sets) |
| this process CPU while animating (280 ticks/s) | 11.9 % of one core | 11.3 % of one core |
| this process GPU 3D | 0 -> 1.87 % | 0 -> 1.87 % |
| `dwm.exe` 3D, idle bar -> animating | 14.10 -> 17.57 % (+3.5 points) | 14.77 -> 18.12 % (+3.4 points) |

The CPU is a debug build of the spike (dependencies at opt-level 1): an upper bound, nothing measured in release. The `dwm.exe`
baseline is the animated wallpaper of the owner's primary monitor (never idle); the difference is the animation.

### What W3, W10 and W7a must do

1. **W10 frame clock: post the tick at once after the compositor tick (delay 0 to 0.25 frames), not at half a frame.**
   The half-frame delay of the backdrop clock was for the mirror's thumbnail jitter; for glass + overlay it costs 0.35 % of
   frames with a 1.3 px offset. Take the frame time from the measured clock ticks, not from `refresh_hz` (240 vs about 270
   here). Keep the clock thread HIGHEST as it is.
2. **W7a tick work**: everything that decides this frame's positions (cursor -> scales -> widths) is computed from the
   tick's time stamp; both updates (overlay `Scene` change + present, sprite or clip update) must be made within about 2.4 ms
   after the tick at 270 Hz (0.7 of the frame; at 60 Hz the frame is 16.7 ms, the deadline is a fraction of the frame, not
   verified). Layout and text shaping happen before the tick (on the hover, not per frame); the tick only sets numbers.
3. **Order in a tick**: set quads/glass, draw + present, then WinComp update + commit, then `DComp::Commit`. Order does not
   matter (comp first gave 0 bad frames as well); explicit commits cost about 10 us; the one run without them had 3 bad
   frames against 0 to 2 with them (not distinguishable), so keep them.
4. **W3 `dbb_win::comp`**: add `set_rect(x, y, w, h)` for sprites and clip, and a clip-only mode. Prefer **clip-only** for the
   dock: sprites and window at the widest magnified size, the shared geometric clip's `Offset` and `Size` per frame (2
   property sets, backdrop does not swim). The tint sprite shares the clip.
5. **Do not drive the sprite with WinComp animations/expressions** for magnification (approach 2): it updates at about 65 Hz.
6. The swap chain keeps one size (the window's widest state); magnification redraws the overlay in it. The wgpu `Present`
   path and the WinComp property updates on one UI thread land in the same DWM frame without any cross-compositor
   primitive.
7. **Not tested**: a 60 Hz monitor, the product's overlay content (many icon quads; only two hairlines for the sync
   measurement, the real glass item for the cost), several bars at once, the real host backdrop under an arbitrary
   wallpaper while moving (only the sharp step), release-build CPU.

## What W3 (`dbb_win::comp`) must contain

1. **Thread setup** (once, UI thread): `RoInitialize(RO_INIT_SINGLETHREADED)` (ignore `S_FALSE`),
   `CreateDispatcherQueueController(DQTYPE_THREAD_CURRENT, DQTAT_COM_NONE)`, then `Compositor::new()`. Keep the
   controller alive.
2. **Window flags**: `WS_EX_NOREDIRECTIONBITMAP` and `DWMWA_USE_HOSTBACKDROPBRUSH = 17` before the first frame. Layered +
   transparent windows are fine.
3. **Targets**: `ICompositorDesktopInterop::CreateDesktopWindowTarget(hwnd, false)`; the shell's own DComp device with
   `CreateTargetForHwnd(hwnd, true)`; either order works.
4. **Surface from a visual** in `dbb_win::surface`: `create_surface_unsafe(SurfaceTargetUnsafe::CompositionVisual(visual.as_raw()))`
   on an instance with the DX12 backend; adapter `compatible_surface`; configure `Rgba8Unorm` + `PreMultiplied`; **then
   `IDCompositionDevice::Commit()` after the first `configure` and after every reconfigure (resize, `Lost`)**; `Scene`
   in `SceneOutput::Layer`. The DComp device, target and visual must outlive the surface.
5. **Glass sprite builder** from `GlassParams` as a pure, unit-tested mapping to: sprite size and offset, rounded
   `CompositionGeometricClip` (one clip object can serve the glass and tint sprites), blur σ_e (target σ minus the floor,
   in quadrature: σ_e = sqrt(σ² − 29.5²), zero below 29.5), saturation and veil as **one colour matrix after one blur**.
   Effect graphs must be trees. The effect nodes are `IGraphicsEffect` + `IGraphicsEffectSource` +
   `IGraphicsEffectD2D1Interop` on one object (`src/effect.rs` is the working version, `GetNamedPropertyMapping` may
   return `E_INVALIDARG` while nothing is animated; animating parameters needs real named mappings, not tried).
6. **Tint fallback**: an opaque `CompositionColorBrush` on the glass sprite (alpha < 1 leaks the sharp desktop). Switch
   to it on `UISettings.AdvancedEffectsEnabledChanged` (also when it starts false), back when it turns true; DWM does not
   do it. `ColorValuesChanged` for the scheme in option B (not tried here).
7. **Sprite visibility** (`SetIsVisible`) is the refraction switch; the wgpu content is unaffected.
8. **Expectations to document**: floor σ 29.5 px, host backdrop refresh about 31 to 35 Hz, up to about 23 ms stale
   during fast drags; no readback of the backdrop.
9. Cargo: `windows` features `Graphics_Effects`, `UI_ViewManagement`, `Win32_Graphics_DirectComposition`,
   `Win32_System_WinRT_Graphics_Direct2D` (already in the root manifest); `windows-core` and `windows-numerics` as
   workspace dependencies (`#[implement]` and `Vector2` need them by name).

## Not tried

R2 (own swap chain in the WinComp tree), a DPI scale other than the secondary monitor's, several bars or monitors,
resize, device lost, fullscreen hand-over, energy saver, HDR, input on the two-target window, `Scene` with a 1x1 dummy
backdrop (the dummy here is window-sized; the scene's canvas is the backdrop's size), the overlay-only glass variant, a
truly idle GPU baseline.
