> Shelved 2026-12-06 by the owner: the glass app was removed; this doc is kept for reference.

# Glass settings app (second settings window)

Owner (2026-12-06): "the settings page should also switch between the glass modes to render its background + implement
the glass look into the ui elements too (make it a second settings app so we can revert to the base one if it doesn't
look good)".

Status: design, not built. Background: `visual-design.md` Â§3, Â§5; `shell-design.md` Â§5 (option B, refraction, popups);
`settings-presets.md` Â§2.10â€“2.11; `live-backdrop.md`; `docs/qa/m2-results.md`.

## 1. Recommendation

- **A second binary in `dbb-settings`**, `dbb-settings-glass.exe`. The window-side code moves from the bin's module tree
  into the library, behind `#[cfg(windows)]`. Both mains call `dbb_settings::app::run(Flavor)`. Only the window
  (background, composition, refraction) and the paint of surfaces differ. Model, rows, pages, presets, actions,
  dropdown logic and scrolling are shared. Nothing is copied.
- **Choice of app:** new key `settings_app = "classic" | "glass"` (default `classic`), not part of presets. Every
  "Settingsâ€¦" launch in the shell opens the chosen exe. An Advanced row sets the key, and an "Open the other one" button
  starts the other app. The two apps can run side by side for comparison. Reverting means setting the key back to
  `classic`.
- **Background:** the body is a glass piece filling the window. In option B it is the DWM host-backdrop sprite that
  today's window has, now with the full `glass.*` look. In refraction it is a flat `dbb-glass` piece over a
  `ThumbnailMirror` capture of what lies behind the window. It follows `glass.mode` live, using the shell's mode machine
  (moved to `dbb-win`).
- **UI elements:** egui keeps the layout, the input, the text and every small fill. `dbb-glass` draws the larger
  surfaces as glass pieces under egui: the sidebar pane, the cards, the open dropdown list, and a lens on the pressed
  toggle or slider thumb. These pieces are drawn into a cached "glass layer" texture. Each present blits that layer and
  then draws egui on top.
- **Cost:** an input frame never runs glass passes. A backdrop frame never runs the egui UI; it replays the cached egui
  primitives. At idle in option B there are 0 frames and 0 timers, the same as the classic app. At idle in refraction
  there are 0 presents, and the wake-ups are those of one capture source.

## 2. Requirements and constraints found

| # | Requirement | Source |
|---|---|---|
| R1 | Second app; the classic app stays as it is and stays runnable; reverting is cheap | owner |
| R2 | The window background follows `glass.mode` (option B / refraction) live | owner |
| R3 | Glass look on the UI elements, in the shell's language (radii, plates, ink, accent) | owner, `visual-design.md` Â§3â€“4 |
| R4 | Model, rows and presets are never duplicated | brief |
| R5 | Event driven: no idle repaints, no polling; capture frames repaint only the background | AGENTS.md "Performance first" |
| R6 | No capture while minimised or hidden | brief |
| R7 | Files â‰¤ 500 non-blank lines, functions â‰¤ 80 (tests â‰¤ 120), tests in sibling files, no dead code | AGENTS.md "Code size" |
| R8 | Clean room: no Seelen UI code; only our docs and Microsoft's | AGENTS.md |
| R9 | The settings window must open even when glass cannot (it is where a broken look is fixed) | `gfx.rs` module docs |
| R10 | Windows' "Transparency effects" off, high contrast and energy saver give option B or the tint, as for the bars | `shell-design.md` Â§5.2, Â§5.3 |
| R11 | A popup's capture never shows our own glass; our *other* processes are ordinary windows | `shell-design.md` Â§5.3 |
| R12 | Each capture session leaks about 0.56 MB of GPU memory inside Windows; a new size needs a new session | `shell-design.md` Â§5.3 "Cost" |

What exists today:

- `dbb-settings` is a winit + egui + egui-wgpu window. `gfx.rs` already builds the option B recipe: a WinComp target
  with one host-backdrop `GlassSprite` over the client area, plus a DComp topmost `OverlayTarget` whose visual holds the
  wgpu swap chain that egui draws into (premultiplied, transparent clear). There is no native frame, and the shadow is
  a separate layered window (`shadow_win.rs`). The sprite uses `glass_look(appearance, light)` with default
  `GlassParams`; the other `glass.*` keys are ignored.
- The lib (`lib.rs`) holds only the pure parts: `model`, `page`, `pins`, `presets`, `rows`. Everything else (`app`,
  `ui`, `gfx`, `preview`, `wallpaper`, `watch`, `single`, `os`, `clipboard`, `logger`, `shadow_win`) belongs to the
  binary. A second binary therefore cannot share it today.
- `dbb-shell`'s `GlassWindow` (`glass_window/**`) is bound to the shell: its window pair, `crate::msgs`, the popup pool.
  The settings app cannot reuse it. Two of its parts are pure and depend only on `dbb-glass` and `dbb-win`:
  `look.rs` (Look â†’ `GlassParams`, `sprite_look`, `overlay_params`, `glass_params`, `flat_glass_params`) and `mode.rs`
  (the option B â†” refraction state machine, `std` only).
- `dbb_win::backdrop::ThumbnailMirror` (`start_async`, `poll_start`, `set_region`, `take`, `suspend`, `resume`,
  `glass_raised`, `stop_in_background`), `SourceContext`, `MirrorOptions::skip_own_process`, `GpuHandles { device }`,
  `FrameCap` and the shared hook hub are public. `dbb_glass::Scene` supports `SceneOutput::Layer { origin, size }`, so
  the canvas (the size of the backdrop texture) can be larger than the window. It also supports `set_reads_backdrop`,
  `reserve_glass` and overlay-only glass (`GlassParams::overlay`).
- Every launch of the settings window goes through `dbb-shell` `menus/pick.rs` `launch_settings(page)`: the dbb menu's
  "Settingsâ€¦" and "Appearanceâ€¦" and the empty-dock "Dock settingsâ€¦". The guard `dbb.exe` has no settings entry.
- `Model::flush` writes with `dbb_config::update`, which reads the file again and writes only the queued keys. Two
  settings apps open at once therefore do not overwrite each other's keys.

## 3. Decision 1: how it ships

| Option | Cost | Risk | Rules out |
|---|---|---|---|
| **A. Second `[[bin]]` in `dbb-settings`** (chosen) | One pure move (window modules into the lib) and one new module `glass/` | The move touches every window file's `use` lines once | Nothing: the glass parts stay in one folder and can be deleted |
| B. New crate `dbb-settings-glass` | The same move is still needed (the shared code must live in a lib), plus a crate, a workspace entry and a second `Cargo.toml` | Two crates to keep in step | â€” |
| C. One exe with a `--glass` flavor | Smallest | The owner asked for a second app; one single-instance key per flavor is still needed | A separate exe to delete or ship |

**Chosen: A.**

- `Cargo.toml` gains `[[bin]] name = "dbb-settings-glass", path = "src/bin/glass.rs"`.
- `src/main.rs` and `src/bin/glass.rs` are thin. Each one parses the arguments and calls
  `dbb_settings::app::run(Flavor::Classic | Flavor::Glass, args)`.
- The window modules move into the lib at the **same file paths** and are declared in `lib.rs` with
  `#[cfg(windows)]`. `crate::ui`, `crate::gfx` and the other paths stay valid. Only `use dbb_settings::â€¦` becomes
  `use crate::â€¦`.
- The lib's module doc changes: "pure parts plus, on Windows, the window".
- Glass-only code lives in `src/glass/` (lib, `#[cfg(windows)]`).

**Per-flavor identity.** The two apps can be open at the same time, so the owner can compare them:

| | classic | glass |
|---|---|---|
| exe | `dbb-settings.exe` | `dbb-settings-glass.exe` |
| window class | `DesktopButBetter.Settings` | `DesktopButBetter.SettingsGlass` |
| single-instance mutex | `Local\desktop-but-better.settings` | `Local\desktop-but-better.settings-glass` |
| title | `dbb Settings` | `dbb Settings` (identical; the taskbar entry is not ours to style) |
| log file | as today | own name (`settings-glass`) so the two logs do not interleave |
| version resource | "dbb settings" | "dbb settings (glass)" through `cargo:rustc-link-arg-bin=dbb-settings-glass=â€¦` in `build.rs` |

`single.rs` and `gfx::CLASS_NAME` take these values from the `Flavor` (`Flavor::class_name()`, `Flavor::mutex()`).

**Which app opens.**

- **Key:** `settings_app`, a choice `SettingsApp { Classic = "classic", Glass = "glass" }`, default `classic`. It is a
  top-level key like `start_at_signin`.
  - It is machine-local and **not in presets**: add it to the never-in-presets list in `dbb-config`
    `preset/keys.rs`, next to `glass.mode`.
- **Shell:** `launch_settings(page)` becomes `launch_settings(page, app)`, with the app taken from the shell's current
  `Settings`. A pure `settings_exe(current, app)` returns `dbb-settings.exe` or `dbb-settings-glass.exe`. When the glass
  exe is missing, the shell starts the classic one and logs a warning.
  - `actions/force_quit.rs` lists `dbb-settings-glass.exe` too.
- **Advanced page:** both apps get the same rows through the shared table.
  - Row "Settings window", choice Classic / Glass. Hint: "Used the next time Settings opens."
  - A button "Open the other settings window". It starts the sibling exe with `--page advanced`, through the existing
    `os` helpers that find `dbb.exe` next to us.
- **No new dbb menu row.** The menu stays short, and the Advanced button covers the comparison.

## 4. Decision 2: window background in both glass modes

### 4.1 Layers of the glass window

```
settings window (winit HWND, no redirection bitmap, no native frame)            shadow window (unchanged, shadow_win.rs)
  WinComp target, non-topmost
    body GlassSprite (host backdrop, rect = client, radius 14 pt)   visible in option B; hidden one compositor frame
                                                                     after the first refraction present (shell 5.4)
  DComp target, topmost: OverlayTarget visual -> wgpu swap chain (premultiplied)
    each present:  1. the glass layer texture (cached), as egui's bottom textured quad (P4: the swap chain allows no copy)
                   2. egui primitives (fresh on a UI frame, replayed on a backdrop frame)
glass layer texture (window size, FORMAT, premultiplied): drawn by one dbb_glass::Scene in Layer mode,
  only when the scene is dirty
```

- **Option B.**
  - The body is the DWM sprite. Its `GlassLook` comes from the moved `look::sprite_look` and the full `Look`: appearance,
    scheme, opacity, edge dark, blur, transparency paint. Today's window uses only appearance and scheme.
  - The scene holds **overlay-only** glass items (`overlay_params`) for the pieces of Â§5. They give rim, dark line,
    film and shadow.
  - The scene's backdrop texture is never read. It only sets the canvas size (Â§4.3).
- **Refraction.**
  - The scene holds a **flat** body piece (`flat_glass_params`, room = `grow`) that fills the window. The other pieces
    are full glass (`glass_params`, `reserve_glass` at their size).
  - Frames of the capture source are copied into the canvas texture. The sprite is hidden after the hand-over.
- **Opaque fallback (R9).** When the glass setup fails, the glass app opens through the same `gfx::open_plain` as
  classic. The skin falls back to flat fills (Â§5.4), and no source is ever started.
- **Window outline:** the body is flat and has no rim, so the outline stays today's egui hairline. It is one physical
  pixel at radius 14, ink of the opposite family (white on dark glass, black on light), Î± 0.16 dark and 0.12 light,
  like the top bar strip's line.

### 4.2 The mode machine and the source

**Prerequisite (P0):** `dbb-shell` `glass_window/look.rs` and `glass_window/mode.rs` move, with their tests, to
`dbb-glass` as `dbb_glass::{look, mode}` (as built: both are pure and `dbb-glass` is already a dependency of the shell and the settings app). The shell keeps its paths through `pub use`. It is a pure move with the
same test names. `preview.rs`'s copy of `pill_params` may switch to it later; that is not part of this plan.

The glass app's `glass/refraction.rs` drives one `mode::Machine` with these `Inputs`:

| Input | From |
|---|---|
| `setting` | `settings.glass.mode == Refraction`, followed live through the existing file watch and reload |
| `has_glass` | always true (the body) |
| `env_ok` | transparency effects on (`SystemWatch`), not high contrast (`SPI_GETHIGHCONTRAST` at start and on `WM_SETTINGCHANGE`), energy saver off (`RegisterPowerSettingNotification(GUID_POWER_SAVING_STATUS)` on the window, `WM_POWERBROADCAST`), the window area at most the cap below |
| `fullscreen` (= paused) | minimised, hidden, or inside a move/size loop (Â§4.4) |
| `ready` | the glass layer and scene exist and the monitor is known |

Its actions map onto `ThumbnailMirror`:

- **Start.** Start the source with a `SourceContext`:
  - `monitor`: the window's monitor.
  - `glass_hwnd`: the settings HWND.
  - `own_windows`: that HWND.
  - `hide`: `Cloak`.
  - `wake`: `Wake::new(â€¦)`. It sets an `AtomicBool`. Only the first set sends `UserEvent::Backdrop` through the
    `EventLoopProxy`, so wake-ups coalesce. The event clears the flag.
  - `gpu`: `Some(GpuHandles { device })` from the settings `LayerDevice`.
  - `options`: `MirrorOptions { skip_own_process: true, ..default }`. This drops our own shadow window and our own
    dropdowns. The bars of `dbb-shell` are another process and do show, as R11 says.
- **Adopt.** On `UserEvent::Backdrop`: `poll_start` while a job runs, then `take` the frame. Throttle with
  `FrameCap(60)`; its one deadline goes into `Running::due()`, which drives `ControlFlow::WaitUntil` as today.
- **Hand over.** First frame â†’ upload it, draw the scene as full glass, present with `Mailbox`
  (`choose_present_mode`, fallback `AutoVsync`). One compositor frame later, hide the sprite and commit. This follows
  `shell-design.md` Â§5.4: both are shown for one frame at worst, never neither. Back to B is the same in reverse: show
  the sprite, then one compositor frame later switch to overlay items and `AutoVsync`.
- **Failure.** No first frame within 2 s, device lost or capture closed (`SourceCounters::is_closed`) â†’ option B.
  Retry triggers: a setting change, a restore from minimised, a display change (`UserEvent::DesktopChanged`, which
  exists already), an unlock.
- **Stop.** `stop_in_background()`. The join handle is kept and joined at exit with a 1 s limit, like the shell's
  `join_source_stops`.
- **Scheme `auto` in refraction.**
  - Measure the mean luma of the backdrop under the body: blit the body's rect of the canvas into a 64 Ã— 48 texture,
    copy it to a mapped buffer, `map_async`, and read it at most 4 times a second (`LUMA_FPS`), only after a new frame.
  - Feed `dbb_glass::SchemeState` for the hysteresis and the 16 ms-step cross-fade.
  - The palette (Â§5.3) is interpolated with the same value. The first hand-over waits for the first luma, as in the
    shell.
- **Option B scheme:** as today, `is_dark(glass.scheme, Windows app theme)`.

### 4.3 Canvas and region

- **Region** = window rect grown by `grow` on every side. `grow` = max(blur reach of the body, `PLATE_TRIM` + the
  largest plate margin), rounded up to 8 px. `PLATE_TRIM` = the plate radius + 2 px at least; see "Checked in P4"
  below for the rule P4 uses.
- **Canvas** = region size in refraction. In option B it is the window grown by the same `grow` (a never-written
  texture that only sets the canvas size). The layer sits at `origin = (grow, grow)`.
- **Plate trim.** A plate rect `R` is cut to `R âˆ© window.grown(PLATE_TRIM)`. That keeps its draw rect inside the canvas
  (the scene refuses one outside it). The cut edge lies at least radius + 2 px outside the window, and the layer crops
  to the window, so the cut never shows. A plate wholly outside `window.grown(PLATE_TRIM)` is not in the scene. Cards
  therefore scroll under the window edge exactly as egui clips them today.
  - **Checked in P4** (`glass/layer/tests.rs`, `a_cut_card_is_shaded_like_the_whole_card`, headless GPU): the glow
    terms depend only on the distance to the edge, but the glow width, the shadow reach, the lens and the blur are
    fractions of the piece's *shorter side* (`GlassParams::resolve`). A cut card whose height is cut below its width
    changed all of them while it scrolled, and the cut edge's own glow (`exp(-depth / width)`) leaked up to 5 levels into
    the window at a 16 px trim. The rule is therefore, in `glass/pieces.rs`: (1) the size-relative fields of the cut
    piece are scaled by `shorter(whole) / shorter(cut)`, so they resolve to the pixels of the whole piece (`pinned`);
    (2) the trim is per piece, `max(radius + 2, 3.6 × glow width)` up to a cap of 48 pt (`trim_of`), and `grow` is the cap
    plus 24 pt of shadow room; (3) every piece's shadow is fitted to that fixed room, so the shading never depends on the
    scroll position. With the rule a cut card equals the whole card to within one level.
- **Size buckets (R12).** In refraction the region's size is rounded up to a whole 128 px (as the popups do). A small
  resize then keeps its capture session. The canvas, the layer and the swap chain keep the exact window size; only the
  region and the canvas grow.

### 4.4 Move, resize, cover, minimise, hide

| Event | What happens | Why |
|---|---|---|
| Move (title-strip drag, `drag_window`) | The move loop (`WM_ENTERSIZEMOVE` â€¦ `WM_EXITSIZEMOVE`) is treated as paused: show B, `suspend`. At the exit, `set_region` and `resume` (a settle job and one `DwmFlush`, no new session) | A capture that follows a moving window lags by a frame or two, and the glass would swim. The dock's slide pauses its source for the same reason. [U: owner taste; the alternative is to stay live with `set_region` on every `WindowEvent::Moved`] |
| Resize (edge drag) | The same loop pauses. At the exit: the same bucket â†’ resume; a new bucket â†’ a new session (one per finished resize, not one per step) | R12 |
| Snap, maximise, keyboard move | No loop messages: `WindowEvent::Moved` / `Resized` â†’ `set_region`, plus a `region_resized` hand-over when the bucket changed | |
| Window area above 4 Mpx (for example maximised on a 4K monitor) | **No cap** (owner, 2026-12-06: "no limit"): refraction stays on at any size; log the region size once at info | Ring of 4 slots Ã— 33 MB at 4K: accepted |
| Covered by other windows | No change: the source keeps running and frames still come when something behind changes | Full occlusion has no cheap signal. The cost equals a pinned popover's. |
| Minimised (`WM_SIZE` `SIZE_MINIMIZED`) or hidden (`WM_SHOWWINDOW` false) | Paused: `suspend` (thumbnails dropped, hooks off, mirror at 1 px, no frames). Restore â†’ `resume` | R6 |
| Activation or z-order change (`WM_WINDOWPOSCHANGED` without `SWP_NOZORDER`) | `source.glass_raised()`, so the mirror sits directly under the window again | The settings window is not topmost, and every activation re-stacks it |
| Another virtual desktop (cloaked) | Not handled | [U]: no cheap event, same cost as covered |
| Close | `stop_in_background`, then join at exit | |

The winit message hook only sees posted messages, and the shadow subclass in `shadow_win.rs` (494 lines) is full. So
the glass app adds `glass/hooks.rs`, its **own window subclass** installed after the shadow's. It forwards these
messages as `UserEvent`s and never consumes one:

- `WM_ENTERSIZEMOVE`, `WM_EXITSIZEMOVE`;
- `WM_SIZE` (minimise);
- `WM_SHOWWINDOW`;
- `WM_WINDOWPOSCHANGED` with a z-order change;
- `WM_SETTINGCHANGE`;
- `WM_POWERBROADCAST`.

`ShadowWindow`'s `Drop` already copes with a subclass installed over its own.

### 4.5 Cost (estimates [U] until P7 measures them)

Window 880 Ã— 640 pt at 150 % = 1320 Ã— 960 px. With `grow` â‰ˆ 48 and the 128 bucket, the region is 1408 Ã— 1152 px
(1.6 Mpx).

| Item | Option B | Refraction |
|---|---|---|
| Capture ring (4 slots BGRA) | â€” | â‰ˆ 26 MB GPU |
| Canvas / backdrop texture | â‰ˆ 6.5 MB (never written) | â‰ˆ 6.5 MB |
| Glass layer texture (window) | â‰ˆ 5 MB | â‰ˆ 5 MB |
| Blur chains (body plus â‰¤ 8 plates, decimated) | none (overlay) | a few MB |
| Threads | none extra | tracker, hook hub, capture worker; capture device driver thread wakes 72/s (m2 finding 3) |
| GPU per backdrop frame | â€” | body blur + glass pass, plus one blur chain and pass for each visible plate (â‰ˆ 30 passes over about 1.6 window areas at Â¼â€“â…› resolution); estimate under 1.5 ms on the owner's GPU |
| DWM | host backdrop for one sprite (as today) | one full-window layer per present; LB4 A5 measured +2.8 points for a 200 % top bar under motion, and this window is about 6Ã— its area |

Measured for the bars and not here: refraction for the dock cost +17 MB GPU and +22.6 MB private memory
(`m2-results.md`). Everything is freed when the window closes, because the process ends. If P7 shows the cost under
motion is too high, the knob is a 30 fps cap for this window (`FrameCap(30)` and `capture_interval_100ns` = 1/30 s); no
redesign is needed.

## 5. Decision 3: glass UI elements

### 5.1 How egui and `dbb-glass` share the work

| Option | Cost | Verdict |
|---|---|---|
| **Seam: egui lays out, takes input and paints text and small fills; widgets report their surfaces as *plates*; `dbb-glass` draws the plates as glass under egui** | A `Surface` role API in the shared widgets; classic paints exactly what it paints today | **Chosen** |
| Custom egui painter (glass in an egui paint callback per widget) | egui callbacks cannot read what is under them, and every widget would carry GPU state | Rejected |
| Every control a glass piece (toggle tracks, pills, buttons) | 30 to 60 glass items on a page: too many passes per backdrop frame, and small pieces look like noise | Rejected |

**The seam.**

- `theme::Palette` gains `surface: Surface` (`Classic | Glass`). Palette is `Copy` and already reaches every widget, so
  no signature changes.
- New `ui/skin.rs` has `fill(ui, pal, rect, radius, Role)`:
  - **`Classic`** paints `rect_filled` with the same colour the call site paints today. The classic look is unchanged
    by construction.
  - **`Glass`** pushes `Plate { rect, radius, role }` into a per-frame collector in egui temp data. It then paints the
    role's veil (Â§5.3) as an egui rect.
- Fills that egui's `Frame` paints itself (the card) take a `Shape::Noop` placeholder (`painter.add`) before the frame
  and `painter.set` it afterwards with the frame's rect. That stays the same fill in classic.

**The frame.**

1. `Running::render` runs the UI.
2. It takes the plates and turns them, in points Ã— `pixels_per_point`, into scene items by slot (`glass/layer.rs`,
   `sync`).
3. Equal plates leave the scene untouched (`prepare` = false), and the glass layer is not drawn again.

| Plate role | Glass piece | z | Reads | Count |
|---|---|---|---|---|
| Body | flat (refraction only; the sprite in B) | 0 | backdrop | 1 |
| `Sidebar` | normal glass (rim, dark line, film) | 10 | backdrop (`set_reads_backdrop`) | 1 |
| `Card` | normal glass | 20 | backdrop | the visible ones, at most 8 (more: the farthest from the viewport centre fall back to their veil only) |
| `Hero` (the preset import preview card, the Appearance preview card) | normal glass, stronger veil | 30 | backdrop | 0â€“1 |
| `Popup` (the open dropdown list) | normal glass with shadow, the menu look | 40 | **the composite** (dependent: it refracts the cards under it) | 0â€“1 |
| `Lens` (the pressed toggle knob or slider thumb) | small normal glass, lens on | 50 | the composite | 0â€“1, only while pressed |

Everything else stays egui on top: text, glyphs, the hover and pressed plates, toggle tracks, slider tracks and fills,
pills, buttons, text fields, focus rings, row separators, the scroll bar, the window buttons and the preview image.

### 5.2 Mockup (points at 100 %, window 880 Ã— 640, min 640 Ã— 480 as today)

```
â”Œâ”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€ r14 â”
â”‚ â”Œ sidebar plate r12 â”  Appearance                                                       â”€  âœ•     â”‚ â† window buttons 30Ã—24,
â”‚ â”‚ dbb settings      â”‚  status line                                                              â”‚   top 10, right 12,
â”‚ â”‚                   â”‚                                                                           â”‚   plate r9
â”‚ â”‚ [âš™ General      ] â”‚  GLASS                                                                    â”‚ â† card title 11.5 dim
â”‚ â”‚ [â— Appearance   ] â”‚  â”Œ card plate r12 â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â” â”‚
â”‚ â”‚ [â–¢ Presets      ] â”‚  â”‚ Glass mode                                   [ Refraction   âŒ„ ]     â”‚ â”‚ â† row â‰¥ 40, pad x 14
â”‚ â”‚ [â–­ Top bar      ] â”‚  â”‚â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€ â”‚ â”‚ â† separator 1 px
â”‚ â”‚ [â–¬ Dock         ] â”‚  â”‚ Frosting                          â”€â”€â”€â”€â”€â”€â”€â”€â—â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€   0.50        â”‚ â”‚
â”‚ â”‚ [ðŸ“Œ Pinned apps ] â”‚  â”‚ Light/dark                                   [ Auto         âŒ„ ]     â”‚ â”‚
â”‚ â”‚ [ðŸ”¨ Advanced    ] â”‚  â”‚ Darkened edge                                          (â—â”â”)        â”‚ â”‚ â† toggle 38Ã—22
â”‚ â”‚ [â“˜ About        ] â”‚  â””â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€ â”˜ â”‚
â”‚ â”‚                   â”‚  PREVIEW                                                                  â”‚
â”‚ â”‚                   â”‚  â”Œ hero plate r12 â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”   â”‚
â”‚ â”‚                   â”‚  â”‚ â”Œ preview image r8, 70 high, pad 10 â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â” â”‚   â”‚
â”‚ â””â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”˜  â””â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€ â”˜ â”‚
â””â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”˜
```

| Part | Geometry | Paint |
|---|---|---|
| Window | radius 14 (`WINDOW_RADIUS`); shadow window as today (pad 24) | body glass; hairline 1 px, ink Î± 0.16 dark / 0.12 light |
| Sidebar plate | x 8, y 8, w 168, h = H âˆ’ 16, radius 12 [U: taste; the concentric 6 looks square] | glass plus veil: dark white Î± 0.04, light white Î± 0.20 |
| Sidebar title | "dbb settings", bold 14, left 14 in the plate, centre y 28 | ink Î± 0.92 |
| Sidebar rows | from y 56, h 34 (`ROW_H`), inset 6 in the plate (menu `PAD`), gap 2, radius 9 (menu `ROW_RADIUS`); glyph 16 at x + 14; label at x + 38, 13 regular, semibold when selected | hover: plate ink 0.17 white (dark) / 0.11 black (light); selected: the pressed plate (Ã— 1.6), or with `accent.highlights` the accent at Î± 1 and `on_accent` ink; focus: 1.5 px accent ring |
| Content column | x from 176 + 28, max width 680, right pad 28; title bold 20 at y 22 (as today) | text ink Î± 0.92, status dim Î± 0.55 or danger |
| Card | radius 12 (classic 10), pad x 14, rows â‰¥ 40, gap 14, title 11.5 dim above it | glass plus veil: dark white Î± 0.06, light white Î± 0.35 [U: taste]; separators inset 14, ink Î± 0.16 / 0.12 |
| Toggle | track 38 Ã— 22, pill; knob 18 with a 1 px soft shadow | off: ink Î± 0.22 / 0.16; on: accent; knob white. Pressed: **Lens** 28 Ã— 22 pill over the knob's place (glass, lens on), back to the knob on release (egui `animate_bool`, 120 ms, repaints only during it) |
| Slider | track 4 high, pill; fill accent; thumb 16 round | track ink Î± 0.22 / 0.16. Pressed: Lens 26 Ã— 18 over the thumb |
| Dropdown pill | h 24, radius 8, pad x 10, chevron 12 dim | rest: ink Î± 0.10 / white Î± 0.55 (light); hover Ã— 1.6 |
| Dropdown list | the shell's menu: radius 14, `PAD` 6, rows h 28, row radius 9, â‰¥ the pill's width, 8 from the window edge (`POPUP_EDGE`) | Popup glass with shadow; hover plate as the sidebar's; the chosen row has a check glyph |
| Buttons | h 26, radius 9, pad x 12 | neutral: ink Î± 0.10 / 0.07 plus a 1 px line Î± 0.16 / 0.12; hover 0.17 / 0.11; pressed Ã— 1.6. Primary (Apply, Save): accent fill, `on_accent` ink. Danger: danger text; hover danger Î± 0.45 (as the close button) |
| Text field | h 26, radius 8, pad x 8 | dark black Î± 0.25, light white Î± 0.70; focus ring 1.5 px accent |
| Window buttons | as today; plate radius 9 | hover: plate ink; close: danger Î± 0.45 |
| Scroll bar | unchanged (`scrollbar.rs`) | unchanged |
| Hero card | as Card | veil dark white Î± 0.10, light white Î± 0.45; the import preview card adds a 1 px accent line at Î± 0.6 |

### 5.3 Ink, scheme and accent

- **Ink** is the shell's menu palette (`menu/style.rs` `palette`): white on dark glass, black on light glass.
  - Text Î± 0.92, dim (hints, card titles) Î± 0.55, disabled Î± 0.35.
  - Hover plate 0.17 / 0.11, pressed Ã— 1.6, separators Î± 0.16 / 0.12.
  - `theme::glass_palette(scheme: f32, accent, highlights)` builds a `Palette` with `surface: Glass` from these
    numbers. During a scheme cross-fade every colour is interpolated linearly by `scheme`. The egui `Theme` flips at 0.5.
  - A unit test pins the numbers to `visual-design.md` Â§4 ("0.17 white or 0.11 black, 1.6 times that pressed").
- **Accent:** `accent.color` is resolved as the shell resolves it:
  - `default` is #3D7BFF;
  - `system` is `SystemWatch::accent()`;
  - `rgb` is the given colour.
  - Ink on the accent: white under luma 0.6, else near-black.
  - `accent.highlights` lights the selected sidebar row and the hovered dropdown row, as in the menus.
  - The three pure functions are small enough that `glass/ink.rs` holds its own copy, with a test that pins the default
    and the 0.6 switch. Moving the shell's `accent.rs` is not worth a shell change.
- **High contrast:** body and plates in `Paint::HighContrast` (opaque system colour), no refraction, ink from the system
  colours (`COLOR_WINDOWTEXT`, `COLOR_HIGHLIGHT`, `COLOR_HIGHLIGHTTEXT`, `COLOR_GRAYTEXT`), as the menus do.
- **Transparency effects off:** sprite tint (as today). Plates become flat fills (`Surface::Glass` with the tint flag:
  the veil at Î± 1 mixed over the tint). There is no glass layer.

### 5.4 What stays as it is

- Page content, the order of rows, dropdown behaviour, keyboard, the scroll bar, the Presets page logic, the preview
  strip renderer (`preview.rs`), wallpaper snapshots and actions are all shared.
- The classic app keeps `Surface::Classic`, its own `theme::palette`, `gfx.rs` and no source.

## 6. Decision 4: performance

**Frame kinds.** `Running` gains one field, `dirty: Dirty { ui, glass }`, and one new user event, `Backdrop`.

| Trigger | egui run + tessellate | Scene encode into the glass layer | Present |
|---|---|---|---|
| Input, settings change, egui's own repaint deadline | yes | only when the plates, the look or the size changed | blit + fresh egui |
| Backdrop frame (refraction, after `FrameCap`) | **no**: the last `ClippedPrimitive`s are replayed (`egui_wgpu::Renderer::render` without `update_buffers`) | yes (`backdrop_changed`) | blit + replayed egui |
| Scheme cross-fade step (16 ms, only while fading) | yes (colours change) | yes (scheme uniform) | yes |
| Nothing | â€” | â€” | â€” |

**Idle cost.**

| State | Frames | Timers | Threads beyond classic |
|---|---|---|---|
| Option B, idle | 0 | 0 | 0, the same as classic. The DWM host backdrop is the same one today's window has. |
| Refraction, nothing changes behind | 0 presents (pixel gate) | none on our side | 1 tracker, the hook hub (quiet desktop: 0 wake-ups), the capture device's driver thread at 72/s. That is the cost of a pinned popover; [M] for the dock, 0.05â€“0.07 % CPU (`m2-results.md`) |
| Refraction, motion behind | â‰¤ 60/s | one `FrameCap` deadline while a frame waits | as above |
| Minimised, hidden, in a move/size loop | 0 | 0 | the source is parked: no hooks, no frames |

There is no timer at rest, no polling, and no `Start-Sleep`-style waits. The `Wake` â†’ proxy path coalesces.

## 7. Decision 5: build plan

Waves: W1 = P0 âˆ¥ P1; W2 = P2 âˆ¥ P3; W3 = P4; W4 = P5; W5 = P6, then P7. Each package commits its own files with
`git commit -- <paths>`. Each one runs `cargo fmt -p`, `cargo test -p` and `cargo clippy -p` for the crates it touched,
then `tools\style\check.ps1 <touched paths>`. Builds run at idle priority with 2 jobs while the owner uses the PC.

| Pkg | What | Files (disjoint per wave) | Done when |
|---|---|---|---|
| **P0** | Done (as built): `look.rs` → `dbb_glass::look` (with the preview fix) and `mode.rs` + tests → `dbb_glass::mode`; the shell re-exports (`pub use dbb_glass::mode`). | `crates/dbb-glass/src/{look.rs, mode.rs, mode/tests/*}`, `crates/dbb-shell/src/glass_window/mod.rs` | Same test names; clippy clean |
| **P1** | Pure move: the window modules are declared in `lib.rs` under `#[cfg(windows)]` (same file paths); `use dbb_settings::` â†’ `crate::`. Add `Flavor { Classic }`, `app::run(flavor, args) -> ExitCode` (main's body moves there), `Flavor::{class_name, mutex, log_name}` used by `single.rs` and `gfx.rs`. `main.rs` becomes thin. | `crates/dbb-settings/src/{lib.rs, main.rs, app/**, gfx.rs, single.rs, logger.rs}`, plus the `use` lines of the other window files | Same test list; `cargo check/test/clippy -p dbb-settings`; the classic exe opens unchanged (owner's glance, or one `--monitor secondary` run if the brief allows it) |
| **P2** | Key `settings_app` (choice, default classic, excluded from presets); Advanced row and "Open the other settings window" (`Action::OpenOtherApp`); shell `settings_exe(current, app)` + fallback; `force_quit` lists the glass exe | `crates/dbb-config/src/{lib.rs, choices.rs, json/**, preset/keys.rs}` and tests; `crates/dbb-settings/src/{rows/table.rs, rows/tests/*, ui/pages.rs, app/actions.rs, ui/mod.rs (Action variant only)}`; `crates/dbb-shell/src/{menus/pick.rs, menus/tests/*, actions/force_quit.rs}` | Unit tests: the key round-trips and warns on a bad value; the preset key list excludes it; `settings_exe` returns both names; fallback to classic when the glass file is missing; the row writes the key |
| **P3** | The skin seam: `Palette.surface`; `ui/skin.rs` (`fill`, `Role`, plate collector); `theme::glass_palette`; call sites in widgets, slider, dropdown list, sidebar, window buttons and the presets cards. Classic stays pixel-identical. | `crates/dbb-settings/src/ui/{skin.rs, skin/tests.rs, theme.rs, widgets/mod.rs, widgets/slider.rs, dropdown.rs, presets.rs}`; `ui/mod.rs` sidebar and window buttons (coordinate the line ranges with P2, or run P2's `ui/mod.rs` edit first) | Tests: `fill` in `Classic` produces the same `egui::Shape`s as the old call (same rect, radius, colour); `Glass` collects plates with rects and roles and paints the veil; the palette numbers are pinned; no file over 500 (`widgets/mod.rs` is at 423: anything new goes to `skin.rs`) |
| **P4** | Glass window, **option B**: the second bin `src/bin/glass.rs`, `Flavor::Glass`; `glass/{mod.rs, window.rs, layer.rs, hooks.rs, ink.rs}`. `window.rs`: open as classic's glass base with the full `Look` (`look::sprite_look`). `layer.rs`: glass layer texture, scene in Layer mode with the canvas grown by `grow`, plates â†’ overlay items with the trim rule, culling at 8 cards, blit + egui. `hooks.rs`: the subclass of Â§4.4. Frame kinds of Â§6 in a new `app/frame.rs` (`running.rs` is at 424). `build.rs` per-bin resource. | `crates/dbb-settings/{Cargo.toml, build.rs, src/bin/glass.rs, src/glass/**, src/app/frame.rs, src/app/mod.rs, src/app/running.rs}` | Tests: trim and canvas math (a plate leaving the window by any amount gives a draw rect inside the canvas; cut edges â‰¥ radius + 2 outside the window); plate â†’ item sync leaves the scene untouched for equal plates; the frame-kind decision table; `glass-lab` comparison of a trimmed and an untrimmed piece (Â§4.3 [U]). The owner opens the glass app in option B |
| **P5** | Refraction: `glass/{refraction.rs, upload.rs, luma.rs}`; the `Machine` inputs of Â§4.2; source start, adopt, `FrameCap`, hand-over and back, failure and retry; buckets; move/size loop pause; area cap; minimise/hide pause; z-order re-raise; `Mailbox`; the luma 64 Ã— 48 read and cross-fade; joined stop at exit | `crates/dbb-settings/src/glass/{refraction.rs, refraction/tests.rs, upload.rs, luma.rs, mod.rs}`; `app/frame.rs` (the `Backdrop` event) | Unit tests: bucket sizing; area cap; `Inputs` from window facts (minimised, size loop, transparency off, HC, energy saver, big window); wake coalescing; actions â†’ mirror calls with a fake source. One desktop run on the secondary monitor when the brief allows it: time to the first frame, `glass.mode` flip both ways with no frame showing neither |
| **P6** | Liquid touches: the `Popup` plate for the open dropdown list (dependent glass) and the `Lens` for the pressed toggle or slider | `crates/dbb-settings/src/ui/{widgets/mod.rs, widgets/slider.rs, dropdown.rs}` (only the `skin::fill` role calls), `src/glass/layer.rs` | Tests: roles reach the scene with the right z and `reads_backdrop`; at most one Lens and one Popup |
| **P7** | Measure and compare: one run each, idle (10 min) and motion behind (a 60 Hz video), for classic, glass B and glass refraction at 880 Ã— 640 and 150 %: CPU of the app and `dwm.exe`, presents/s, context switches, GPU memory. Results in `docs/qa/settings-glass.md`. Then the owner's side-by-side comparison (both apps open, `--page appearance`, flipping `glass.mode` in one) | `docs/qa/settings-glass.md` | The numbers are recorded against Â§4.5 and Â§6; the owner decides: keep glass (later: default `glass`), or revert |

**Revert.**

- **Instant:** set `settings_app = classic`.
- **Remove for good:**
  - delete `src/glass/`, `src/bin/glass.rs`, the `[[bin]]` entry and `app/frame.rs`'s glass branch;
  - delete the `Surface::Glass` branch of `skin.rs` and `theme::glass_palette`;
  - delete the row choice "Glass".
- P0, P1 and P2's key are harmless to keep.

## 8. Risks and open questions

| Risk | Mitigation |
|---|---|
| A trimmed card's shading changes while it scrolls (glow over the whole height) [U] | P4's `glass-lab` check before the scene code depends on it; fallbacks in Â§4.3 |
| GPU and DWM cost of a window about 6Ã— the top bar's area under motion [U] | Measured in P7; the 30 fps knob; option B during move and resize (no size cap, owner) |
| The mirror under a non-topmost, often re-stacked window lags one activation behind | Re-raise on every z-order change (`glass_raised`); one frame of a wrong backdrop at worst |
| Two apps open at once write the same file | `dbb_config::update` writes only the queued keys; both reload on change (already built) |
| The P0 and P1 moves conflict with agents in other worktrees | P0 only when `glass_window/` is free; P1 touches only `dbb-settings` |
| egui primitives replayed without `update_buffers` [U: egui-wgpu keeps its buffers between frames] | P4 test with a backdrop frame after a UI frame; if it fails, run `update_buffers` on the cached jobs (CPU copy, still no UI run) |
| Several glass items over a full-window body cost more than expected | At most 8 cards in the scene; the farthest fall back to their veil |

**Owner answers (2026-12-06):**

1. Drag: option B for the length of a move or resize, live again after (as recommended).
2. Sidebar: the floating glass pane inset 8 px (as recommended).
3. Radii and veil alphas of Â§5.2 stay first guesses; tune them after the first look in P4.
4. No size cap: refraction stays on for any window size (the 4 Mpx cap is dropped; see Â§4.4).
